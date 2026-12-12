//! Fonts: from codes to glyphs and advances (ISO 32000-2:2020, 9.6 to 9.9).

use alloc::collections::BTreeMap;
use alloc::rc::Rc;
use core::cell::Cell;

use crate::font_program::encoding::{self, Base};
use crate::font_program::{Fault, Outline, Program, Table};
use crate::objects::ObjectId;
use crate::overlay::Object;
use crate::pull::number;
use crate::render::data::{self, Resolved};
use crate::render::fixed::Fixed;
use crate::render::geometry::{Area, Matrix, Point};
use crate::render::interpret::Run;
use crate::render::job::Job;
use crate::render::lent::{Clear, Yielding};
use crate::render::path::Path;
use crate::render::text::bundled::{self, Face};
use crate::render::text::cmap::{Cmap, RANGE, Ranges};
use crate::render::text::type3::Procedures;
use crate::store::SLOT;
use crate::{ErrorCode, PdfError};

/// The most items of `Differences` that mean something: each code once, with a number before it.
const DIFFERENCES: usize = 512;

/// The longest name a reader takes (Annex C).
const NAME: usize = 127;

/// Other names Acrobat takes for standard fonts, and theirs (PDF Reference 1.7, Appendix H).
const ALIASES: [(&[u8], &[u8]); 12] = [
    (b"Arial", b"Helvetica"),
    (b"Arial,Bold", b"Helvetica-Bold"),
    (b"Arial,BoldItalic", b"Helvetica-BoldOblique"),
    (b"Arial,Italic", b"Helvetica-Oblique"),
    (b"CourierNew", b"Courier"),
    (b"CourierNew,Bold", b"Courier-Bold"),
    (b"CourierNew,BoldItalic", b"Courier-BoldOblique"),
    (b"CourierNew,Italic", b"Courier-Oblique"),
    (b"TimesNewRoman", b"Times-Roman"),
    (b"TimesNewRoman,Bold", b"Times-Bold"),
    (b"TimesNewRoman,BoldItalic", b"Times-BoldItalic"),
    (b"TimesNewRoman,Italic", b"Times-Italic"),
];

/// The most bytes of a CID to glyph map: two a CID.
const CID_MAP: u64 = 0x2_0000;

/// The most bytes of fonts alive at once, as of a codec's data: 256 MiB.
const HELD: u64 = 0x1000_0000;

/// The most entries of a cache, so that finding one stays cheap.
const ENTRIES: usize = 256;

/// The last CID.
const LAST_CID: i64 = 0xFFFF;

/// The bytes of outlines held.
const OUTLINES: u64 = 0x8_0000;

/// The bytes a font's dictionary gives at least.
const TABLE_SIZE: u64 = 0x1100;

/// The warning of a program that cannot be used.
const UNUSABLE: &str = "an embedded font program cannot be used";

/// The thousand of glyph space (9.2.4).
pub(crate) const THOUSAND: Fixed = Fixed::from_i64(1000);

/// What a render keeps of fonts.
#[derive(Default)]
pub(crate) struct Cache {
    /// Predefined `CMaps` by name.
    cmaps: Yielding<Vec<(Vec<u8>, Rc<Cmap>)>>,
    /// Fallback faces.
    faces: Yielding<Vec<(Face, Rc<Embedded>)>>,
    /// Outlines by program and glyph, each with when it was last used and its bytes.
    outlines: BTreeMap<(Source, u32), (Rc<Traced>, u64, u64)>,
    /// Their bytes.
    outlines_held: u64,
    /// The outlines asked for, which date their use.
    outlines_used: u64,
    /// Programs by stream; none: it cannot be used.
    programs: Yielding<Kept<Option<Rc<Embedded>>>>,
    /// What dictionaries give, by theirs.
    tables: Yielding<Kept<Rc<Tables>>>,
}

/// A code and what the font says of it.
#[derive(Clone, Copy)]
pub(crate) struct Code {
    /// The advance, in the font's units.
    pub advance: Fixed,
    /// Its bytes.
    pub length: usize,
    /// Its advance is known.
    pub measured: bool,
    /// The position vector of vertical writing.
    pub origin: [Fixed; 2],
    /// How far up the advance goes, in the font's units: a Type 3 font's may.
    pub rise: Fixed,
    /// The code, or its CID.
    pub selector: u32,
    /// It is the single byte 32, which `Tw` widens.
    pub spaced: bool,
}

/// What a Type 0 font gives (9.7).
struct Composite {
    /// The `CMap`; none: one not known.
    cmap: Option<Rc<Cmap>>,
    /// `DW`.
    default: Fixed,
    /// `DW2`.
    downward: [Fixed; 2],
    /// `W2`.
    heights: Ranges<[Fixed; 3]>,
    /// `CIDToGIDMap`; none: Identity.
    map: Option<Vec<u8>>,
    /// `W`.
    widths: Ranges<[Fixed; 1]>,
}

/// A program, embedded or a fallback face.
struct Embedded {
    /// The program.
    program: Program,
    /// Where it is from; none: a stream given directly.
    source: Option<Source>,
}

/// A simple font's encoding (9.6.5).
pub(super) struct Encoding {
    /// The encoding the differences are from.
    base: Option<Base>,
    /// The differences, by code.
    changed: Vec<Option<Vec<u8>>>,
    /// There is an entry.
    present: bool,
}

/// A font as text uses it.
pub(crate) struct Font {
    /// Its dictionary; none for one given directly.
    id: Option<ObjectId>,
    /// Its program; none is embedded, or it cannot be used.
    program: Option<Rc<Embedded>>,
    /// What its dictionary gives.
    tables: Rc<Tables>,
}

/// Values by object number, the least recently used first.
struct Kept<T> {
    /// The values and their bytes.
    entries: Vec<(u32, T, u64)>,
    /// The bytes in all.
    held: u64,
}

/// Where a program is from, which keys its outlines: the number of its stream, else a fallback
/// face.
type Source = Result<u32, Face>;

/// A standard font's metrics, as one not embedded takes them (9.6.2.2).
struct Standard {
    /// Its `FontBBox`.
    bbox: [i16; 4],
    /// Each code's glyph name in its built-in encoding.
    built_in: Vec<Option<&'static [u8]>>,
    /// Its fallback face.
    face: Face,
    /// Each glyph's name and width, by name.
    widths: Vec<(&'static [u8], u16)>,
}

/// What a font dictionary gives, held without the program.
#[derive(Default)]
struct Tables {
    /// A standard font's `FontBBox`, its extent without a descriptor (9.8.1).
    bbox: Option<[i16; 4]>,
    /// Each code of a simple font whose glyph's name marks nothing.
    blanks: Vec<bool>,
    /// Its part as a Type 0 font.
    composite: Option<Composite>,
    /// `FontDescriptor` as given, read only for `Font::extent` (9.8).
    descriptor: Option<Object>,
    /// A program is embedded.
    embedded: bool,
    /// The encoding of a simple TrueType font with a program, read only for
    /// `Font::alternates`.
    encoding: Option<Encoding>,
    /// What `Font::extent` found.
    extent: Cell<Option<[Fixed; 2]>>,
    /// The face that stands in for a simple font not embedded whose advances are known.
    face: Option<Face>,
    /// That program's stream.
    file: Option<ObjectId>,
    /// Each code's glyph; none is blank by its name, or a name that cannot be resolved (9.6.5.4)
    /// or, in a fallback face, is absent.
    glyphs: Vec<Option<u32>>,
    /// `Widths` or a standard font's metrics give its advances.
    measured: bool,
    /// Its part as a Type 3 font.
    procedures: Option<Procedures>,
    /// Each code's advance up, where a Type 3 font's `FontMatrix` turns it.
    rises: Vec<Fixed>,
    /// The codes whose advance is not known, a bit each.
    unknown: [u64; 4],
    /// Each code's advance.
    widths: Vec<Fixed>,
}

/// An outline, in font units.
#[derive(Default)]
pub(crate) struct Traced {
    /// Left, bottom, right and top of its points.
    bounds: Option<[i32; 4]>,
    /// The points.
    points: Vec<[i32; 2]>,
    /// The segments.
    verbs: Vec<Verb>,
}

/// A segment of an outline.
#[derive(Clone, Copy)]
enum Verb {
    /// The line back to the start.
    Close,
    /// A curve of three points.
    Curve,
    /// A line.
    Line,
    /// The start of a subpath.
    Move,
}

impl Cache {
    /// The predefined `CMap` `name`, read once a render; none when it is not known (9.7.5.2).
    pub(super) fn cmap(
        &mut self,
        job: &Job<'_>,
        name: &[u8],
    ) -> Result<Option<Rc<Cmap>>, PdfError> {
        let kept = self
            .cmaps
            .entries()
            .iter()
            .find(|entry| entry.0 == name)
            .map(|entry| Rc::clone(&entry.1));
        if kept.is_some() {
            return Ok(kept);
        }
        let Some(read) = Cmap::named(job, self, name)? else {
            return Ok(None);
        };
        let made = Rc::new(read);
        job.lend(&made, made.bytes())?;
        self.cmaps.offer(job);
        self.cmaps
            .entries_mut()
            .push((name.to_vec(), Rc::clone(&made)));
        Ok(Some(made))
    }

    /// The fallback face `face`, read once a render; none when it cannot be used.
    fn face(&mut self, job: &Job<'_>, face: Face) -> Result<Option<Rc<Embedded>>, PdfError> {
        let kept = self
            .faces
            .entries()
            .iter()
            .find(|entry| entry.0 == face)
            .map(|entry| Rc::clone(&entry.1));
        if kept.is_some() {
            return Ok(kept);
        }
        let (made, size) = parsed(job, Some(Err(face)), Some(face.bytes().to_vec()))?;
        if let Some(read) = made.as_ref() {
            job.lend(read, size)?;
            self.faces.offer(job);
            self.faces.entries_mut().push((face, Rc::clone(read)));
        }
        Ok(made)
    }

    /// The program in `file`, a stream or a reference to it; one that cannot be used is a
    /// warning and none.
    fn program(
        &mut self,
        job: &Job<'_>,
        file: &Resolved,
    ) -> Result<Option<Rc<Embedded>>, PdfError> {
        let key = file.id().map(|id| id.number);
        if let Some(found) = key.and_then(|known| self.programs.entries_mut().get(known)) {
            return Ok(found);
        }
        let stream = data::followed(job, file)?;
        let read = data::whole(job, &stream, (most(job), 0));
        let bytes = job.tolerate(read, "9.9", UNUSABLE)?;
        let (made, size) = parsed(job, key.map(Ok), bytes)?;
        if key.is_some() {
            self.programs.entries_mut().trim(size, most(job));
        }
        if let Some(embedded) = made.as_ref() {
            job.lend(embedded, size)?;
        }
        if let Some(known) = key {
            self.programs.offer(job);
            self.programs.entries_mut().put(known, made.clone(), size);
        }
        Ok(made)
    }

    /// The outline of `glyph` in `embedded`; a broken one is a warning and empty.
    fn traced(
        &mut self,
        job: &Job<'_>,
        embedded: &Embedded,
        glyph: u32,
    ) -> Result<Rc<Traced>, PdfError> {
        let key = embedded.source.map(|source| (source, glyph));
        self.outlines_used = self.outlines_used.saturating_add(1);
        if let Some(found) = key.and_then(|known| self.outlines.get_mut(&known)) {
            found.1 = self.outlines_used;
            return Ok(Rc::clone(&found.0));
        }
        let mut traced = Traced::default();
        match embedded.program.outline(glyph, &mut traced) {
            Ok(steps) => job.spend(steps)?,
            Err((Fault::Limit, _steps)) if job.objects.strict() => return Err(job.limit()),
            Err((Fault::Broken | Fault::Limit, steps)) => {
                job.spend(steps)?;
                job.warn("9.9", "a glyph is broken")?;
                // What came before the damage is dropped.
                traced = Traced::default();
            }
        }
        traced.points.shrink_to_fit();
        traced.verbs.shrink_to_fit();
        let size = traced.bytes();
        let made = Rc::new(traced);
        if let Some(known) = key
            && size <= OUTLINES
        {
            if self.outlines_held.saturating_add(size) > OUTLINES {
                // The least recently used go until half the room is free.
                job.spend(u64::try_from(self.outlines.len()).unwrap_or(u64::MAX))?;
                let mut ages: Vec<_> = self
                    .outlines
                    .iter()
                    .map(|(at, entry)| (entry.1, *at))
                    .collect();
                ages.sort_unstable();
                for (_, at) in ages {
                    if self.outlines_held <= OUTLINES >> 1_u32 {
                        break;
                    }
                    if let Some(gone) = self.outlines.remove(&at) {
                        self.outlines_held = self.outlines_held.saturating_sub(gone.2);
                    }
                }
            }
            self.outlines_held = self.outlines_held.saturating_add(size);
            let entry = (Rc::clone(&made), self.outlines_used, size);
            let _none: Option<(Rc<Traced>, u64, u64)> = self.outlines.insert(known, entry);
        }
        Ok(made)
    }
}

impl Composite {
    /// What the code that starts `bytes` is; `None` when it is cut short.
    fn code(&self, job: &Job<'_>, bytes: &[u8]) -> Result<Option<Code>, PdfError> {
        let Some(cmap) = self.cmap.as_ref() else {
            return Ok(None);
        };
        let Some((cid, length)) = cmap.next(job, bytes)? else {
            return Ok(None);
        };
        let key = u64::from(cid);
        let width = self.widths.find(key).map_or(self.default, |[width]| width);
        let (advance, origin) = if cmap.is_vertical() {
            let [top, step] = self.downward;
            let half = width.times(Fixed::from_bits(1 << 31_u32));
            let [down, across, up] = self.heights.find(key).unwrap_or([step, half, top]);
            (down, [across, up])
        } else {
            (width, [Fixed::default(); 2])
        };
        Ok(Some(Code {
            advance,
            length,
            measured: true,
            origin,
            rise: Fixed::default(),
            selector: cid,
            spaced: length == 1 && bytes.first() == Some(&b' '),
        }))
    }

    /// The glyph of `cid`, that of CID 0 where there is none (9.7.4.2, 9.7.6.3).
    fn glyph(&self, program: &Program, cid: u32) -> u32 {
        let mapped = |wanted: u32| match self.map.as_deref() {
            Some(map) => {
                let at = usize::try_from(wanted).ok()?.checked_mul(2)?;
                let pair = map.get(at..at.checked_add(2)?)?;
                Some(number(pair)).filter(|glyph| *glyph < program.glyphs())
            }
            None => program.cid(wanted),
        };
        mapped(cid).or_else(|| mapped(0)).unwrap_or(0)
    }

    /// The Type 0 font `owner` and its `CIDFont`.
    fn read(run: &mut Run<'_, '_>, owner: &Object) -> Result<(Self, Resolved), PdfError> {
        let job = run.job;
        let encoding = data::entry(job, owner, b"Encoding")?;
        let cmap = if let Some(name) = data::name(encoding.value()) {
            run.caches.fonts.loaded.cmap(job, name)?
        } else if matches!(*encoding.value(), Object::Stream(..)) {
            Cmap::read(run, &encoding)?.map(Rc::new)
        } else {
            return Err(job.objects.malformed());
        };
        let listed = data::array(job, owner, b"DescendantFonts", 1)?;
        let Some(cid_font) = listed
            .into_iter()
            .next()
            .filter(|found| matches!(*found.value(), Object::Dictionary(_)))
        else {
            return Err(job.objects.malformed());
        };
        let member = cid_font.value();
        let default = data::entry(job, member, b"DW")?;
        let downward = job.tolerate(
            data::numbers(job, member, b"DW2"),
            "9.7.4.3",
            "DW2 is malformed",
        )?;
        let kind = data::entry(job, member, b"Subtype")?;
        // Only a CIDFontType2 has one (Table 115).
        let listed_map = if matches!(kind.value(), Object::Name(name) if name == b"CIDFontType2") {
            data::entry(job, member, b"CIDToGIDMap")?
        } else {
            data::resolved(job, Object::Null)?
        };
        let mut map = None;
        if matches!(*listed_map.value(), Object::Stream(..)) {
            let read = data::start(job, &listed_map, CID_MAP);
            if let Some((bytes, ended)) = job.tolerate(read, "9.7.4.2", "CIDToGIDMap is damaged")? {
                if !ended {
                    job.warn("9.7.4.2", "CIDToGIDMap maps CIDs past 65,535")?;
                }
                map = Some(bytes);
            }
        } else if !matches!(listed_map.value(), Object::Null)
            && !matches!(listed_map.value(), Object::Name(name) if name == b"Identity")
        {
            job.warn("9.7.4.2", "CIDToGIDMap is neither Identity nor a stream")?;
        } else {
            // Identity.
        }
        let width = Fixed::from_object(default.value());
        if width.is_none() && !matches!(*default.value(), Object::Null) {
            job.warn("9.7.4.3", "DW is not a number")?;
        }
        // Each part counts beside those read before it.
        let held = cmap
            .as_ref()
            .map_or(0, |found| found.bytes())
            .saturating_add(u64::try_from(map.as_ref().map_or(0, Vec::len)).unwrap_or(u64::MAX));
        let heights = spans(job, (member, b"W2"), held)?;
        let widths = spans(job, (member, b"W"), held.saturating_add(heights.bytes()))?;
        let composite = Self {
            cmap,
            default: width.unwrap_or(THOUSAND),
            downward: downward
                .flatten()
                .unwrap_or([Fixed::from_i64(880), Fixed::from_i64(-1000)]),
            heights,
            map,
            widths,
        };
        Ok((composite, cid_font))
    }
}

impl Encoding {
    /// The bytes it holds.
    fn bytes(&self) -> u64 {
        let names = self
            .changed
            .iter()
            .flatten()
            .fold(0_usize, |sum, name| sum.saturating_add(name.capacity()));
        let slots = self.changed.capacity().saturating_mul(SLOT);
        u64::try_from(slots.saturating_add(names)).unwrap_or(u64::MAX)
    }

    /// The name of `code`.
    pub(super) fn name(&self, code: u8) -> Option<&[u8]> {
        let changed = self
            .changed
            .get(usize::from(code))
            .and_then(Option::as_deref);
        changed.or_else(|| self.base?.glyph_name(code))
    }

    /// The encoding of the font `owner`.
    pub(super) fn read(job: &Job<'_>, owner: &Object) -> Result<Self, PdfError> {
        let listed = data::entry(job, owner, b"Encoding")?;
        let mut encoding = Self {
            base: None,
            changed: Vec::new(),
            present: !matches!(*listed.value(), Object::Null),
        };
        let dictionary = matches!(*listed.value(), Object::Dictionary(_));
        let named = if dictionary {
            data::entry(job, listed.value(), b"BaseEncoding")?
        } else {
            listed.clone()
        };
        if let Some(name) = data::name(named.value()) {
            encoding.base = Base::named(name);
            if encoding.base.is_none() {
                job.warn("9.6.5", "an encoding is unknown")?;
            }
        } else if !matches!(*named.value(), Object::Null) {
            job.warn("9.6.5", "an encoding is neither a name nor a dictionary")?;
        } else {
            // The font's own.
        }
        if dictionary {
            let read = data::entry(job, listed.value(), b"Differences").and_then(|found| {
                if data::items(found.value()).is_some_and(|items| items.len() > DIFFERENCES) {
                    // A cap of this implementation's: 9.6.5.1 lets the array repeat itself.
                    Err(job.capped())
                } else {
                    data::array(job, listed.value(), b"Differences", DIFFERENCES)
                }
            });
            if let Some(items) = job.tolerate(read, "9.6.5.1", "Differences is malformed")? {
                encoding.take(job, &items)?;
            }
        }
        Ok(encoding)
    }

    /// Takes the `Differences` (9.6.5.1).
    fn take(&mut self, job: &Job<'_>, items: &[Resolved]) -> Result<(), PdfError> {
        if items.is_empty() {
            return Ok(());
        }
        self.changed.resize(256, None);
        let mut code: Option<usize> = None;
        for item in items {
            job.spend(1)?;
            if let Object::Integer(value) = *item.value() {
                code = usize::try_from(value).ok();
                continue;
            }
            let slot = code.and_then(|index| self.changed.get_mut(index));
            // No glyph name is longer than a reader takes (Annex C).
            let name = data::name(item.value()).filter(|name| name.len() <= NAME);
            match (name, slot) {
                (Some(found), Some(changed)) => *changed = Some(found.to_vec()),
                (_, _) => job.warn("9.6.5.1", "Differences is malformed")?,
            }
            code = code.map(|index| index.saturating_add(1));
        }
        Ok(())
    }
}

impl Font {
    /// Beside the glyph of `code` that [`Font::glyph`] gives, those a viewer may choose for it in
    /// a simple TrueType font (9.6.5.4).
    pub(crate) fn alternates(&self, code: &Code) -> Vec<u32> {
        let (Some(encoding), Some(embedded), Ok(byte)) = (
            self.tables.encoding.as_ref(),
            self.program.as_deref(),
            u8::try_from(code.selector),
        ) else {
            return Vec::new();
        };
        let name = encoding
            .name(byte)
            .or_else(|| Base::Standard.glyph_name(byte));
        embedded.program.choices(name, byte)
    }

    /// The bytes it holds, as counted while alive: what its dictionary gives, its program and a
    /// Type 3 font's resources (9.6.4).
    pub(crate) fn bytes(&self) -> u64 {
        let program = self
            .program
            .as_ref()
            .map_or(0, |embedded| embedded.program.held());
        let resources = self
            .tables
            .procedures
            .as_ref()
            .and_then(Procedures::resources)
            .map_or(0, |found| data::size(found.value()));
        self.tables
            .bytes()
            .saturating_add(program)
            .saturating_add(resources)
    }

    /// The glyph of `program` that `code` selects; none is blank or cannot be resolved.
    fn chosen(&self, program: &Program, code: &Code) -> Option<u32> {
        self.tables.composite.as_ref().map_or_else(
            || {
                let index = usize::try_from(code.selector).unwrap_or(usize::MAX);
                self.tables.glyphs.get(index).copied().flatten()
            },
            |composite| Some(composite.glyph(program, code.selector)),
        )
    }

    /// The unit of advances, in text space: thousandths, or one for Type 3.
    pub(crate) fn divisor(&self) -> Fixed {
        if self.tables.procedures.is_some() {
            Fixed::from_i64(1)
        } else {
            THOUSAND
        }
    }

    /// Descent and ascent, in text space units of size 1: the descriptor's, else its `FontBBox`'s
    /// bottom and top, in thousandths; drawing does not read them (9.8.1).
    pub(crate) fn extent(&self, job: &Job<'_>) -> Result<[Fixed; 2], PdfError> {
        if let Some(found) = self.tables.extent.get() {
            return Ok(found);
        }
        let found = self.read_extent(job)?;
        self.tables.extent.set(Some(found));
        Ok(found)
    }

    /// The number of the stream of the program it lists.
    pub(crate) fn file(&self) -> Option<u32> {
        self.tables.file.map(|id| id.number)
    }

    /// The number of the stream of its program and the glyph `code` selects there, none being
    /// blank; none when no embedded program can be used.
    pub(crate) fn glyph(&self, code: &Code) -> Option<(u32, Option<u32>)> {
        let embedded = self.program.as_deref()?;
        let Some(Ok(number)) = embedded.source else {
            return None;
        };
        Some((number, self.chosen(&embedded.program, code)))
    }

    /// Whether it needs no program, has one embedded, or a fallback face.
    pub(crate) fn has_glyphs(&self) -> bool {
        self.is_embedded() || self.tables.face.is_some()
    }

    /// Its dictionary; none for one given directly.
    pub(crate) const fn id(&self) -> Option<ObjectId> {
        self.id
    }

    /// Whether the glyph of `code` marks nothing by its name.
    pub(super) fn is_blank(&self, code: &Code) -> bool {
        let index = usize::try_from(code.selector).unwrap_or(usize::MAX);
        self.tables.blanks.get(index).copied().unwrap_or_default()
    }

    /// Whether it needs no program or has one embedded.
    pub(super) fn is_embedded(&self) -> bool {
        self.tables.embedded || self.tables.procedures.is_some()
    }

    /// Whether its codes can be read.
    pub(crate) fn is_readable(&self) -> bool {
        let composite = self.tables.composite.as_ref();
        composite.is_none_or(|found| found.cmap.is_some())
    }

    /// Whether it writes downwards.
    pub(crate) fn is_vertical(&self) -> bool {
        let composite = self.tables.composite.as_ref();
        let cmap = composite.and_then(|found| found.cmap.as_ref());
        cmap.is_some_and(|found| found.is_vertical())
    }

    /// Whether its fallback face lacks the glyph of `code`.
    pub(super) fn lacks(&self, code: &Code) -> bool {
        let index = usize::try_from(code.selector).unwrap_or(usize::MAX);
        self.tables.face.is_some() && self.tables.glyphs.get(index).copied().flatten().is_none()
    }

    /// What the code that starts `bytes` is; `None` when it is cut short.
    pub(crate) fn next(&self, job: &Job<'_>, bytes: &[u8]) -> Result<Option<Code>, PdfError> {
        if let Some(composite) = self.tables.composite.as_ref() {
            return composite.code(job, bytes);
        }
        Ok(bytes.first().map(|byte| {
            let width = self.tables.advance(*byte);
            Code {
                advance: width.unwrap_or_default(),
                length: 1,
                measured: width.is_some(),
                origin: [Fixed::default(); 2],
                rise: self
                    .tables
                    .rises
                    .get(usize::from(*byte))
                    .copied()
                    .unwrap_or_default(),
                selector: u32::from(*byte),
                spaced: *byte == b' ',
            }
        }))
    }

    /// The number of its dictionary; none for one given directly.
    pub(crate) fn number(&self) -> Option<u32> {
        self.id.map(|id| id.number)
    }

    /// The outline of the glyph `code` selects and its map to text space; none marks nothing.
    pub(crate) fn outline(
        &self,
        job: &Job<'_>,
        cache: &mut Cache,
        code: &Code,
    ) -> Result<Option<(Rc<Traced>, Matrix)>, PdfError> {
        let Some(embedded) = self.program.as_deref() else {
            return Ok(None);
        };
        let program = &embedded.program;
        let Some(chosen) = self.chosen(program, code) else {
            // A fallback face lacking a glyph is no deviation.
            if !self.is_blank(code) && self.tables.face.is_none() {
                job.warn("9.6.5.4", "a glyph name cannot be resolved")?;
            }
            return Ok(None);
        };
        let traced = cache.traced(job, embedded, chosen)?;
        if traced.bounds.is_none() {
            return Ok(None);
        }
        let matrix = Matrix {
            terms: program.matrix(chosen).map(Fixed::from_bits),
        };
        Ok(Some((traced, matrix)))
    }

    /// Its procedures, as a Type 3 font.
    pub(crate) fn procedures(&self) -> Option<&Procedures> {
        self.tables.procedures.as_ref()
    }

    /// Reads what [`Font::extent`] gives.
    fn read_extent(&self, job: &Job<'_>) -> Result<[Fixed; 2], PdfError> {
        let Some(given) = self.tables.descriptor.as_ref() else {
            let [_, bottom, _, top] = self.tables.bbox.unwrap_or_default();
            return Ok([bottom, top].map(|value| {
                let units = Fixed::from_i64(i64::from(value));
                units.over(THOUSAND).unwrap_or_default()
            }));
        };
        let descriptor = data::resolve(job, given)?;
        let number = |key: &[u8]| -> Result<Option<Fixed>, PdfError> {
            let found = data::entry(job, descriptor.value(), key)?;
            Ok(Fixed::from_object(found.value()).and_then(|value| value.over(THOUSAND)))
        };
        if let (Some(descent), Some(ascent)) = (number(b"Descent")?, number(b"Ascent")?) {
            return Ok([descent, ascent]);
        }
        let [_, bottom, _, top] = bounds(job, descriptor.value())?.unwrap_or_default();
        Ok([bottom, top].map(|value| value.over(THOUSAND).unwrap_or_default()))
    }
}

impl<T> Clear for Kept<T> {
    fn clear(&mut self) {
        self.entries.clear();
        self.held = 0;
    }
}

impl<T> Default for Kept<T> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            held: 0,
        }
    }
}

impl<T: Clone> Kept<T> {
    /// The value of `key`, now the most recently used.
    fn get(&mut self, key: u32) -> Option<T> {
        let at = self.entries.iter().position(|entry| entry.0 == key)?;
        let entry = self.entries.remove(at);
        let value = entry.1.clone();
        self.entries.push(entry);
        Some(value)
    }

    /// Adds `value` of `size` bytes.
    fn put(&mut self, key: u32, value: T, size: u64) {
        self.held = self.held.saturating_add(size);
        self.entries.push((key, value, size));
    }

    /// Drops the least recent until `size` more fit in `most`, and one more entry.
    fn trim(&mut self, size: u64, most: u64) {
        while (self.held.saturating_add(size) > most || self.entries.len() >= ENTRIES)
            && !self.entries.is_empty()
        {
            let dropped = self.entries.remove(0);
            self.held = self.held.saturating_sub(dropped.2);
        }
    }
}

impl Standard {
    /// The name of `code` by `encoding`, else by its built-in encoding (9.6.5.2).
    fn name<'names>(&'names self, encoding: &'names Encoding, code: u8) -> Option<&'names [u8]> {
        let own = encoding
            .base
            .is_none()
            .then(|| self.built_in.get(usize::from(code)).copied().flatten());
        encoding.name(code).or_else(|| own.flatten())
    }

    /// The metrics of the standard font `given`, a `BaseFont` without its subset tag, or its
    /// alias; none for another (9.6.2.2).
    fn of(given: &[u8]) -> Option<Self> {
        let name = ALIASES
            .iter()
            .find(|alias| alias.0 == given)
            .map_or(given, |alias| alias.1);
        let (bbox, glyphs) = bundled::metrics(name)?;
        let mut coded = vec![None; 256];
        let mut widths = Vec::new();
        for (glyph, width, code) in glyphs {
            if let Some(slot) = code.and_then(|found| coded.get_mut(usize::from(found))) {
                *slot = Some(glyph);
            }
            widths.push((glyph, width));
        }
        widths.sort_unstable_by_key(|entry| entry.0);
        // Only Symbol's and ZapfDingbats' are not StandardEncoding (9.6.5.2).
        let built_in = if coded.iter().all(Option::is_none) {
            (0..=u8::MAX)
                .map(|code| Base::Standard.glyph_name(code))
                .collect()
        } else {
            coded
        };
        let style = name
            .iter()
            .position(|byte| *byte == b'-')
            .and_then(|at| name.get(at.saturating_add(1)..))
            .unwrap_or_default();
        let face = match name {
            b"Symbol" => Face::Symbol,
            b"ZapfDingbats" => Face::Dingbats,
            _ => picked([
                name.starts_with(b"Courier"),
                name.starts_with(b"Times"),
                style.ends_with(b"Italic") || style.ends_with(b"Oblique"),
                style.starts_with(b"Bold"),
            ]),
        };
        Some(Self {
            bbox,
            built_in,
            face,
            widths,
        })
    }

    /// The width of the glyph `name`.
    fn width(&self, name: &[u8]) -> Option<u16> {
        let at = self
            .widths
            .binary_search_by(|entry| entry.0.cmp(name))
            .ok()?;
        self.widths.get(at).map(|entry| entry.1)
    }
}

impl Tables {
    /// The advance of `code`, where known.
    fn advance(&self, code: u8) -> Option<Fixed> {
        let at = usize::from(code);
        let word = self.unknown.get(at >> 6_u32).copied().unwrap_or_default();
        let width = self.widths.get(at).copied();
        width.filter(|_known| word & (1 << (at & 63)) == 0)
    }

    /// Takes each code's advance, none where it is not known.
    fn advances(&mut self, found: &[Option<Fixed>]) {
        self.unknown = [0; 4];
        for (code, width) in found.iter().enumerate() {
            if width.is_none()
                && let Some(word) = self.unknown.get_mut(code >> 6_u32)
            {
                *word |= 1 << (code & 63);
            }
        }
        self.widths = found
            .iter()
            .map(|width| width.unwrap_or_default())
            .collect();
    }

    /// The bytes it holds.
    fn bytes(&self) -> u64 {
        let composite = self.composite.as_ref().map_or(0, |found| {
            let map = found.map.as_ref().map_or(0, Vec::len);
            found
                .cmap
                .as_ref()
                .map_or(0, |held| held.bytes())
                .saturating_add(found.heights.bytes())
                .saturating_add(found.widths.bytes())
                .saturating_add(u64::try_from(map).unwrap_or(u64::MAX))
        });
        let procedures = self.procedures.as_ref().map_or(0, Procedures::bytes);
        TABLE_SIZE
            .saturating_add(composite)
            .saturating_add(procedures)
            .saturating_add(self.descriptor.as_ref().map_or(0, data::size))
            .saturating_add(self.encoding.as_ref().map_or(0, Encoding::bytes))
    }
}

impl Traced {
    /// The pixels it touches under `matrix`.
    pub(super) fn area(&self, matrix: &Matrix) -> Area {
        self.bounds
            .map_or_else(Area::default, |corners| matrix.bounds(corners.map(unit)))
    }

    /// The bytes it holds.
    fn bytes(&self) -> u64 {
        let points = self.points.capacity().saturating_mul(size_of::<[i32; 2]>());
        let verbs = self.verbs.capacity().saturating_mul(size_of::<Verb>());
        let total = points.saturating_add(verbs).saturating_add(128);
        u64::try_from(total).unwrap_or(u64::MAX)
    }

    /// Left, bottom, right and top of its points, in font units.
    pub(crate) fn corners(&self) -> Option<[Fixed; 4]> {
        self.bounds.map(|corners| corners.map(unit))
    }

    /// Draws it into `path` under `matrix`.
    pub(super) fn draw(
        &self,
        job: &Job<'_>,
        path: &mut Path,
        matrix: &Matrix,
    ) -> Result<(), PdfError> {
        let mut points = self.points.iter().map(|point| {
            let [across, down] = point.map(unit);
            matrix.apply(Point { across, down })
        });
        let mut next = || points.next().unwrap_or_default();
        for verb in &self.verbs {
            match *verb {
                Verb::Close => path.close(job)?,
                Verb::Curve => path.curve_to(job, [next(), next(), next()])?,
                Verb::Line => path.line_to(job, next())?,
                Verb::Move => path.move_to(job, next())?,
            }
        }
        Ok(())
    }

    /// Adds `point`.
    fn reach(&mut self, point: [i32; 2]) {
        let [across, up] = point;
        let [left, bottom, right, top] = self.bounds.unwrap_or([across, up, across, up]);
        self.bounds = Some([
            left.min(across),
            bottom.min(up),
            right.max(across),
            top.max(up),
        ]);
        self.points.push(point);
    }
}

impl Outline for Traced {
    fn close(&mut self) {
        self.verbs.push(Verb::Close);
    }

    fn curve(&mut self, points: [[i32; 2]; 3]) {
        self.verbs.push(Verb::Curve);
        for point in points {
            self.reach(point);
        }
    }

    fn line(&mut self, to: [i32; 2]) {
        self.verbs.push(Verb::Line);
        self.reach(to);
    }

    fn start(&mut self, at: [i32; 2]) {
        self.verbs.push(Verb::Move);
        self.reach(at);
    }
}

/// The `FontBBox` of `owner`; none where absent or malformed, which drawing does not need, so
/// it is not warned of (9.6.4, 9.8.1).
pub(super) fn bounds(job: &Job<'_>, owner: &Object) -> Result<Option<[Fixed; 4]>, PdfError> {
    match data::numbers(job, owner, b"FontBBox") {
        Err(error) if error.code() == ErrorCode::Malformed => Ok(None),
        found => found,
    }
}

/// The `Flags` of `descriptor`, 0 where absent (9.8.2).
fn flags(job: &Job<'_>, descriptor: &Object) -> Result<i64, PdfError> {
    let listed = data::entry(job, descriptor, b"Flags")?;
    match *listed.value() {
        Object::Integer(value) => Ok(value),
        Object::Null => Ok(0),
        Object::Array(_)
        | Object::Boolean(_)
        | Object::Dictionary(_)
        | Object::Name(_)
        | Object::Real(_)
        | Object::Reference(_)
        | Object::Stream(..)
        | Object::String(_) => {
            job.warn("9.8.2", "a font's Flags are not an integer")?;
            Ok(0)
        }
    }
}

/// The program's stream the descriptor of `owner` lists, and whether as Type 1's.
fn file(job: &Job<'_>, owner: &Object) -> Result<Option<(Resolved, bool)>, PdfError> {
    let descriptor = data::entry(job, owner, b"FontDescriptor")?;
    for key in [b"FontFile".as_slice(), b"FontFile2", b"FontFile3"] {
        let found = data::entry(job, descriptor.value(), key)?;
        if !matches!(*found.value(), Object::Null) {
            return Ok(Some((found, key == b"FontFile")));
        }
    }
    Ok(None)
}

/// Each code's glyph (9.6.5.2, 9.6.5.4); `symbolic` is given for TrueType's rules only.
fn glyphs(program: &Program, encoding: &Encoding, symbolic: Option<bool>) -> Vec<Option<u32>> {
    let named = |code| {
        let name = encoding.name(code)?;
        program.named(name)
    };
    let Some(flagged) = symbolic else {
        return (0..=u8::MAX)
            .map(|code| {
                let found = if encoding.name(code).is_some() || encoding.base.is_some() {
                    named(code)
                } else {
                    program.built_in(code)
                };
                // What is missing is .notdef.
                Some(found.unwrap_or(0))
            })
            .collect();
    };
    let own = |code| program.built_in(code);
    if flagged && !encoding.present {
        return (0..=u8::MAX).map(own).collect();
    }
    // A nonsymbolic font without one names its codes by StandardEncoding (9.6.5.4).
    let filled = |code| {
        let name = encoding
            .name(code)
            .or_else(|| Base::Standard.glyph_name(code))?;
        program.named(name)
    };
    if flagged {
        return (0..=u8::MAX)
            .map(|code| own(code).or_else(|| filled(code)))
            .collect();
    }
    let found: Vec<Option<u32>> = (0..=u8::MAX).map(filled).collect();
    // A program that maps no name at all is read as a symbolic one.
    if found.iter().flatten().all(|glyph| *glyph == 0) {
        return (0..=u8::MAX).map(own).collect();
    }
    // What is left is mapped as 9.6.5.4 leaves open: by a symbol table, else blank.
    let symbol = |code: u8| program.mapped(Table::Symbol, 0xF000 | u32::from(code));
    (0..=u8::MAX)
        .zip(found)
        .map(|(code, glyph)| glyph.or_else(|| symbol(code)))
        .collect()
}

/// The font `font` (9.6, 9.7).
pub(super) fn load(run: &mut Run<'_, '_>, font: &Resolved) -> Result<Rc<Font>, PdfError> {
    let job = run.job;
    let key = font.id().map(|id| id.number);
    if let Some(tables) =
        key.and_then(|number| run.caches.fonts.loaded.tables.entries_mut().get(number))
    {
        let cache = &mut run.caches.fonts.loaded;
        let program = match (tables.file, tables.face) {
            (Some(id), _) => cache.program(job, &data::reference(id))?,
            (None, Some(face)) => cache.face(job, face)?,
            (None, None) => None,
        };
        return Ok(Rc::new(Font {
            id: font.id(),
            program,
            tables,
        }));
    }
    let owner = font.value();
    if !matches!(owner, Object::Dictionary(_)) {
        return Err(job.objects.malformed());
    }
    let (made, program, lasting) = made(run, owner)?;
    let size = made.bytes();
    job.reserve(size)?;
    let cache = &mut run.caches.fonts.loaded;
    let held = key.filter(|_number| lasting);
    if held.is_some() {
        cache.tables.entries_mut().trim(size, most(job));
    }
    let tables = Rc::new(made);
    job.lend(&tables, size)?;
    if let Some(number) = held {
        cache.tables.offer(job);
        cache
            .tables
            .entries_mut()
            .put(number, Rc::clone(&tables), size);
    }
    Ok(Rc::new(Font {
        id: font.id(),
        program,
        tables,
    }))
}

/// What the font `owner` gives, its program, and whether that can be found again.
fn made(
    run: &mut Run<'_, '_>,
    owner: &Object,
) -> Result<(Tables, Option<Rc<Embedded>>, bool), PdfError> {
    let job = run.job;
    let kind = data::entry(job, owner, b"Subtype")?;
    let is = |name: &[u8]| matches!(kind.value(), Object::Name(found) if found.as_slice() == name);
    let mut tables = Tables::default();
    if is(b"Type3") {
        let procedures = Procedures::read(job, owner)?;
        if let Some(found) = widths(job, owner, missing(job, owner)?)? {
            tables.measured = true;
            tables.rises = found
                .iter()
                .map(|width| width.map_or_else(Fixed::default, |known| procedures.rise(known)))
                .collect();
            let made: Vec<Option<Fixed>> = found
                .into_iter()
                .map(|width| width.map(|known| procedures.width(known)))
                .collect();
            tables.advances(&made);
        } else {
            job.warn("9.6.4", "a Type 3 font has no Widths")?;
        }
        tables.procedures = Some(procedures);
        return Ok((tables, None, true));
    }
    if is(b"CIDFontType0") || is(b"CIDFontType2") {
        return Err(job.objects.malformed());
    }
    let composed = if is(b"Type0") {
        let (composite, cid_font) = Composite::read(run, owner)?;
        tables.composite = Some(composite);
        tables.measured = true;
        Some(cid_font)
    } else {
        None
    };
    let described = composed.as_ref().map_or(owner, |cid_font| cid_font.value());
    tables.descriptor = described.get(b"FontDescriptor");
    let listed = file(job, described)?;
    tables.embedded = listed.is_some();
    let mut program = if let Some(found) = listed.as_ref() {
        let stream = &found.0;
        tables.file = stream.id();
        run.caches.fonts.loaded.program(job, stream)?
    } else {
        None
    };
    if composed.is_none() {
        let truetype = is(b"TrueType") && !listed.as_ref().is_some_and(|found| found.1);
        program = simple(run, owner, &mut tables, program, truetype)?;
    }
    let lasting = !tables.embedded || tables.file.is_some();
    Ok((tables, program, lasting))
}

/// Takes the work of looking up the names of 256 codes, at eight bytes scanned a unit.
pub(super) fn looked_up(job: &Job<'_>) -> Result<(), PdfError> {
    let scanned = u64::try_from(encoding::SCANNED).unwrap_or(u64::MAX);
    job.spend(scanned.saturating_mul(256) >> 3_u32)
}

/// Each code's advance: the width in `standard` of the names `program` gives the glyph `glyphs`
/// gives it; none where they have no width, or more than one (9.6.2.2).
fn metered(
    job: &Job<'_>,
    program: &Program,
    standard: &Standard,
    glyphs: &[Option<u32>],
) -> Result<Vec<Option<Fixed>>, PdfError> {
    // About as many look-ups as names.
    looked_up(job)?;
    looked_up(job)?;
    let mut named: Vec<(u32, u16)> = standard
        .widths
        .iter()
        .filter_map(|&(name, width)| Some((program.named(name)?, width)))
        .collect();
    named.sort_unstable();
    named.dedup();
    Ok(glyphs
        .iter()
        .map(|glyph| {
            let wanted = (*glyph)?;
            let at = named.partition_point(|entry| entry.0 < wanted);
            match *named.get(at..)? {
                [(found, width), ref rest @ ..]
                    if found == wanted && rest.first().is_none_or(|next| next.0 != wanted) =>
                {
                    Some(Fixed::from_i64(i64::from(width)))
                }
                _ => None,
            }
        })
        .collect())
}

/// The `MissingWidth` of the descriptor of `owner`, 0 without one (9.8.1).
fn missing(job: &Job<'_>, owner: &Object) -> Result<Fixed, PdfError> {
    let descriptor = data::entry(job, owner, b"FontDescriptor")?;
    let found = data::entry(job, descriptor.value(), b"MissingWidth")?;
    Ok(Fixed::from_object(found.value()).unwrap_or_default())
}

/// The most bytes fonts may hold.
fn most(job: &Job<'_>) -> u64 {
    job.objects.decoded_limit().min(HELD)
}

/// Whether what `code` stands for is known without the program: it has no name, or one of Annex D's,
/// `uniXXXX` or `uXXXX` (9.6.5.4).
fn resolves(encoding: &Encoding, code: u8) -> bool {
    if !encoding.present {
        return true;
    }
    let named = encoding
        .name(code)
        .or_else(|| Base::Standard.glyph_name(code));
    named.is_none_or(|name| {
        name == b".notdef"
            || !encoding::characters(name).is_empty()
            || encoding::roman_code(name).is_some()
    })
}

/// Takes a simple font's widths and glyphs from `embedded`, its program; gives the program
/// its glyphs are drawn from, which for one not embedded is a fallback face.
fn simple(
    run: &mut Run<'_, '_>,
    owner: &Object,
    tables: &mut Tables,
    embedded: Option<Rc<Embedded>>,
    truetype: bool,
) -> Result<Option<Rc<Embedded>>, PdfError> {
    let job = run.job;
    let descriptor = data::entry(job, owner, b"FontDescriptor")?;
    let given = widths(job, owner, missing(job, owner)?)?;
    tables.measured = given.is_some();
    tables.advances(&given.unwrap_or_else(|| vec![None; 256]));
    let encoding = Encoding::read(job, owner)?;
    looked_up(job)?;
    tables.blanks = (0..=u8::MAX)
        .map(|code| {
            let name = encoding
                .name(code)
                .or_else(|| Base::Standard.glyph_name(code));
            matches!(name, Some(b"space" | b"nonbreakingspace"))
        })
        .collect();
    let listed = data::entry(job, owner, b"BaseFont")?;
    let name = untagged(data::name(listed.value()).unwrap_or_default());
    // Its scan of the metrics costs less than the `looked_up` before it; an embedded font needs
    // it only without `Widths`.
    let standard = if tables.embedded && tables.measured {
        None
    } else {
        Standard::of(name)
    };
    let metrics = standard.as_ref().filter(|_found| !tables.measured);
    if metrics.is_none() && !tables.measured && tables.embedded {
        job.warn("9.6.2.1", "a font has no Widths")?;
    }
    tables.measured |= standard.is_some();
    if !tables.embedded {
        if let Some(found) = metrics {
            let made: Vec<Option<Fixed>> = (0..=u8::MAX)
                .map(|code| {
                    let width = found
                        .name(&encoding, code)
                        .and_then(|named| found.width(named));
                    width.map(|units| Fixed::from_i64(i64::from(units)))
                })
                .collect();
            tables.advances(&made);
        }
        return substituted(
            run,
            (name, descriptor.value()),
            tables,
            &encoding,
            standard.as_ref(),
        );
    }
    let Some(held) = embedded else {
        return Ok(None);
    };
    let symbolic = if truetype {
        // Symbolic, and not Nonsymbolic as well (9.8.2).
        Some(flags(job, descriptor.value())? & 0x24 == 4)
    } else {
        None
    };
    looked_up(job)?;
    tables.glyphs = glyphs(&held.program, &encoding, symbolic);
    if symbolic.is_some() {
        looked_up(job)?;
        let notdef = held.program.named(b".notdef");
        for ((code, slot), blank) in (0..=u8::MAX)
            .zip(tables.glyphs.iter_mut())
            .zip(&tables.blanks)
        {
            // A character without a glyph shows .notdef, which is no deviation.
            if slot.is_none() && !*blank && resolves(&encoding, code) {
                *slot = notdef;
            }
        }
        tables.encoding = Some(encoding);
    }
    if let Some(found) = metrics {
        let made = metered(job, &held.program, found, &tables.glyphs)?;
        tables.advances(&made);
    }
    Ok(Some(held))
}

/// The program in `bytes`, from `source`, and the bytes it holds; one that cannot be used is a
/// warning and none.
fn parsed(
    job: &Job<'_>,
    source: Option<Source>,
    bytes: Option<Vec<u8>>,
) -> Result<(Option<Rc<Embedded>>, u64), PdfError> {
    let mut made = None;
    let mut size = TABLE_SIZE;
    if let Some(read) = bytes {
        job.spend(u64::try_from(read.len()).unwrap_or(u64::MAX))?;
        // Its reading's work counts though it fails, as the failure is kept.
        let mut spent = 0;
        let parsed = Program::parse(read, &mut spent);
        job.spend(spent)?;
        match parsed {
            Ok(program) => {
                size = program.held();
                made = Some(Rc::new(Embedded { program, source }));
            }
            Err(Fault::Limit) if job.objects.strict() => return Err(job.limit()),
            Err(Fault::Broken | Fault::Limit) => job.warn("9.9", UNUSABLE)?,
        }
    }
    Ok((made, size))
}

/// The fallback face of a font fixed pitch, serif, italic and bold as `style` gives (9.8.2).
const fn picked(style: [bool; 4]) -> Face {
    match style {
        [true, _, false, false] => Face::Fixed,
        [true, _, false, true] => Face::FixedBold,
        [true, _, true, true] => Face::FixedBoldItalic,
        [true, _, true, false] => Face::FixedItalic,
        [false, true, false, false] => Face::Serif,
        [false, true, false, true] => Face::SerifBold,
        [false, true, true, true] => Face::SerifBoldItalic,
        [false, true, true, false] => Face::SerifItalic,
        [false, false, false, false] => Face::Sans,
        [false, false, false, true] => Face::SansBold,
        [false, false, true, true] => Face::SansBoldItalic,
        [false, false, true, false] => Face::SansItalic,
    }
}

/// Takes the glyphs of a simple font not embedded, `name` of `descriptor`, and the metrics
/// `standard`, from a fallback face where its advances are known; its codes named by its
/// encoding, else the built-in one (9.6.5.2, 9.8.2). Gives the face.
fn substituted(
    run: &mut Run<'_, '_>,
    (name, descriptor): (&[u8], &Object),
    tables: &mut Tables,
    encoding: &Encoding,
    standard: Option<&Standard>,
) -> Result<Option<Rc<Embedded>>, PdfError> {
    let job = run.job;
    if !tables.measured {
        return Ok(None);
    }
    let flags = if standard.is_some() {
        0
    } else {
        flags(job, descriptor)?
    };
    let built_in = |code: u8| match standard {
        Some(found) => found.built_in.get(usize::from(code)).copied().flatten(),
        // Symbolic, and not Nonsymbolic as well: none is known.
        None if flags & 0x24 == 4 => None,
        None => Base::Standard.glyph_name(code),
    };
    let named = |code: u8| {
        let own = encoding.base.is_none().then(|| built_in(code));
        encoding.name(code).or_else(|| own.flatten())
    };
    let face = if let Some(found) = standard {
        found.face
    } else {
        let set = |bit: i64| flags & bit != 0;
        let number = |key: &[u8]| -> Result<Fixed, PdfError> {
            let found = data::entry(job, descriptor, key)?;
            Ok(Fixed::from_object(found.value()).unwrap_or_default())
        };
        let says = |word: &[u8]| name.windows(word.len()).any(|part| part == word);
        // FixedPitch, Serif, Italic and ForceBold, or what the name and descriptor say.
        picked([
            set(1),
            set(2),
            set(0x40)
                || number(b"ItalicAngle")? != Fixed::default()
                || says(b"Italic")
                || says(b"Oblique"),
            set(0x4_0000) || number(b"FontWeight")? >= Fixed::from_i64(600) || says(b"Bold"),
        ])
    };
    tables.face = Some(face);
    tables.bbox = standard.map(|found| found.bbox);
    let program = run.caches.fonts.loaded.face(job, face)?;
    if let Some(held) = program.as_ref() {
        looked_up(job)?;
        tables.glyphs = (0..=u8::MAX)
            .map(|code| held.program.named(named(code)?))
            .collect();
    }
    Ok(program)
}

/// The ranges of `W` or `W2` of `owner`, `COUNT` numbers to a CID, counted beside `held`
/// bytes (9.7.4.3).
fn spans<const COUNT: usize>(
    job: &Job<'_>,
    (owner, key): (&Object, &[u8]),
    held: u64,
) -> Result<Ranges<[Fixed; COUNT]>, PdfError> {
    let mut ranges = Ranges::default();
    let filled = spread(job, (owner, key), held, &mut ranges);
    let _all: Option<()> = job.tolerate(filled, "9.7.4.3", "a CIDFont's widths are malformed")?;
    Ok(ranges)
}

/// Fills `ranges` from `key` of `owner` up to what is malformed.
fn spread<const COUNT: usize>(
    job: &Job<'_>,
    (owner, key): (&Object, &[u8]),
    held: u64,
    ranges: &mut Ranges<[Fixed; COUNT]>,
) -> Result<(), PdfError> {
    let malformed = || job.objects.malformed();
    let cid = |value: &Object| {
        Fixed::from_object(value)
            .map(Fixed::floor)
            .and_then(|found| u64::try_from(found.min(LAST_CID.saturating_add(1))).ok())
            .ok_or_else(malformed)
    };
    let figure = |value: &Object| {
        let found = data::resolve(job, value)?;
        Fixed::from_object(found.value()).ok_or_else(malformed)
    };
    let last_cid = u64::try_from(LAST_CID).unwrap_or(0);
    let mut items = data::array(job, owner, key, usize::MAX)?.into_iter();
    while let Some(head) = items.next() {
        job.spend(16)?;
        let first = cid(head.value())?;
        let second = items.next().ok_or_else(malformed)?;
        let mut value = [Fixed::default(); COUNT];
        if let Some(listed) = data::items(second.value()) {
            let mut rest = listed.iter();
            let mut at = first;
            while rest.len() > 0 {
                for slot in &mut value {
                    *slot = figure(rest.next().ok_or_else(malformed)?)?;
                }
                if at <= last_cid {
                    job.fits(
                        held.saturating_add(ranges.bytes())
                            .saturating_add(RANGE.saturating_mul(2)),
                    )?;
                    ranges.put(at, at, value);
                }
                at = at.saturating_add(1);
            }
        } else {
            let last = cid(second.value())?;
            for slot in &mut value {
                *slot = figure(items.next().ok_or_else(malformed)?.value())?;
            }
            job.fits(
                held.saturating_add(ranges.bytes())
                    .saturating_add(RANGE.saturating_mul(2)),
            )?;
            ranges.put(first, last.min(last_cid), value);
        }
    }
    Ok(())
}

/// `name` without a subset tag (9.9.2).
fn untagged(name: &[u8]) -> &[u8] {
    let tagged = name
        .get(..7)
        .is_some_and(|tag| tag.iter().take(6).all(u8::is_ascii_uppercase) && tag.ends_with(b"+"));
    if tagged {
        name.get(7..).unwrap_or_default()
    } else {
        name
    }
}

/// A coordinate of an outline.
fn unit(value: i32) -> Fixed {
    Fixed::from_bits(i64::from(value) << 16_u32)
}

/// Each code's width from `Widths` and `FirstChar`, `fallback` outside them, none where an entry
/// is no number; none without `Widths` or an integral `FirstChar`, or where `Widths` is malformed
/// (9.6.2.1).
fn widths(
    job: &Job<'_>,
    owner: &Object,
    fallback: Fixed,
) -> Result<Option<Vec<Option<Fixed>>>, PdfError> {
    let message = "a font's Widths are malformed";
    let read = data::array(job, owner, b"Widths", usize::MAX);
    let Some(items) = job
        .tolerate(read, "9.6.2.1", message)?
        .filter(|items| !items.is_empty())
    else {
        return Ok(None);
    };
    let listed = data::entry(job, owner, b"FirstChar")?;
    let integral =
        Fixed::from_object(listed.value()).filter(|value| Fixed::from_i64(value.floor()) == *value);
    let Some(first) = integral.map(Fixed::floor) else {
        job.warn("9.6.2.1", "a font's FirstChar is not an integer")?;
        return Ok(None);
    };
    let mut found = vec![Some(fallback); 256];
    let mut bad = false;
    for (index, item) in items.iter().enumerate() {
        job.spend(1)?;
        let code = first.saturating_add(i64::try_from(index).unwrap_or(i64::MAX));
        let Some(slot) = usize::try_from(code)
            .ok()
            .and_then(|place| found.get_mut(place))
        else {
            if code > 255 {
                break;
            }
            continue;
        };
        *slot = Fixed::from_object(item.value());
        bad |= slot.is_none();
    }
    if bad {
        job.warn("9.6.2.1", message)?;
    }
    Ok(Some(found))
}
