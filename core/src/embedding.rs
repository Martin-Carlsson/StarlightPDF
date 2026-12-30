//! Fonts added to a document, embedded as Type 0 fonts (ISO 32000-2:2020, 9.7, 9.8, 9.9, 9.10.3).

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::sync::Arc;
use core::cell::Cell;
use core::fmt::{self, Debug, Formatter};
use core::iter::once;

use crate::crypto::md5::Md5;
use crate::font_program::shape::Shaper;
use crate::font_program::subset::{is_separable, measured, smaller};
use crate::font_program::truetype::facts::{self, Facts, Refusal};
use crate::font_program::{Fault, Ignored, Program, Table};
use crate::input::{Reads, Source};
use crate::limits::{Charge, mapped, reserved};
use crate::objects::ObjectId;
use crate::overlay::{Data, Dictionary, Object, Produce};
use crate::page::display::{SCALE, decimal};
use crate::pull::{self, Pull, number};
use crate::raster::copy;
use crate::render::fixed::{quotient, saturated};
use crate::render::{FONTS, allocate, tagged};
use crate::store::{Held, Objects, Store, work_limit};
use crate::writer::highest_first;
use crate::{ErrorCode, PdfError};

/// The bytes a shared text takes beside its own: its two counts.
const COUNTS: usize = 16;

/// The name of the `CMap` of a font of which a glyph has two codes.
const ENCODING: &str = "SL-Spare-H";

/// The most entries of a section of a `CMap`, as its format takes no more.
const ENTRIES: usize = 100;

/// The most objects a font takes.
pub(crate) const OBJECTS: usize = 6;

/// The bytes a source of unknown size is first read by.
const STEP: usize = 0x1_0000;

/// A font added and what of it is drawn.
#[derive(Clone, Debug)]
pub(crate) struct Added {
    /// The codes drawn.
    codes: Arc<Codes>,
    /// The font.
    file: Arc<File>,
    /// What `codes` and the objects made of them hold.
    held: Option<Arc<Held>>,
    /// Its objects, once drawn: the Type 0 font, its `CIDFont`, descriptor, program and `ToUnicode`,
    /// and its `Encoding` where a glyph has two codes.
    ids: Vec<ObjectId>,
    /// Whether every glyph is embedded.
    whole: bool,
}

impl Added {
    /// The code to draw `glyph` by as `text`, with `more` codes drawn beside its own: its CID, else,
    /// where another text has that, the highest free.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Unsupported`] without a CID or a free code, [`ErrorCode::LimitExceeded`] out of work.
    pub(crate) fn code(
        &self,
        objects: Objects<'_>,
        (text, glyph): (&str, u32),
        more: &Codes,
    ) -> Result<u16, PdfError> {
        let own = self.file.cid(glyph);
        for code in own
            .into_iter()
            .flat_map(|cid| once(cid).chain((1..=u16::MAX).rev()))
        {
            spend(objects, 1)?;
            let holder = self.codes.get(&code).or_else(|| more.get(&code));
            if holder.is_none_or(|found| *found.0 == *text && found.1 == glyph) {
                return Ok(code);
            }
        }
        Err(PdfError::new(ErrorCode::Unsupported, objects.operation()))
    }

    /// This with the codes `more` drawn too, whole where `whole`, and its objects, new ones numbered
    /// from `next` on; none where they stay.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::StaleHandle`] where another text took a code since, [`ErrorCode::LimitExceeded`] out of work or object numbers, [`ErrorCode::BudgetExceeded`] out of memory.
    pub(crate) fn drawn(
        &self,
        objects: Objects<'_>,
        (more, whole): (&Codes, bool),
        next: &mut u32,
    ) -> Result<(Self, Vec<Object>), PdfError> {
        let operation = objects.operation();
        let mut added = self.clone();
        added.whole |= whole;
        let known = more
            .iter()
            .all(|(code, own)| self.codes.get(code) == Some(own));
        if (known && added.whole == self.whole) || (more.is_empty() && self.codes.is_empty()) {
            return Ok((added, Vec::new()));
        }
        let mut codes = Codes::clone(&self.codes);
        for (code, own) in more {
            if codes
                .insert(*code, own.clone())
                .is_some_and(|held| held != *own)
            {
                return Err(PdfError::new(ErrorCode::StaleHandle, operation));
            }
        }
        let spare = codes
            .iter()
            .any(|(code, own)| self.file.cid(own.1) != Some(*code));
        let count = OBJECTS.saturating_sub(usize::from(!spare));
        while added.ids.len() < count {
            let number = *next;
            *next = number
                .checked_add(1)
                .ok_or_else(|| PdfError::new(ErrorCode::LimitExceeded, operation))?;
            added.ids.push(ObjectId {
                generation: 0,
                number,
            });
        }
        let glyphs: BTreeSet<u32> = codes.values().map(|own| own.1).collect();
        let texts = codes
            .values()
            .map(|own| size(own.0.len().saturating_add(COUNTS)));
        let entries = mapped::<u16, (Arc<str>, u32)>(codes.len())
            .saturating_add(mapped::<u32, ()>(glyphs.len()))
            .saturating_add(texts.fold(0, u64::saturating_add));
        added.codes = Arc::new(codes);
        let made = added.objects(objects, glyphs)?;
        let bytes = made
            .iter()
            .map(Object::held)
            .fold(entries, u64::saturating_add);
        added.held = Some(Arc::new(self.file.held.hold(bytes, operation)?));
        Ok((added, made))
    }

    /// The font.
    pub(crate) fn file(&self) -> &File {
        &self.file
    }

    /// The numbers of its objects, none until drawn, that of the Type 0 font first, of its `CIDFont`
    /// second and of its program fourth.
    pub(crate) fn ids(&self) -> &[ObjectId] {
        &self.ids
    }

    /// Whether every glyph is embedded.
    pub(crate) const fn is_whole(&self) -> bool {
        self.whole
    }

    /// `added`, not drawn, whole where `asked` or it allows no subset.
    pub(crate) fn new(added: File, asked: bool) -> Self {
        let whole = asked || !added.facts.subset;
        Self {
            codes: Arc::default(),
            file: Arc::new(added),
            held: None,
            ids: Vec::new(),
            whole,
        }
    }

    /// This, its first object `reserved` where given and it has none.
    pub(crate) fn numbered(&self, reserved: Option<ObjectId>) -> Self {
        let mut added = self.clone();
        if added.ids.is_empty() {
            added.ids.extend(reserved);
        }
        added
    }

    /// Its objects as [`Self::ids`] lists them, of the `glyphs` drawn (9.7.4, 9.7.6.1, 9.8.1).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] out of work.
    fn objects(
        &self,
        objects: Objects<'_>,
        glyphs: BTreeSet<u32>,
    ) -> Result<Vec<Object>, PdfError> {
        let file = &*self.file;
        let name = Object::Name(if self.whole {
            file.name().as_bytes().to_vec()
        } else {
            tagged(file.name().as_bytes(), file.tag(&glyphs))
        });
        let refer = |place: usize| {
            self.ids
                .get(place)
                .copied()
                .map_or(Object::Null, Object::Reference)
        };
        let compact = file.is_compact();
        let mut font = dictionary([
            ("Type", named("Font")),
            ("Subtype", named("Type0")),
            ("BaseFont", name.clone()),
            ("Encoding", named("Identity-H")),
            ("DescendantFonts", Object::Array(vec![refer(1)])),
            ("ToUnicode", refer(4)),
        ]);
        let system = |ordering: &str| {
            Object::Dictionary(dictionary([
                ("Registry", Object::String(b"Adobe".to_vec())),
                ("Ordering", Object::String(ordering.into())),
                ("Supplement", Object::Integer(0)),
            ]))
        };
        let widths = glyphs
            .iter()
            .filter_map(|glyph| {
                let cid = Object::Integer(file.cid(*glyph)?.into());
                Some([cid, Object::Array(vec![real(file.advance(*glyph))])])
            })
            .flatten()
            .collect();
        let mut descendant = dictionary([
            ("Type", named("Font")),
            (
                "Subtype",
                named(if compact {
                    "CIDFontType0"
                } else {
                    "CIDFontType2"
                }),
            ),
            ("BaseFont", name.clone()),
            ("CIDSystemInfo", system("Identity")),
            ("FontDescriptor", refer(2)),
            ("W", Object::Array(widths)),
        ]);
        if !compact {
            descendant.extend(dictionary([("CIDToGIDMap", named("Identity"))]));
        }
        let texts = self.codes.iter().map(|(code, own)| {
            let text: Vec<String> = own
                .0
                .encode_utf16()
                .map(|unit| format!("{unit:04X}"))
                .collect();
            format!("<{code:04X}> <{}>\n", text.concat())
        });
        let unicode = cmap(
            ("SL-Unicode", "UCS", 2),
            "bfchar",
            &texts.collect::<Vec<_>>(),
        );
        let mut made = vec![
            Object::Dictionary(descendant),
            Object::Dictionary(file.descriptor(name, refer(3))),
            self.program(objects, glyphs)?,
            Object::Stream(Vec::new(), Box::new(Data::Bytes(unicode.into()))),
        ];
        if self.ids.len() == OBJECTS {
            for entry in font.iter_mut().filter(|entry| entry.0 == b"Encoding") {
                entry.1 = refer(5);
            }
            let cids = self
                .codes
                .iter()
                .filter_map(|(code, own)| Some(format!("<{code:04X}> {}\n", file.cid(own.1)?)));
            let encoding = cmap(
                (ENCODING, "Identity", 1),
                "cidchar",
                &cids.collect::<Vec<_>>(),
            );
            made.push(Object::Stream(
                dictionary([
                    ("Type", named("CMap")),
                    ("CMapName", named(ENCODING)),
                    ("CIDSystemInfo", system("Identity")),
                ]),
                Box::new(Data::Bytes(encoding.into())),
            ));
        }
        made.insert(0, Object::Dictionary(font));
        Ok(made)
    }

    /// The stream of its program, of the `glyphs` drawn or whole (9.9.1).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] out of work or past what a font read back may hold.
    fn program(&self, objects: Objects<'_>, glyphs: BTreeSet<u32>) -> Result<Object, PdfError> {
        let program = &self.file.program;
        let smaller = if self.whole {
            None
        } else {
            measured(program, &glyphs, &kept, &|steps| spend(objects, steps))?
        };
        let length = size(smaller.unwrap_or_else(|| program.bytes().len()));
        if length > most(objects) {
            return Err(faulty(objects, &Fault::Limit));
        }
        let entry = if self.file.is_compact() {
            ("Subtype", named("OpenType"))
        } else {
            (
                "Length1",
                Object::Integer(i64::try_from(length).unwrap_or(i64::MAX)),
            )
        };
        let data = Embedded {
            file: Arc::clone(&self.file),
            glyphs: smaller.map(|_length| glyphs),
            length,
        };
        Ok(Object::Stream(
            dictionary([entry]),
            Box::new(Data::Produced(Arc::new(data))),
        ))
    }
}

/// The texts drawn, each with its glyph, by code.
pub(crate) type Codes = BTreeMap<u16, (Arc<str>, u32)>;

/// The program of a font, made as it is read.
#[derive(Debug)]
struct Embedded {
    /// The font.
    file: Arc<File>,
    /// The glyphs it holds; all where none.
    glyphs: Option<BTreeSet<u32>>,
    /// Its bytes.
    length: u64,
}

impl Produce for Embedded {
    fn charged(&self) -> bool {
        false
    }

    fn held(&self) -> u64 {
        self.glyphs.as_ref().map_or(0, |_glyphs| self.length)
    }

    fn length(&self, _asking: Objects<'_>) -> Result<u64, PdfError> {
        Ok(self.length)
    }

    fn reader<'asking>(
        &self,
        asking: Objects<'asking>,
    ) -> Result<Box<dyn Pull + 'asking>, PdfError> {
        let whole = || Box::new(pull::Held::new(Arc::clone(&self.file)));
        let Some(glyphs) = self.glyphs.as_ref() else {
            return Ok(whole());
        };
        let mut charge = asking.memory();
        charge.take(self.length, asking.operation())?;
        let room = |length| allocate::room(length, asking.operation());
        let program = &self.file.program;
        let made = smaller(
            program,
            glyphs,
            (&kept, true),
            (&|steps| spend(asking, steps), &room),
        )?;
        Ok(match made {
            Some(bytes) => Box::new(pull::Held::new(Box::new(Made {
                _charge: charge,
                bytes,
            }))),
            None => whole(),
        })
    }

    fn write(
        &self,
        asking: Objects<'_>,
        out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>,
    ) -> Result<(), PdfError> {
        copy(&mut *self.reader(asking)?, out)
    }
}

/// A font file that may be embedded.
pub(crate) struct File {
    /// The CIDs of its glyphs, of a CID-keyed one, 0 for none; else a glyph's number is its CID.
    cids: Option<Vec<u16>>,
    /// What its tables say.
    facts: Facts,
    /// What it holds.
    held: Held,
    /// Its program.
    program: Program,
}

impl File {
    /// The advance of `glyph`, as [`Self::thousandths`].
    pub(crate) fn advance(&self, glyph: u32) -> i64 {
        self.thousandths(self.program.measured(glyph).unwrap_or(0))
    }

    /// Checks the outline of `glyph`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged one, [`ErrorCode::LimitExceeded`] past a limit or out of work.
    pub(crate) fn check(&self, objects: Objects<'_>, glyph: u32) -> Result<(), PdfError> {
        let (steps, fault) = match self.program.outline(glyph, &mut Ignored) {
            Ok((steps, flawed)) => (steps, flawed.then_some(Fault::Broken)),
            Err((fault, steps)) => (steps, Some(fault)),
        };
        spend(objects, steps)?;
        fault.map_or(Ok(()), |found| Err(faulty(objects, &found)))
    }

    /// The CID of `glyph`; none selects it where none.
    fn cid(&self, glyph: u32) -> Option<u16> {
        match self.cids {
            Some(ref cids) => cids
                .get(usize::try_from(glyph).ok()?)
                .copied()
                .filter(|cid| *cid != 0),
            None => u16::try_from(glyph).ok(),
        }
    }

    /// The font descriptor of `name` and `program` (9.8.1, 9.8.2).
    fn descriptor(&self, name: Object, program: Object) -> Dictionary {
        let facts = &self.facts;
        let units = |value: i16| real(self.thousandths(value.into()));
        let [descent, ascent] = facts.reach;
        // Symbolic, as it has characters past the standard Latin ones; FixedPitch; Italic.
        let flags = 4 | i64::from(facts.monospaced) | (i64::from(facts.angle != 0_i32) << 6_u32);
        let file = if self.is_compact() {
            "FontFile3"
        } else {
            "FontFile2"
        };
        dictionary([
            ("Type", named("FontDescriptor")),
            ("FontName", name),
            ("Flags", Object::Integer(flags)),
            ("FontBBox", Object::Array(facts.bounds.map(units).into())),
            ("ItalicAngle", real(facts.angle.into())),
            ("Ascent", units(ascent)),
            ("Descent", units(descent)),
            ("CapHeight", units(facts.capitals.unwrap_or(ascent))),
            // No table gives it.
            ("StemV", Object::Integer(0)),
            (file, program),
        ])
    }

    /// The glyph `cmap` gives `character`, where a CID selects it.
    pub(crate) fn glyph(&self, character: char) -> Option<u16> {
        let glyph = self.program.mapped(Table::Unicode, character.into())?;
        let _cid: u16 = self.cid(glyph)?;
        u16::try_from(glyph).ok()
    }

    /// Whether its outlines are of CFF.
    const fn is_compact(&self) -> bool {
        self.program.is_compact()
    }

    /// Its PostScript name.
    pub(crate) const fn name(&self) -> &Arc<str> {
        &self.facts.name
    }

    /// How far below and above the baseline its characters' boxes reach, as [`Self::thousandths`].
    pub(crate) fn reach(&self) -> [i64; 2] {
        self.facts.reach.map(|value| self.thousandths(value.into()))
    }

    /// The font file in `source`, for the document of `store`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for no font or a damaged one, [`ErrorCode::Unsupported`] for one of a format that is not embedded or that allows no embedding, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::Io`] if `source` fails, [`ErrorCode::Busy`] inside a read of it.
    pub(crate) fn read(
        store: &Arc<Store>,
        source: &Source,
        operation: &'static str,
    ) -> Result<Self, PdfError> {
        let left = Cell::new(work_limit(store.objects(operation), 0));
        let objects = store.objects(operation).worked(&left);
        let mut charge = objects.memory();
        let bytes = all(objects, source, &mut charge)?;
        let paid = reserved::<u8>(bytes.capacity());
        let facts = facts::read(&bytes).map_err(|refusal| {
            let code = match refusal {
                Refusal::Broken => ErrorCode::Malformed,
                Refusal::Unsupported => ErrorCode::Unsupported,
            };
            PdfError::new(code, operation)
        })?;
        let mut spent = 0;
        let parsed = Program::parse(bytes, None, &mut spent);
        // Whether it is separable takes as much again at most.
        spend(objects, spent.saturating_mul(2))?;
        let program = parsed.map_err(|fault| faulty(objects, &fault))?;
        if program.is_damaged()
            || !program.is_whole()
            || !is_separable(&program, &|steps| spend(objects, steps))?
        {
            return Err(faulty(objects, &Fault::Broken));
        }
        let cids = program.cids();
        let listed = cids
            .as_ref()
            .map_or(0_u64, |list| reserved::<u16>(list.capacity()));
        charge.take(
            program
                .held()
                .saturating_sub(paid)
                .saturating_add(listed)
                .saturating_add(mapped::<Arc<str>, Added>(1))
                .saturating_add(reserved::<Self>(1)),
            operation,
        )?;
        let mut held = store.hold(0, operation)?;
        held.keep(&mut charge, u64::MAX);
        Ok(Self {
            cids,
            facts,
            held,
            program,
        })
    }

    /// Whether `other` is the same file.
    pub(crate) fn same(&self, other: &Self) -> bool {
        self.program.bytes() == other.program.bytes()
    }

    /// What shapes its text.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] out of work.
    pub(crate) fn shaper(&self, objects: Objects<'_>) -> Result<Shaper<'_>, PdfError> {
        let selects = |asking: Objects<'_>, glyph: u16| {
            let number = u32::from(glyph);
            if number >= self.program.glyphs() || self.cid(number).is_none() {
                return Ok(false);
            }
            match self.check(asking, number) {
                Err(error) if error.code() == ErrorCode::Malformed => Ok(false),
                checked => checked.map(|()| true),
            }
        };
        Shaper::new(objects, &self.program, Box::new(selects))
    }

    /// The tag of a subset of `glyphs`, from them and the file's checksum (9.9.2).
    fn tag(&self, glyphs: &BTreeSet<u32>) -> u32 {
        let mut hash = Md5::default();
        for value in once(&self.facts.sum).chain(glyphs) {
            let mut word = Vec::with_capacity(4);
            highest_first(&mut word, u64::from(*value), 4);
            hash.update(&word);
        }
        number(hash.finish().get(..4).unwrap_or_default())
    }

    /// `value`, in units of the font, in thousandths of an em with 16 fraction bits.
    pub(crate) fn thousandths(&self, value: i64) -> i64 {
        let scaled = i128::from(value).saturating_mul(1000 << 16_u32);
        quotient(scaled, self.facts.units.into()).map_or(0, saturated)
    }
}

impl AsRef<[u8]> for File {
    fn as_ref(&self) -> &[u8] {
        self.program.bytes()
    }
}

impl Debug for File {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_struct("File")
            .field("name", &self.facts.name)
            .finish_non_exhaustive()
    }
}

/// A program made, charged while it is read.
struct Made<'asking> {
    /// What its bytes take.
    _charge: Charge<'asking>,
    /// They.
    bytes: Vec<u8>,
}

impl AsRef<[u8]> for Made<'_> {
    fn as_ref(&self) -> &[u8] {
        &self.bytes
    }
}

/// The bytes of `source`, at most what a font read back may hold, their buffer charged to `charge`.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] past that or out of work, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::Io`] if `source` fails, [`ErrorCode::Busy`] inside a read of it.
fn all(
    objects: Objects<'_>,
    source: &Source,
    charge: &mut Charge<'_>,
) -> Result<Vec<u8>, PdfError> {
    let operation = objects.operation();
    let past = || PdfError::new(ErrorCode::LimitExceeded, operation);
    let most = usize::try_from(most(objects)).unwrap_or(usize::MAX);
    // A byte more tells the end.
    let mut more = if source.forward_only() {
        STEP
    } else {
        let given = usize::try_from(source.size(operation)?).unwrap_or(usize::MAX);
        if given > most {
            return Err(past());
        }
        given.saturating_add(1)
    };
    let reads = Reads::new(source, objects.work());
    let mut bytes = Vec::new();
    loop {
        let start = bytes.len();
        let end = start.saturating_add(more).min(most.saturating_add(1));
        charge.reserve(&mut bytes, end.saturating_sub(start), operation)?;
        bytes.resize(end, 0);
        let place = u64::try_from(start).unwrap_or(u64::MAX);
        let count = reads.read(place, bytes.get_mut(start..).unwrap_or_default(), operation)?;
        bytes.truncate(start.saturating_add(count));
        if bytes.len() > most {
            return Err(past());
        }
        if bytes.len() < end {
            return Ok(bytes);
        }
        more = bytes.len().max(STEP);
    }
}

/// A `CMap` of 2-byte codes, its name, ordering and type, whose sections `kind` hold `entries`
/// (9.7.5.3, 9.10.3).
fn cmap((name, ordering, form): (&str, &str, u8), kind: &str, entries: &[String]) -> Vec<u8> {
    let sections: Vec<String> = entries
        .chunks(ENTRIES)
        .map(|part| format!("{} begin{kind}\n{}end{kind}\n", part.len(), part.concat()))
        .collect();
    format!(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
         /CIDSystemInfo << /Registry (Adobe) /Ordering ({ordering}) /Supplement 0 >> def\n\
         /CMapName /{name} def\n/CMapType {form} def\n\
         1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n{}endcmap\n\
         CMapName currentdict /CMap defineresource pop\nend\nend\n",
        sections.concat()
    )
    .into_bytes()
}

/// A dictionary of `entries`.
fn dictionary<const COUNT: usize>(entries: [(&str, Object); COUNT]) -> Dictionary {
    entries.map(|(key, value)| (key.into(), value)).into()
}

/// The error of `fault` in a font.
fn faulty(objects: Objects<'_>, fault: &Fault) -> PdfError {
    let code = match *fault {
        Fault::Broken => ErrorCode::Malformed,
        Fault::Limit => ErrorCode::LimitExceeded,
    };
    PdfError::new(code, objects.operation())
}

/// Whether a subset keeps the table of `tag`, beside those of its glyphs: those an OpenType font has
/// and its instructions (ISO/IEC 14496-22, 5; 9.9.1). Others may hold glyphs not drawn.
const fn kept(tag: &[u8]) -> bool {
    matches!(
        tag,
        b"OS/2"
            | b"cmap"
            | b"cvt "
            | b"fpgm"
            | b"head"
            | b"hhea"
            | b"hmtx"
            | b"maxp"
            | b"name"
            | b"post"
            | b"prep"
    )
}

/// The most bytes a font read back may hold.
fn most(objects: Objects<'_>) -> u64 {
    objects.decoded_limit().min(FONTS)
}

/// The name `text`.
fn named(text: &str) -> Object {
    Object::Name(text.into())
}

/// The number with 16 fraction bits `value`.
fn real(value: i64) -> Object {
    let units = i128::from(value).saturating_mul(SCALE) >> 16_u32;
    Object::Real(decimal(units).parse().unwrap_or_default())
}

/// `length` in 64 bits.
fn size(length: usize) -> u64 {
    u64::try_from(length).unwrap_or(u64::MAX)
}

/// Takes `steps` of the work of `objects`, where bounded.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] past it.
pub(crate) fn spend(objects: Objects<'_>, steps: u64) -> Result<(), PdfError> {
    objects
        .work()
        .map_or(Ok(()), |work| work.take(steps, objects.operation()))
}
