//! Simple fonts: encodings, widths, standard fonts and substitutes (ISO 32000-2:2020, 9.6).

use alloc::rc::Rc;
use core::iter;

use crate::PdfError;
use crate::font_program::encoding::{self, Base};
use crate::font_program::{Program, Table};
use crate::overlay::Object;
use crate::render::data::{self, Resolved};
use crate::render::fixed::Fixed;
use crate::render::interpret::Run;
use crate::render::job::Job;
use crate::render::text::bundled::Face;
use crate::render::text::font::cache::Embedded;
use crate::render::text::font::{StandIn, THOUSAND, Tables, looked_up};
use crate::store::SLOT;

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

/// The most items of `Differences` that mean something: each code once, with a number before it.
const DIFFERENCES: usize = 512;

/// The warning of `Widths` that cannot be used.
const MALFORMED: &str = "a font's Widths are malformed";

/// The longest name a reader takes (Annex C).
const NAME: usize = 127;

/// A simple font's encoding (9.6.5).
pub(in crate::render::text) struct Encoding {
    /// The encoding the differences are from.
    base: Option<Base>,
    /// The differences, by code.
    changed: Vec<Option<Vec<u8>>>,
    /// There is an entry.
    present: bool,
}

impl Encoding {
    /// The bytes it holds.
    pub(super) fn bytes(&self) -> u64 {
        let names = self
            .changed
            .iter()
            .flatten()
            .fold(0_usize, |sum, name| sum.saturating_add(name.capacity()));
        let slots = self.changed.capacity().saturating_mul(SLOT);
        u64::try_from(slots.saturating_add(names)).unwrap_or(u64::MAX)
    }

    /// The name of `code`.
    pub(in crate::render::text) fn name(&self, code: u8) -> Option<&[u8]> {
        let changed = self
            .changed
            .get(usize::from(code))
            .and_then(Option::as_deref);
        changed.or_else(|| self.base?.glyph_name(code))
    }

    /// The encoding of the font `owner`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object or, under strict, an unknown or malformed encoding; [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) under strict past [`DIFFERENCES`] items; [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter of an object stream, [`ErrorCode::Io`](crate::ErrorCode::Io) when the file cannot be read, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as `Job::spend`.
    pub(in crate::render::text) fn read(job: &Job<'_>, owner: &Object) -> Result<Self, PdfError> {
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
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) under strict for malformed `Differences`; [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) when the work runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as `Job::spend`.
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

/// A standard font's built-in encoding and fallback face (9.6.2.2).
struct Standard {
    /// Its built-in encoding.
    built_in: Base,
    /// Its fallback face.
    face: Face,
}

impl Standard {
    /// The standard font `given`, a `BaseFont` without its subset tag, or its alias; none for
    /// another (9.6.2.2).
    fn of(given: &[u8]) -> Option<Self> {
        let name = ALIASES
            .iter()
            .find(|alias| alias.0 == given)
            .map_or(given, |alias| alias.1);
        // Only Symbol's and ZapfDingbats' built-in encodings are not StandardEncoding (9.6.5.2).
        let (face, built_in) = match name {
            b"Courier" => (Face::Fixed, Base::Standard),
            b"Courier-Bold" => (Face::FixedBold, Base::Standard),
            b"Courier-BoldOblique" => (Face::FixedBoldItalic, Base::Standard),
            b"Courier-Oblique" => (Face::FixedItalic, Base::Standard),
            b"Helvetica" => (Face::Sans, Base::Standard),
            b"Helvetica-Bold" => (Face::SansBold, Base::Standard),
            b"Helvetica-BoldOblique" => (Face::SansBoldItalic, Base::Standard),
            b"Helvetica-Oblique" => (Face::SansItalic, Base::Standard),
            b"Symbol" => (Face::Symbol, Base::Symbol),
            b"Times-Bold" => (Face::SerifBold, Base::Standard),
            b"Times-BoldItalic" => (Face::SerifBoldItalic, Base::Standard),
            b"Times-Italic" => (Face::SerifItalic, Base::Standard),
            b"Times-Roman" => (Face::Serif, Base::Standard),
            b"ZapfDingbats" => (Face::Dingbats, Base::ZapfDingbats),
            _ => return None,
        };
        Some(Self { built_in, face })
    }
}

/// The advance of `glyph` in `face`, in its units, its steps taken from the work; none where it
/// gives none.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) when the work runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as `Job::spend`.
fn advance(job: &Job<'_>, face: &Program, glyph: u32) -> Result<Option<Fixed>, PdfError> {
    let (width, steps) = match face.advance(glyph) {
        Ok((width, steps)) => (Some(width), steps),
        Err((_fault, steps)) => (None, steps),
    };
    job.spend(steps)?;
    // From 16 fraction bits to 32.
    Ok(width.map(|units| Fixed::from_bits(units.saturating_mul(0x1_0000))))
}

/// What `read` took of the descriptor of a font with neither `Widths` nor a usable program; none,
/// with a warning, where it cannot be read: the font still loads, as redaction fails on its text.
///
/// # Errors
///
/// `read`'s but [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) and, outside strict, [`ErrorCode::Malformed`](crate::ErrorCode::Malformed); as `Job::warn`.
fn excused<T>(job: &Job<'_>, read: Result<T, PdfError>) -> Result<Option<T>, PdfError> {
    let (clause, message) = ("9.8.1", "a font descriptor is malformed");
    match read {
        Err(error) if error.code() == crate::ErrorCode::Unsupported => {
            job.warn(clause, message)?;
            Ok(None)
        }
        Ok(_) | Err(_) => job.tolerate(read, clause, message),
    }
}

/// Each code's advance: that of the glyph of `face` that `glyphs` gives it, but for `.notdef`.
///
/// # Errors
///
/// As [`advance`].
fn faced(
    job: &Job<'_>,
    face: &Program,
    glyphs: &[Option<u32>],
) -> Result<Vec<Option<Fixed>>, PdfError> {
    glyphs
        .iter()
        .map(|glyph| match *glyph {
            Some(found) if found != 0 => advance(job, face, found),
            Some(_) | None => Ok(None),
        })
        .collect()
}

/// The `Flags` of `descriptor`, 0 where absent (9.8.2).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object or, under strict, `Flags` that are no integer, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter of an object stream, [`ErrorCode::Io`](crate::ErrorCode::Io) when the file cannot be read, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as `Job::spend`.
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

/// The program and glyph that draw `character` in a font whose fallback face is `face`: that face's
/// or, where it lacks the glyph, another's; none where no face holds it (9.8).
///
/// # Errors
///
/// As `Cache::face`: [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded), [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) under strict, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
pub(super) fn holder(
    run: &mut Run<'_, '_>,
    face: Face,
    character: char,
) -> Result<Option<(Rc<Embedded>, u32)>, PdfError> {
    let job = run.job;
    job.spend(u64::try_from(encoding::SCANNED >> 3_u32).unwrap_or(u64::MAX))?;
    for name in encoding::names(character) {
        for other in iter::once(face).chain(others(face)) {
            if let Some(held) = run.caches.fonts.loaded.face(job, other)?
                && let Some(glyph) = held.program.named(name.as_bytes())
            {
                return Ok(Some((held, glyph)));
            }
        }
    }
    Ok(None)
}

/// Whether `Flags` of `descriptor` make a font symbolic, and not nonsymbolic as well (9.8.2).
///
/// # Errors
///
/// As [`flags`], for a font without a `usable` program as [`excused`].
fn is_symbolic(job: &Job<'_>, descriptor: &Object, usable: bool) -> Result<bool, PdfError> {
    let read = flags(job, descriptor);
    let set = if usable {
        read?
    } else {
        excused(job, read)?.unwrap_or_default()
    };
    Ok(set & 0x24 == 4)
}

/// The bundled face, as CFF, of `name`, one of the twelve standard Latin fonts and no alias
/// (9.6.2.2).
pub(crate) fn latin(name: &[u8]) -> Option<&'static [u8]> {
    let found = Standard::of(name)?;
    let own = ALIASES.iter().all(|alias| alias.0 != name);
    (own && matches!(found.built_in, Base::Standard)).then(|| found.face.bytes())
}

/// The fallback face of the font `name` of `descriptor` with `flags`, not a standard one, by what
/// these say of its style (9.8).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object or, under strict, a deviation, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter of an object stream, [`ErrorCode::Io`](crate::ErrorCode::Io) when the file cannot be read, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as `Job::spend`.
fn likened(
    job: &Job<'_>,
    (name, descriptor): (&[u8], &Object),
    flags: i64,
) -> Result<Face, PdfError> {
    let set = |bit: i64| flags & bit != 0;
    let number = |key: &[u8]| -> Result<Fixed, PdfError> {
        let found = data::entry(job, descriptor, key)?;
        Ok(Fixed::from_object(found.value()).unwrap_or_default())
    };
    let says = |word: &[u8]| name.windows(word.len()).any(|part| part == word);
    // FixedPitch, Serif, Italic and ForceBold, or what the name and descriptor say.
    Ok(picked([
        set(1),
        set(2),
        set(0x40)
            || number(b"ItalicAngle")? != Fixed::default()
            || says(b"Italic")
            || says(b"Oblique"),
        set(0x4_0000) || number(b"FontWeight")? >= Fixed::from_i64(600) || says(b"Bold"),
    ]))
}

/// Each code's advance: the width `program` gives the glyph `glyphs` gives it (9.6.2.2).
///
/// Else that in the standard font's `face` of the names `program` gives the glyph; none where they
/// have no width, or more than one, and for `.notdef`, which stands for no character.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) when the work runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as `Job::spend`.
fn metered(
    job: &Job<'_>,
    program: &Program,
    face: &Program,
    glyphs: &[Option<u32>],
) -> Result<Vec<Option<Fixed>>, PdfError> {
    // About as many look-ups as names.
    looked_up(job)?;
    looked_up(job)?;
    let mut named: Vec<(u32, Fixed)> = Vec::new();
    for (name, own) in face.names() {
        if own != 0
            && let Some(glyph) = program.named(name)
            && let Some(width) = advance(job, face, own)?
        {
            named.push((glyph, width));
        }
    }
    named.sort_unstable();
    named.dedup();
    let mut made: Vec<Option<Fixed>> = glyphs
        .iter()
        .map(|glyph| {
            let wanted = (*glyph)?;
            let at = named.partition_point(|entry| entry.0 < wanted);
            match *named.get(at..)? {
                [(found, width), ref rest @ ..]
                    if found == wanted && rest.first().is_none_or(|next| next.0 != wanted) =>
                {
                    Some(width)
                }
                _ => None,
            }
        })
        .collect();
    for (slot, glyph) in made.iter_mut().zip(glyphs) {
        if let Some(found) = glyph.filter(|given| *given != 0)
            && let Some(width) = scaled(job, program, found)?
        {
            *slot = Some(width);
        }
    }
    Ok(made)
}

/// The `MissingWidth` of the descriptor of `owner`, 0 without one (9.8.1).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter of an object stream, [`ErrorCode::Io`](crate::ErrorCode::Io) when the file cannot be read, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as `Job::spend`.
pub(super) fn missing(job: &Job<'_>, owner: &Object) -> Result<Fixed, PdfError> {
    let descriptor = data::entry(job, owner, b"FontDescriptor")?;
    let found = data::entry(job, descriptor.value(), b"MissingWidth")?;
    Ok(Fixed::from_object(found.value()).unwrap_or_default())
}

/// Each code's text by the name the encoding of the simple font `owner` gives it; where that has
/// no base, else by the built-in one of `tables`, else by `program`, its embedded one (9.10.2).
///
/// # Errors
///
/// As [`Encoding::read`].
pub(super) fn named(
    job: &Job<'_>,
    owner: &Object,
    tables: &Tables,
    program: Option<&Program>,
) -> Result<Vec<Option<char>>, PdfError> {
    let encoding = Encoding::read(job, owner)?;
    looked_up(job)?;
    let base = encoding.base.or(tables.built_in);
    let mut texts = Vec::new();
    if let Some(own) = program.filter(|_own| base.is_none()) {
        looked_up(job)?;
        let mut spent = 0;
        texts = own.texts(&tables.glyphs, &mut spent);
        job.spend(spent)?;
    }
    Ok((0..=u8::MAX)
        .map(|code| {
            let name = encoding.name(code).or_else(|| base?.glyph_name(code));
            name.map_or_else(
                || texts.get(usize::from(code)).copied().flatten(),
                encoding::text,
            )
        })
        .collect())
}

/// The faces searched for a glyph `face` lacks: the families in its style, then Symbol and Dingbats.
fn others(face: Face) -> impl Iterator<Item = Face> {
    let family = match face {
        Face::Dingbats | Face::Fixed | Face::Sans | Face::Serif | Face::Symbol => {
            [Face::Sans, Face::Serif, Face::Fixed]
        }
        Face::FixedBold | Face::SansBold | Face::SerifBold => {
            [Face::SansBold, Face::SerifBold, Face::FixedBold]
        }
        Face::FixedBoldItalic | Face::SansBoldItalic | Face::SerifBoldItalic => [
            Face::SansBoldItalic,
            Face::SerifBoldItalic,
            Face::FixedBoldItalic,
        ],
        Face::FixedItalic | Face::SansItalic | Face::SerifItalic => {
            [Face::SansItalic, Face::SerifItalic, Face::FixedItalic]
        }
    };
    family.into_iter().chain([Face::Symbol, Face::Dingbats])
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

/// The advance of `glyph` in `program`, from glyph space to thousandths of text space.
///
/// # Errors
///
/// As [`advance`].
fn scaled(job: &Job<'_>, program: &Program, glyph: u32) -> Result<Option<Fixed>, PdfError> {
    let scale = Fixed::from_bits(program.matrix(glyph)[0]).times(THOUSAND);
    Ok(advance(job, program, glyph)?.map(|width| width.times(scale)))
}

/// Takes a simple font's widths and glyphs from `embedded`, its program; gives the program
/// its glyphs are drawn from, which for one not embedded is a fallback face.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object or, under strict, a deviation in the font, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter of an object stream, [`ErrorCode::Io`](crate::ErrorCode::Io) when the file cannot be read, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as `Job::spend`.
pub(super) fn simple(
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
    // A program that cannot be used draws as none embedded, at `Widths` (9.8.2).
    tables.embedded &= embedded.is_some() || given.is_none();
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
    let standard = Standard::of(name);
    let metrics = standard.as_ref().filter(|_found| !tables.measured);
    let absent = metrics.is_none() && !tables.measured;
    tables.unmeasured = if metrics.is_some() {
        (
            "9.6.2.2",
            "a standard font without Widths has no width for a code",
        )
    } else if absent {
        ("9.6.2.1", "a font has no Widths")
    } else {
        ("9.6.2.1", MALFORMED)
    };
    if absent && tables.embedded {
        let (clause, message) = tables.unmeasured;
        job.warn(clause, message)?;
    }
    tables.measured |= standard.is_some();
    if !tables.embedded {
        if metrics.is_some() {
            tables.stand_in = StandIn::Faced;
        }
        let stand_in = substituted(
            run,
            (name, descriptor.value(), truetype),
            tables,
            &encoding,
            standard.as_ref(),
        );
        let program = if absent {
            excused(job, stand_in)?.flatten()
        } else {
            stand_in?
        };
        if let Some(held) = program.as_ref().filter(|_held| metrics.is_some()) {
            let made = faced(job, &held.program, &tables.glyphs)?;
            tables.advances(&made);
        }
        if let Some(held) = program.as_ref() {
            stood(run, tables, held)?;
        }
        return Ok(program);
    }
    let symbolic = if truetype {
        Some(is_symbolic(job, descriptor.value(), embedded.is_some())?)
    } else {
        None
    };
    if symbolic == Some(false) {
        tables.built_in = Some(Base::Standard);
    }
    let Some(held) = embedded else {
        return Ok(None);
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
    if let Some(found) = metrics
        && let Some(face) = run.caches.fonts.loaded.face(job, found.face)?
    {
        let made = metered(job, &held.program, &face.program, &tables.glyphs)?;
        tables.advances(&made);
    }
    stood(run, tables, &held)?;
    Ok(Some(held))
}

/// The fallback face of the `CIDFont` `owner`, that of a simple font of its name and descriptor.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object or, under strict, a deviation, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter of an object stream, [`ErrorCode::Io`](crate::ErrorCode::Io) when the file cannot be read, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as `Job::spend`.
pub(super) fn stand_in(job: &Job<'_>, owner: &Object) -> Result<Face, PdfError> {
    let listed = data::entry(job, owner, b"BaseFont")?;
    let name = untagged(data::name(listed.value()).unwrap_or_default());
    if let Some(found) = Standard::of(name) {
        return Ok(found.face);
    }
    let descriptor = data::entry(job, owner, b"FontDescriptor")?;
    let flags = flags(job, descriptor.value())?;
    likened(job, (name, descriptor.value()), flags)
}

/// Gives each code of `tables` without a known advance that of the glyph that draws it, `program`'s
/// or a lent one.
///
/// # Errors
///
/// As [`advance`].
fn stood(
    run: &mut Run<'_, '_>,
    tables: &mut Tables,
    program: &Rc<Embedded>,
) -> Result<(), PdfError> {
    for code in 0..=u8::MAX {
        let at = usize::from(code);
        let glyph = tables.glyphs.get(at).copied().flatten();
        let Some(found) = glyph.filter(|_given| tables.advance(code).is_none()) else {
            continue;
        };
        let held = match tables.lent.get(at).copied().flatten() {
            Some(lender) => run.caches.fonts.loaded.face(run.job, lender)?,
            None => Some(Rc::clone(program)),
        };
        if let Some(drawn) = held
            && let Some(width) = scaled(run.job, &drawn.program, found)?
            && let Some(slot) = tables.widths.get_mut(at)
        {
            *slot = width;
        }
    }
    Ok(())
}

/// Takes the glyphs of a simple font not embedded, `name` of `descriptor`, TrueType or not, or the
/// standard font `standard`, from a fallback face; under strict, where its advances are known.
///
/// Its codes are named by its encoding, else the built-in one (9.6.5.2, 9.8.2); a glyph the face
/// lacks comes from another (9.8), but for a standard font without `Widths`. Gives the face; a
/// standard font takes its `FontBBox` too.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object or, under strict, a deviation, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter of an object stream, [`ErrorCode::Io`](crate::ErrorCode::Io) when the file cannot be read, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as `Job::spend`.
fn substituted(
    run: &mut Run<'_, '_>,
    (name, descriptor, truetype): (&[u8], &Object, bool),
    tables: &mut Tables,
    encoding: &Encoding,
    standard: Option<&Standard>,
) -> Result<Option<Rc<Embedded>>, PdfError> {
    let job = run.job;
    if !tables.measured && job.objects.strict() {
        return Ok(None);
    }
    let flags = if standard.is_some() {
        0
    } else {
        flags(job, descriptor)?
    };
    // Symbolic, and not Nonsymbolic as well: no built-in encoding is known.
    let symbolic = flags & 0x24 == 4;
    if symbolic && truetype {
        tables.stand_in = StandIn::Symbolic;
    }
    tables.built_in = match standard {
        Some(found) => Some(found.built_in),
        None if symbolic => None,
        None => Some(Base::Standard),
    };
    let built_in = |code: u8| tables.built_in?.glyph_name(code);
    let named = |code: u8| {
        let own = encoding.base.is_none().then(|| built_in(code));
        encoding.name(code).or_else(|| own.flatten())
    };
    let face = if let Some(found) = standard {
        found.face
    } else {
        likened(job, (name, descriptor), flags)?
    };
    tables.face = Some(face);
    let program = run.caches.fonts.loaded.face(job, face)?;
    tables.bbox = standard
        .and(program.as_ref())
        .and_then(|held| held.program.bbox())
        .map(|bbox| bbox.map(Fixed::from_bits));
    if let Some(held) = program.as_ref() {
        looked_up(job)?;
        tables.glyphs = (0..=u8::MAX)
            .map(|code| held.program.named(named(code)?))
            .collect();
    }
    if tables.stand_in == StandIn::Faced {
        return Ok(program);
    }
    // A glyph the face lacks comes from the first other that holds it.
    let mut wanted: Vec<u8> = (0..=u8::MAX)
        .filter(|code| {
            let slot = tables.glyphs.get(usize::from(*code));
            slot.is_some_and(Option::is_none) && named(*code).is_some()
        })
        .collect();
    for other in others(face) {
        if wanted.is_empty() {
            break;
        }
        let Some(lender) = run.caches.fonts.loaded.face(job, other)? else {
            continue;
        };
        looked_up(job)?;
        wanted.retain(|code| {
            let at = usize::from(*code);
            let found = named(*code).and_then(|given| lender.program.named(given));
            if let (Some(glyph), Some(slot)) = (found, tables.glyphs.get_mut(at)) {
                tables.lent.resize(256, None);
                if let Some(lent) = tables.lent.get_mut(at) {
                    *lent = Some(other);
                }
                *slot = Some(glyph);
                return false;
            }
            true
        });
    }
    Ok(program)
}

/// `name` without a subset tag (9.9.2).
pub(super) fn untagged(name: &[u8]) -> &[u8] {
    let tagged = name
        .get(..7)
        .is_some_and(|tag| tag.iter().take(6).all(u8::is_ascii_uppercase) && tag.ends_with(b"+"));
    if tagged {
        name.get(7..).unwrap_or_default()
    } else {
        name
    }
}

/// Each code's width from `Widths` and `FirstChar`, `fallback` outside them, none where an entry
/// is no number; none without `Widths` or an integral `FirstChar`, or where `Widths` is malformed
/// (9.6.2.1).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object or, under strict, malformed `Widths` or `FirstChar`, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter of an object stream, [`ErrorCode::Io`](crate::ErrorCode::Io) when the file cannot be read, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as `Job::spend`.
pub(super) fn widths(
    job: &Job<'_>,
    owner: &Object,
    fallback: Fixed,
) -> Result<Option<Vec<Option<Fixed>>>, PdfError> {
    let read = data::array(job, owner, b"Widths", usize::MAX);
    let Some(items) = job
        .tolerate(read, "9.6.2.1", MALFORMED)?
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
        job.warn("9.6.2.1", MALFORMED)?;
    }
    Ok(Some(found))
}
