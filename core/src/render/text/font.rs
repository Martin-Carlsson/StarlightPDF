//! Fonts: from codes to glyphs and advances (ISO 32000-2:2020, 9.6 to 9.9).

mod cache;
pub(crate) mod coding;
mod composite;
mod simple;

pub(super) use cache::load;
pub(crate) use cache::{Cache, HELD};
pub(super) use simple::Encoding;
pub(crate) use simple::latin;

use alloc::collections::BTreeMap;
use alloc::rc::Rc;
use core::cell::{Cell, OnceCell, RefCell};

use crate::font_program::encoding::{self, Base};
use crate::font_program::{Outline, Program};
use crate::objects::ObjectId;
use crate::overlay::Object;
use crate::render::data::{self, Resolved};
use crate::render::fixed::Fixed;
use crate::render::geometry::{Area, Matrix, Point};
use crate::render::interpret::Run;
use crate::render::job::Job;
use crate::render::path::Path;
use crate::render::text::bundled::Face;
use crate::render::text::cmap::Cmap;
use crate::render::text::type3::Procedures;
use crate::{ErrorCode, PdfError};
use cache::Embedded;
use coding::Coded;
use composite::{Composite, descendant};
use simple::{MALFORMED, holder, missing, named, simple, stand_in, untagged, widths};

/// The bytes a font's dictionary gives at least.
const TABLE_SIZE: u64 = 0x1100;

/// The thousand of glyph space (9.2.4).
pub(crate) const THOUSAND: Fixed = Fixed::from_i64(1000);

/// The warning of a program that cannot be used.
const UNUSABLE: &str = "an embedded font program cannot be used";

/// A code and what the font says of it.
#[derive(Clone, Copy)]
pub(crate) struct Code {
    /// The advance, in the font's units, or what stands in for it.
    pub advance: Fixed,
    /// Its bytes.
    pub length: usize,
    /// Its advance is known.
    pub measured: bool,
    /// The position vector of vertical writing.
    pub origin: [Fixed; 2],
    /// Rendering may place what follows it: its advance is known or, outside strict, stood in for.
    pub placed: bool,
    /// How far up the advance goes, in the font's units: a Type 3 font's may.
    pub rise: Fixed,
    /// The code, or its CID.
    pub selector: u32,
    /// It is the single byte 32, which `Tw` widens.
    pub spaced: bool,
}

/// A font as text uses it.
pub(crate) struct Font {
    /// Its dictionary.
    given: Resolved,
    /// Its dictionary; none for one given directly.
    id: Option<ObjectId>,
    /// Its program; none is embedded, or it cannot be used.
    program: Option<Rc<Embedded>>,
    /// What its dictionary gives.
    tables: Rc<Tables>,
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

    /// Its dictionary's `BaseFont`, resolved; none for Type 3, which has none (9.6.4, 9.9.2).
    ///
    /// # Errors
    ///
    /// As [`data::entry`]: [`ErrorCode::Malformed`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Unsupported`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
    pub(crate) fn base_font(&self, job: &Job<'_>) -> Result<Option<Resolved>, PdfError> {
        if self.tables.procedures.is_some() {
            return Ok(None);
        }
        data::entry(job, self.given.value(), b"BaseFont").map(Some)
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

    /// The program `code` draws from: its own, or the face lent for its glyph.
    ///
    /// # Errors
    ///
    /// As `Cache::face`: [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`] under strict, [`ErrorCode::Cancelled`] or [`ErrorCode::StaleHandle`].
    fn drawing(
        &self,
        job: &Job<'_>,
        cache: &mut Cache,
        code: &Code,
    ) -> Result<Option<Rc<Embedded>>, PdfError> {
        let index = usize::try_from(code.selector).unwrap_or(usize::MAX);
        let lent = self.tables.lent.get(index).copied().flatten();
        lent.map_or_else(|| Ok(self.program.clone()), |face| cache.face(job, face))
    }

    /// Descent and ascent, in text space units of size 1: the descriptor's, else its `FontBBox`'s
    /// bottom and top, in thousandths; drawing does not read them (9.8.1).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an unknown filter of an object stream, [`ErrorCode::Io`] when the file cannot be read, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] or [`ErrorCode::StaleHandle`] as `Job::spend`.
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

    /// Its dictionary.
    pub(crate) fn given(&self) -> &Object {
        self.given.value()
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

    /// Whether its code `bytes` reads as white space; not where it has no Unicode value, as other
    /// readers may know one (9.10.2).
    ///
    /// # Errors
    ///
    /// As [`Self::texts`], but for [`ErrorCode::Unsupported`] and, outside strict, [`ErrorCode::Malformed`].
    pub(crate) fn is_space(&self, run: &mut Run<'_, '_>, bytes: &[u8]) -> Result<bool, PdfError> {
        let found = if let Some(found) = self.tables.spaces.get() {
            found.clone()
        } else {
            let read = self.texts(run);
            let made = match read {
                Err(error) if error.code() == ErrorCode::Unsupported => None,
                Ok(_) | Err(_) => {
                    run.job
                        .tolerate(read, "9.10.2", "the text of a font's codes cannot be read")?
                }
            };
            let _held: Result<(), Option<Rc<Texts>>> = self.tables.spaces.set(made.clone());
            made
        };
        Ok(found.is_some_and(|texts| texts.text(bytes).chars().all(char::is_whitespace)))
    }

    /// Whether it writes downwards.
    pub(crate) fn is_vertical(&self) -> bool {
        let composite = self.tables.composite.as_ref();
        let cmap = composite.and_then(|found| found.cmap.as_ref());
        cmap.is_some_and(Cmap::is_vertical)
    }

    /// Whether it is a Type 3 font without `Widths` (9.6.4).
    pub(crate) fn is_widthless(&self) -> bool {
        self.tables.widthless
    }

    /// Whether it has a fallback face and none holds the glyph of `code`.
    pub(crate) fn lacks(&self, code: &Code) -> bool {
        let index = usize::try_from(code.selector).unwrap_or(usize::MAX);
        self.tables.face.is_some() && self.tables.glyphs.get(index).copied().flatten().is_none()
    }

    /// Whether it is a standard font not embedded and without `Widths` whose face lacks the glyph
    /// of `code`.
    pub(super) fn lacks_width(&self, code: &Code) -> bool {
        self.tables.stand_in == StandIn::Faced && self.lacks(code)
    }

    /// What the code that starts `bytes` is; `None` when it is cut short.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] when the work runs out, [`ErrorCode::Cancelled`] or [`ErrorCode::StaleHandle`] as `Job::spend`.
    pub(crate) fn next(&self, job: &Job<'_>, bytes: &[u8]) -> Result<Option<Code>, PdfError> {
        if let Some(composite) = self.tables.composite.as_ref() {
            return composite.code(job, bytes);
        }
        Ok(bytes.first().map(|byte| {
            let known = self.tables.advance(*byte);
            let width = self.tables.widths.get(usize::from(*byte)).copied();
            Code {
                advance: width.unwrap_or_default(),
                length: 1,
                measured: known.is_some(),
                origin: [Fixed::default(); 2],
                placed: known.is_some()
                    || (self.tables.procedures.is_none() && !job.objects.strict()),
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
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] under strict for a glyph name not resolved or a broken glyph; [`ErrorCode::LimitExceeded`] under strict for a glyph past this implementation's limits, or when the work runs out; [`ErrorCode::Cancelled`] or [`ErrorCode::StaleHandle`] as `Job::spend`.
    pub(crate) fn outline(
        &self,
        job: &Job<'_>,
        cache: &mut Cache,
        code: &Code,
    ) -> Result<Option<(Rc<Traced>, Matrix)>, PdfError> {
        let held = self.drawing(job, cache, code)?;
        let Some(embedded) = held.as_deref() else {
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
        drawn(job, cache, embedded, chosen)
    }

    /// Whether every reader draws nothing for `code` of a font without procedures: an empty outline
    /// of its program, or a space where none is embedded.
    ///
    /// # Errors
    ///
    /// As [`Self::outline`].
    pub(crate) fn paints_nothing(
        &self,
        job: &Job<'_>,
        cache: &mut Cache,
        code: &Code,
    ) -> Result<bool, PdfError> {
        if !self.is_embedded() {
            return Ok(self.is_blank(code));
        }
        let Some(embedded) = self.program.as_deref() else {
            return Ok(false);
        };
        let Some(chosen) = self.chosen(&embedded.program, code) else {
            return Ok(false);
        };
        let traced = cache.traced(job, embedded, chosen)?;
        Ok(traced.bounds.is_none() && !traced.broken)
    }

    /// Its procedures, as a Type 3 font.
    pub(crate) fn procedures(&self) -> Option<&Procedures> {
        self.tables.procedures.as_ref()
    }

    /// What draws it as a composite font without a program, read once; none without a `ToUnicode`
    /// that can be read.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Io`] when the file cannot be read, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] or [`ErrorCode::StaleHandle`] as `Job::spend`.
    fn proxy(&self, run: &mut Run<'_, '_>) -> Result<Option<Rc<Proxy>>, PdfError> {
        if let Some(found) = self.tables.proxy.get() {
            return Ok(found.clone());
        }
        let job = run.job;
        let read = self.unicode(run).and_then(|found| {
            let Some(unicode) = found else {
                return Ok(None);
            };
            let face = stand_in(job, descendant(job, self.given.value())?.value())?;
            Ok(Some(Rc::new(Proxy { face, unicode })))
        });
        let made = match read {
            // Its text is left out, as without a ToUnicode.
            Err(error) if error.code() == ErrorCode::Unsupported => None,
            Ok(_) | Err(_) => {
                let message = "what stands in for a composite font cannot be read";
                job.tolerate(read, "9.10.3", message)?.flatten()
            }
        };
        if let Some(held) = made.as_ref() {
            job.lend(held, held.unicode.bytes())?;
        }
        let _held: Result<(), Option<Rc<Proxy>>> = self.tables.proxy.set(made.clone());
        Ok(made)
    }

    /// Descent and ascent of a character's box, in text space units of size 1: the descriptor's
    /// unless absent or both 0, else the bottom and top of its `FontBBox`, else of a standard
    /// font's face; a Type 3 font's own through its `FontMatrix` (9.6.4, 9.8.1).
    ///
    /// # Errors
    ///
    /// As [`Font::extent`].
    fn reach(&self, job: &Job<'_>) -> Result<[Fixed; 2], PdfError> {
        let procedures = self.procedures();
        let scaled = |[bottom, top]: [Fixed; 2]| {
            procedures.map_or_else(
                || [bottom, top].map(|value| value.over(THOUSAND).unwrap_or_default()),
                |found| {
                    let none = Fixed::default();
                    let [_, low, _, high] = found.matrix().extent([none, bottom, none, top]);
                    [low, high]
                },
            )
        };
        let given = if procedures.is_some() {
            self.given.value().get(b"FontDescriptor")
        } else {
            self.tables.descriptor.clone()
        };
        if let Some(listed) = given {
            let descriptor = data::resolve(job, &listed)?;
            let number = |key: &[u8]| -> Result<Option<Fixed>, PdfError> {
                let found = data::entry(job, descriptor.value(), key)?;
                Ok(Fixed::from_object(found.value()))
            };
            if let (Some(descent), Some(ascent)) = (number(b"Descent")?, number(b"Ascent")?)
                && (descent, ascent) != (Fixed::default(), Fixed::default())
            {
                return Ok(scaled([descent, ascent]));
            }
            if procedures.is_none()
                && let Some([_, bottom, _, top]) = bounds(job, descriptor.value())?
            {
                return Ok(scaled([bottom, top]));
            }
        }
        let own = procedures.and_then(Procedures::bounds);
        Ok(match (procedures, own.or(self.tables.bbox)) {
            (Some(found), Some(area)) => {
                let [_, bottom, _, top] = found.matrix().extent(area);
                [bottom, top]
            }
            (None, Some([_, bottom, _, top])) => scaled([bottom, top]),
            (_, None) => [Fixed::default(); 2],
        })
    }

    /// Reads what [`Font::extent`] gives.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an unknown filter of an object stream, [`ErrorCode::Io`] when the file cannot be read, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] or [`ErrorCode::StaleHandle`] as `Job::spend`.
    fn read_extent(&self, job: &Job<'_>) -> Result<[Fixed; 2], PdfError> {
        let Some(given) = self.tables.descriptor.as_ref() else {
            let [_, bottom, _, top] = self.tables.bbox.unwrap_or_default();
            return Ok([bottom, top].map(|value| value.over(THOUSAND).unwrap_or_default()));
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

    /// As [`Font::outline`], what stands in for the glyph of the code `bytes` of a composite font
    /// without a program: that of the one character its `ToUnicode` gives, in a fallback face (9.10.3).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Io`] when the file cannot be read, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] or [`ErrorCode::StaleHandle`] as `Job::spend`.
    pub(super) fn substitute(
        &self,
        run: &mut Run<'_, '_>,
        bytes: &[u8],
    ) -> Result<Option<(Rc<Traced>, Matrix)>, PdfError> {
        if self.tables.composite.is_none() || self.program.is_some() {
            return Ok(None);
        }
        let Some(proxy) = self.proxy(run)? else {
            return Ok(None);
        };
        let job = run.job;
        let text = proxy.unicode.text(bytes).unwrap_or_default();
        job.spend(u64::try_from(text.len()).unwrap_or(u64::MAX))?;
        let mut characters = text.chars();
        let (Some(character), None) = (characters.next(), characters.next()) else {
            return Ok(None);
        };
        let Some((held, glyph)) = holder(run, proxy.face, character)? else {
            return Ok(None);
        };
        drawn(job, &mut run.caches.fonts.loaded, &held, glyph)
    }

    /// What characters take of it, read once: its `ToUnicode` `CMap`, its codes' text by its
    /// encoding or program and its extent (9.8, 9.10).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged object or, under strict, a damaged `CMap` or encoding, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Io`] when the file cannot be read, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] or [`ErrorCode::StaleHandle`] as `Job::spend`.
    pub(crate) fn texts(&self, run: &mut Run<'_, '_>) -> Result<Rc<Texts>, PdfError> {
        if let Some(found) = self.tables.texts.get() {
            return Ok(Rc::clone(found));
        }
        let job = run.job;
        let owner = self.given.value();
        let unicode = self.unicode(run)?;
        let names = if self.tables.composite.is_some() {
            Vec::new()
        } else {
            let embedded = self.program.as_deref();
            let own = embedded.filter(|_program| self.tables.embedded);
            named(job, owner, &self.tables, own.map(|found| &found.program))?
        };
        let read = self.reach(job);
        let extent = job
            .tolerate(read, "9.8.1", "a font descriptor is malformed")?
            .unwrap_or_default();
        let made = Rc::new(Texts {
            extent,
            names,
            unicode,
        });
        job.lend(&made, made.bytes())?;
        let _held: Result<(), Rc<Texts>> = self.tables.texts.set(Rc::clone(&made));
        Ok(made)
    }

    /// The clause and message of a glyph it has no outline for.
    pub(super) fn unheld(&self) -> (&'static str, &'static str) {
        if self.tables.composite.is_some() {
            ("9.7.4", "a composite font is not embedded")
        } else if self.tables.stand_in == StandIn::Faced {
            self.unmeasured()
        } else if self.tables.stand_in == StandIn::Symbolic {
            (
                "9.6.5.4",
                "a symbolic font not embedded has a code no bundled face draws",
            )
        } else {
            (
                "9.8",
                "a font not embedded has a glyph no bundled face holds",
            )
        }
    }

    /// Its `ToUnicode`; none where it has none, or one that uses a `CMap` not known (9.10.3).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged object or, under strict, `CMap`, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Io`] when the file cannot be read, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] or [`ErrorCode::StaleHandle`] as `Job::spend`.
    fn unicode(&self, run: &mut Run<'_, '_>) -> Result<Option<Cmap>, PdfError> {
        let listed = data::entry(run.job, self.given.value(), b"ToUnicode")?;
        if matches!(*listed.value(), Object::Stream(..)) {
            Cmap::unicode(run, &listed)
        } else {
            Ok(None)
        }
    }

    /// The clause and message of a code of a simple font whose advance is not known.
    pub(super) fn unmeasured(&self) -> (&'static str, &'static str) {
        self.tables.unmeasured
    }
}

/// What draws a composite font without a program (9.7.4, 9.10.3).
struct Proxy {
    /// The face that stands in for it.
    face: Face,
    /// Its `ToUnicode`.
    unicode: Cmap,
}

/// A simple font not embedded, by how its fallback face stands in.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum StandIn {
    /// A standard font without `Widths`, advancing by its face.
    Faced,
    /// Any other, or a font that is embedded.
    #[default]
    Other,
    /// A symbolic TrueType font, whose codes name no glyph without an encoding.
    Symbolic,
}

/// What a font dictionary gives, held without the program.
#[derive(Default)]
struct Tables {
    /// A standard font's face's `FontBBox`, its extent without a descriptor (9.8.1).
    bbox: Option<[Fixed; 4]>,
    /// Each code of a simple font whose glyph's name marks nothing.
    blanks: Vec<bool>,
    /// The encoding that names a simple font's codes for text where its own has no base: none for
    /// its program's (9.6.5).
    built_in: Option<Base>,
    /// What `Font::coded` found, by character.
    coded: RefCell<BTreeMap<char, Rc<Option<Coded>>>>,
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
    /// The face that stands in for a simple font not embedded; under strict, one whose advances
    /// are known.
    face: Option<Face>,
    /// That program's stream.
    file: Option<ObjectId>,
    /// Each code's glyph, in its program, `face` or the face `lent` gives; none is blank by its name,
    /// or a name that cannot be resolved (9.6.5.4) or no fallback face holds.
    glyphs: Vec<Option<u32>>,
    /// Each code's face, where another than `face` holds its glyph; empty where none does.
    lent: Vec<Option<Face>>,
    /// `Widths` or a standard font's fallback face give its advances.
    measured: bool,
    /// The `BaseFont`, the `CIDFont`'s for Type 0, without its subset tag, of a font with a
    /// program; empty when it is no name: it picks a collection's font.
    named: Vec<u8>,
    /// Its part as a Type 3 font.
    procedures: Option<Procedures>,
    /// What draws it as a composite font without a program, once read; none: nothing does.
    proxy: OnceCell<Option<Rc<Proxy>>>,
    /// Each code's advance up, where a Type 3 font's `FontMatrix` turns it.
    rises: Vec<Fixed>,
    /// As `texts`, once read for [`Font::is_space`]; none: they cannot be.
    spaces: OnceCell<Option<Rc<Texts>>>,
    /// What kind of simple font not embedded it is.
    stand_in: StandIn,
    /// What characters take of it, once read.
    texts: OnceCell<Rc<Texts>>,
    /// The codes whose advance is not known, a bit each.
    unknown: [u64; 4],
    /// The clause and message of a code of a simple font whose advance is not known.
    unmeasured: (&'static str, &'static str),
    /// It is a Type 3 font without `Widths`.
    widthless: bool,
    /// Each code's advance, or that of the glyph that draws it, 0 where none does.
    widths: Vec<Fixed>,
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
                .map_or(0, Cmap::bytes)
                .saturating_add(found.heights.bytes())
                .saturating_add(found.widths.bytes())
                .saturating_add(u64::try_from(map).unwrap_or(u64::MAX))
        });
        let procedures = self.procedures.as_ref().map_or(0, Procedures::bytes);
        let named = u64::try_from(self.named.capacity()).unwrap_or(u64::MAX);
        let lent = self
            .lent
            .capacity()
            .saturating_mul(size_of::<Option<Face>>());
        TABLE_SIZE
            .saturating_add(u64::try_from(lent).unwrap_or(u64::MAX))
            .saturating_add(composite)
            .saturating_add(procedures)
            .saturating_add(named)
            .saturating_add(self.descriptor.as_ref().map_or(0, data::size))
            .saturating_add(self.encoding.as_ref().map_or(0, Encoding::bytes))
    }
}

/// What characters take of a font (9.8, 9.10).
pub(crate) struct Texts {
    /// Descent and ascent of a character's box, in text space units of size 1.
    extent: [Fixed; 2],
    /// A simple font's codes' text by its encoding or program.
    names: Vec<Option<char>>,
    /// `ToUnicode`.
    unicode: Option<Cmap>,
}

impl Texts {
    /// The bytes it holds.
    fn bytes(&self) -> u64 {
        let names = self
            .names
            .capacity()
            .saturating_mul(size_of::<Option<char>>());
        u64::try_from(names)
            .unwrap_or(u64::MAX)
            .saturating_add(self.unicode.as_ref().map_or(0, Cmap::bytes))
    }

    /// Descent and ascent of a character's box, in text space units of size 1 (9.8.1).
    pub(crate) const fn extent(&self) -> [Fixed; 2] {
        self.extent
    }

    /// The text of the code `bytes`: `ToUnicode`'s, else a simple font's by its encoding or
    /// program, else U+FFFD (9.10.2, 9.10.3).
    pub(crate) fn text(&self, bytes: &[u8]) -> String {
        let mapped = self.unicode.as_ref().and_then(|cmap| cmap.text(bytes));
        let named = || {
            let [byte] = *bytes else {
                return None;
            };
            self.names.get(usize::from(byte)).copied().flatten()
        };
        match mapped {
            Some(found) if !found.is_empty() => found,
            Some(_) => String::from(char::REPLACEMENT_CHARACTER),
            None => String::from(named().unwrap_or(char::REPLACEMENT_CHARACTER)),
        }
    }
}

/// An outline, in font units.
#[derive(Default)]
pub(crate) struct Traced {
    /// Left, bottom, right and top of its points.
    bounds: Option<[i32; 4]>,
    /// Its program is damaged, so other readers may draw it otherwise.
    broken: bool,
    /// The points.
    points: Vec<[i32; 2]>,
    /// The segments.
    verbs: Vec<Verb>,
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
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past the work or decoded limit, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] or [`ErrorCode::StaleHandle`] as `Job::spend`.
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

/// The `FontBBox` of `owner`; none where absent or malformed, which drawing does not need, so
/// it is not warned of (9.6.4, 9.8.1).
///
/// # Errors
///
/// [`ErrorCode::Unsupported`] for an unknown filter of an object stream, [`ErrorCode::Io`] when the file cannot be read, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] or [`ErrorCode::StaleHandle`] as `Job::spend`.
pub(super) fn bounds(job: &Job<'_>, owner: &Object) -> Result<Option<[Fixed; 4]>, PdfError> {
    match data::numbers(job, owner, b"FontBBox") {
        Err(error) if error.code() == ErrorCode::Malformed => Ok(None),
        found => found,
    }
}

/// The outline of `glyph` in `embedded` and its map to text space; none marks nothing.
///
/// # Errors
///
/// As `Cache::traced`: [`ErrorCode::Malformed`] under strict, [`ErrorCode::LimitExceeded`], [`ErrorCode::Cancelled`] or [`ErrorCode::StaleHandle`].
fn drawn(
    job: &Job<'_>,
    cache: &mut Cache,
    embedded: &Embedded,
    glyph: u32,
) -> Result<Option<(Rc<Traced>, Matrix)>, PdfError> {
    let traced = cache.traced(job, embedded, glyph)?;
    if traced.bounds.is_none() {
        return Ok(None);
    }
    let matrix = Matrix {
        terms: embedded.program.matrix(glyph).map(Fixed::from_bits),
    };
    Ok(Some((traced, matrix)))
}

/// The program's stream the descriptor of `owner` lists, and whether as Type 1's.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an unknown filter of an object stream, [`ErrorCode::Io`] when the file cannot be read, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] or [`ErrorCode::StaleHandle`] as `Job::spend`.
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

/// Takes the work of looking up the names of 256 codes, at eight bytes scanned a unit.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] when the work runs out, [`ErrorCode::Cancelled`] or [`ErrorCode::StaleHandle`] as `Job::spend`.
pub(super) fn looked_up(job: &Job<'_>) -> Result<(), PdfError> {
    let scanned = u64::try_from(encoding::SCANNED).unwrap_or(u64::MAX);
    job.spend(scanned.saturating_mul(256) >> 3_u32)
}

/// What the font `owner` gives, its program, and whether that can be found again.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged font or, under strict, a deviation, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Io`] when the file cannot be read, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] or [`ErrorCode::StaleHandle`] as `Job::spend`.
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
            let given = data::entry(job, owner, b"Widths");
            tables.widthless = job
                .tolerate(given, "9.6.2.1", MALFORMED)?
                .is_some_and(|found| matches!(*found.value(), Object::Null));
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
        // A simple font's is read again in `simple`; a CIDFont's that cannot be read is none.
        let base = if composed.is_some() {
            data::entry(job, described, b"BaseFont").ok()
        } else {
            Some(data::entry(job, described, b"BaseFont")?)
        };
        let given = base.as_ref().and_then(|entry| data::name(entry.value()));
        tables.named = untagged(given.unwrap_or_default()).to_vec();
        run.caches
            .fonts
            .loaded
            .program(job, stream, &tables.named)?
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

/// A coordinate of an outline.
fn unit(value: i32) -> Fixed {
    Fixed::from_bits(i64::from(value) << 16_u32)
}
