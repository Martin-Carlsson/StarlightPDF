//! Shaping text by a font's `GSUB`, `GPOS`, `GDEF` and `kern` tables (OpenType 1.9.1).

mod kerning;
mod position;
mod sequence;
mod substitute;
mod tables;

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::rc::Rc;
use core::ops::Range;

use crate::PdfError;
use crate::embedding::spend;
use crate::font_program::joining::Form;
use crate::font_program::shape::tables::{Classes, MARK, below, covered, entry, holds, offset};
use crate::font_program::truetype::Layout;
use crate::font_program::{Kind, Program, field, script, short, size};
use crate::store::Objects;

/// The script whose letters take forms.
const ARABIC: [u8; 4] = *b"arab";

/// The script of characters that are of none, and the tag of the features for scripts a font lacks.
const DEFAULT: [u8; 4] = *b"DFLT";

/// The lookup type of an extension, in GSUB and in GPOS.
const EXTENSIONS: [u16; 2] = [7, 9];

/// The features that apply to any text, beside a language system's required one.
const FEATURES: [&[u8]; 9] = [
    b"ccmp", b"locl", b"rlig", b"liga", b"clig", b"calt", b"kern", b"mark", b"mkmk",
];

/// The work of each character of a run.
const LETTER_WORK: u64 = 8;

/// The most UTF-16 units of a glyph's text, as a `ToUnicode` `CMap` read back takes no more.
const LONGEST: usize = 256;

/// The work of finding a lookup.
const LOOKUP_WORK: u64 = 8;

/// The work of a run beside that of its characters.
const RUN_WORK: u64 = 16;

/// The work of looking a glyph up in a table.
const SEARCH_WORK: u64 = 2;

/// The features of GSUB that apply to Arabic text, in stages, and the form of the glyphs that each is for, none
/// where for all.
const STAGES: [(Option<Form>, &[&[u8]]); 8] = [
    (None, &[b"ccmp", b"locl"]),
    (Some(Form::Isolated), &[b"isol"]),
    (Some(Form::Final), &[b"fina"]),
    (Some(Form::Medial), &[b"medi"]),
    (Some(Form::Initial), &[b"init"]),
    (None, &[b"rlig"]),
    (None, &[b"calt"]),
    (None, &[b"liga", b"clig"]),
];

/// Why a table or lookup is not used.
enum Flaw {
    /// It is damaged.
    Damaged,
    /// The operation fails.
    Failed(PdfError),
}

impl Flaw {
    /// What `read` gives, none where that is damaged.
    ///
    /// # Errors
    ///
    /// That of [`Flaw::Failed`].
    fn sound<T>(read: Result<T, Self>) -> Result<Option<T>, PdfError> {
        match read {
            Ok(found) => Ok(Some(found)),
            Err(Self::Damaged) => Ok(None),
            Err(Self::Failed(error)) => Err(error),
        }
    }
}

impl From<PdfError> for Flaw {
    fn from(error: PdfError) -> Self {
        Self::Failed(error)
    }
}

/// What a glyph is placed by.
#[derive(Clone, Copy)]
enum Link {
    /// The height of the glyph at a place.
    Cursive(usize),
    /// The origin of the glyph at a place, which it marks.
    Mark(usize),
}

impl Link {
    /// The place of that glyph.
    const fn place(self) -> usize {
        match self {
            Self::Cursive(at) | Self::Mark(at) => at,
        }
    }
}

/// A lookup, checked whole.
#[derive(Clone, Copy)]
struct Lookup<'font> {
    /// Its table.
    data: &'font [u8],
    /// Whether its subtables are extensions.
    extends: bool,
    /// Its flags.
    flags: u16,
    /// Its type, of an extension that of what it extends to.
    kind: u16,
    /// The Coverage table of the marks it does not ignore, where it filters them by a set.
    marks: Option<&'font [u8]>,
}

impl<'font> Lookup<'font> {
    /// Whether it ignores `slot`.
    fn ignores(&self, slot: &Slot) -> bool {
        // IGNORE_BASE_GLYPHS, IGNORE_LIGATURES and IGNORE_MARKS.
        let ignored = matches!(slot.class, 1..=3) && (self.flags >> slot.class) & 1 != 0;
        let kept = self.flags >> 8_u32;
        ignored
            || slot.class == MARK
                && self.marks.map_or(kept != 0 && slot.marks != kept, |set| {
                    covered(set, slot.glyph).is_none()
                })
    }

    /// The lookup at `index` of the layout table `data`, GPOS where it `places`.
    ///
    /// # Errors
    ///
    /// [`Flaw::Damaged`] for one missing or damaged anywhere, [`Flaw::Failed`] out of work.
    fn read(
        objects: Objects<'_>,
        (data, places): (&'font [u8], bool),
        classes: Option<Classes<'font>>,
        index: u16,
    ) -> Result<Self, Flaw> {
        let lookups = below(data, 8).ok_or(Flaw::Damaged)?;
        let listed = short(lookups, 0).is_some_and(|count| index < count);
        let own = below(lookups, entry(2, index, 2)).filter(|_own| listed);
        let table = own.ok_or(Flaw::Damaged)?;
        holds(table, 4, 2)?;
        let word = |at| short(table, at).ok_or(Flaw::Damaged);
        let (given, flags, count) = (word(0)?, word(2)?, word(4)?);
        let marks = match classes {
            // USE_MARK_FILTERING_SET.
            Some(found) if flags & 0x10 != 0 => {
                let set = word(entry(6, count, 2))?;
                Some(found.set(set).ok_or(Flaw::Damaged)?)
            }
            Some(_) | None => None,
        };
        let [substituting, placing] = EXTENSIONS;
        let extension = if places { placing } else { substituting };
        let mut found = Self {
            data: table,
            extends: given == extension,
            flags,
            kind: given,
            marks,
        };
        for at in 0..count {
            spend(objects, 1)?;
            if found.extends {
                let outer = below(table, entry(6, at, 2)).ok_or(Flaw::Damaged)?;
                let kind = short(outer, 2).filter(|_kind| short(outer, 0) == Some(1));
                let inner = kind
                    .filter(|own_kind| *own_kind != extension)
                    .ok_or(Flaw::Damaged)?;
                // All extend to one type.
                if at > 0 && inner != found.kind {
                    return Err(Flaw::Damaged);
                }
                found.kind = inner;
            }
            let subtable = found.subtable(at).ok_or(Flaw::Damaged)?;
            if places {
                position::check(objects, subtable, found.kind)?;
            } else {
                substitute::check(objects, subtable, found.kind)?;
            }
        }
        Ok(found)
    }

    /// Its subtable at `index`.
    fn subtable(&self, index: u16) -> Option<&'font [u8]> {
        let own = below(self.data, entry(6, index, 2))?;
        if self.extends {
            own.get(size(field(own, 4, 4)?)..)
        } else {
            Some(own)
        }
    }
}

/// The lookups that apply, in order, those that give a form with it.
type Plan = Vec<(Option<Form>, u16)>;

/// Tells whether a glyph can be drawn, its outline sound.
type Selects<'font> = dyn Fn(Objects<'_>, u16) -> Result<bool, PdfError> + 'font;

/// A glyph of shaped text.
#[derive(Clone, Copy)]
pub(crate) struct Shaped {
    /// How many glyphs after the one it marks it is, 0 where it marks none.
    pub behind: usize,
    /// How many characters it shows, those after the glyph before it.
    pub characters: usize,
    /// Its number.
    pub glyph: u16,
    /// How much more than its own advance it moves on, in font units.
    pub moved: i32,
    /// How far right and up it is drawn, in font units, where the glyphs of a run read from the right are
    /// drawn from its last to its first.
    pub shift: [i32; 2],
}

/// What shapes text in a font.
pub(crate) struct Shaper<'font> {
    /// GDEF.
    classes: Option<Classes<'font>>,
    /// What `kern` gives, where the font has no GPOS.
    kerning: Vec<(&'font [u8], bool)>,
    /// The lookups of GSUB and of GPOS that apply, by script.
    plans: BTreeMap<[u8; 4], Rc<[Plan; 2]>>,
    /// The font.
    program: &'font Program,
    /// What tells `sound`.
    selects: Box<Selects<'font>>,
    /// Whether each glyph a substitution gave can be drawn.
    sound: BTreeMap<u16, bool>,
    /// GSUB and GPOS.
    tables: [Table<'font>; 2],
}

impl<'font> Shaper<'font> {
    /// That of `program`, whose glyphs that can be drawn `selects` tells.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) out of work.
    pub(crate) fn new(
        objects: Objects<'_>,
        program: &'font Program,
        selects: Box<Selects<'font>>,
    ) -> Result<Self, PdfError> {
        let layout = match program.kind {
            Kind::Sfnt(ref font, _) => font.layout(),
            Kind::Cff(_) | Kind::Type1(_) => Layout::default(),
        };
        let [defined, kerned, placed, substituted] = [
            layout.classes,
            layout.kerning,
            layout.positions,
            layout.substitutions,
        ]
        .map(|span| span?.of(&program.bytes));
        let classes = match defined {
            Some(data) => Flaw::sound(Classes::read(objects, data))?,
            None => None,
        };
        let kerning = match kerned {
            Some(data) if placed.is_none() => Flaw::sound(kerning::read(objects, data))?,
            Some(_) | None => None,
        };
        Ok(Self {
            classes,
            kerning: kerning.unwrap_or_default(),
            plans: BTreeMap::new(),
            program,
            selects,
            sound: BTreeMap::new(),
            tables: [(substituted, false), (placed, true)].map(|(data, places)| Table {
                data: data.unwrap_or_default(),
                known: BTreeMap::new(),
                places,
            }),
        })
    }

    /// The lookups that apply to text of `script`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) out of work.
    fn plan(&mut self, objects: Objects<'_>, script: [u8; 4]) -> Result<Rc<[Plan; 2]>, PdfError> {
        if let Some(plan) = self.plans.get(&script) {
            return Ok(Rc::clone(plan));
        }
        let mut found = [Vec::new(), Vec::new()];
        for (own, table) in found.iter_mut().zip(&self.tables) {
            if let Some(lookups) =
                Flaw::sound(applied(objects, (table.data, table.places), script))?
            {
                let form = |stage: usize| STAGES.get(stage)?.0;
                own.extend(
                    lookups
                        .into_iter()
                        .map(|(stage, index)| (form(stage), index)),
                );
            }
        }
        let plan = Rc::new(found);
        let _none = self.plans.insert(script, Rc::clone(&plan));
        Ok(plan)
    }

    /// Appends to `out` the run `letters`, characters of `script`, read from the right where `leftward`, shaped.
    ///
    /// # Errors
    ///
    /// As [`Self::shape`].
    fn run(
        &mut self,
        objects: Objects<'_>,
        (script, leftward): ([u8; 4], bool),
        letters: &[Typed],
        out: &mut Vec<Shaped>,
    ) -> Result<(), PdfError> {
        let plan = self.plan(objects, script)?;
        let [ref substitutions, ref positions] = *plan;
        let kerned = !self.kerning.is_empty();
        if substitutions.is_empty() && positions.is_empty() && !kerned {
            out.extend(letters.iter().map(|letter| Shaped {
                behind: 0,
                characters: 1,
                glyph: letter.glyph,
                moved: 0,
                shift: [0_i32; 2],
            }));
            return Ok(());
        }
        begin(objects, letters)?;
        let classes = self.classes;
        let [ref mut substituting, ref mut placing] = self.tables;
        let mut walk = Walk {
            bases: Vec::new(),
            classes,
            form: None,
            frames: Vec::new(),
            leftward,
            letters,
            objects,
            program: self.program,
            selects: &*self.selects,
            slots: letters
                .iter()
                .map(|letter| Slot::new(letter.glyph, 1, classes))
                .collect(),
            sound: &mut self.sound,
            table: substituting,
        };
        for &(form, index) in substitutions {
            walk.form = form;
            walk.each(index)?;
        }
        walk.form = None;
        if kerned {
            kerning::apply(&mut walk, &self.kerning)?;
        }
        walk.table = placing;
        walk.based();
        for &(_, index) in positions {
            walk.each(index)?;
        }
        walk.settle(out);
        Ok(())
    }

    /// The glyphs of the characters `letters`, one after another as read, each with its level in `levels`
    /// (UAX #9), odd where read from the right.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) out of work, for an outline past a limit or past the most lookups inside each other.
    pub(crate) fn shape(
        &mut self,
        objects: Objects<'_>,
        letters: &[Typed],
        levels: &[Option<u8>],
    ) -> Result<Vec<Shaped>, PdfError> {
        begin(objects, letters)?;
        let of = |letter: &Typed| script::tag(letter.character);
        // A character of no script of its own takes that before it, else that after.
        let mut last = letters.iter().find_map(of).unwrap_or(DEFAULT);
        let runs: Vec<([u8; 4], u8)> = letters
            .iter()
            .zip(levels)
            .map(|(letter, level)| {
                last = of(letter).unwrap_or(last);
                (last, level.unwrap_or_default())
            })
            .collect();
        let mut out = Vec::with_capacity(letters.len());
        let mut start = 0_usize;
        for run in runs.chunk_by(|before, after| before == after) {
            let end = start.saturating_add(run.len());
            if let (Some(own), Some(&(script, level))) = (letters.get(start..end), run.first()) {
                self.run(objects, (script, level & 1 != 0), own, &mut out)?;
            }
            start = end;
        }
        Ok(out)
    }
}

/// A character's place in a run: the glyph whose text starts with it, if one does.
#[derive(Clone, Copy, Default)]
struct Slot {
    /// As [`Shaped::behind`].
    behind: usize,
    /// How many characters the glyph shows, 0 where none starts here.
    characters: usize,
    /// Its class in GDEF.
    class: u16,
    /// It.
    glyph: u16,
    /// What it is placed by.
    link: Option<Link>,
    /// Its mark attachment class in GDEF.
    marks: u16,
    /// As [`Shaped::moved`].
    moved: i32,
    /// As [`Shaped::shift`], from the origin `link` gives.
    shift: [i32; 2],
}

impl Slot {
    /// That of `glyph`, which shows so many `characters`.
    fn new(glyph: u16, characters: usize, classes: Option<Classes<'_>>) -> Self {
        let [class, marks] = classes.map_or([0; 2], |found| found.of(glyph));
        Self {
            characters,
            class,
            glyph,
            marks,
            ..Self::default()
        }
    }
}

/// GSUB or GPOS.
struct Table<'font> {
    /// Its bytes, none where the font lacks it.
    data: &'font [u8],
    /// Its lookups read, none for a damaged one.
    known: BTreeMap<u16, Option<Lookup<'font>>>,
    /// Whether it is GPOS.
    places: bool,
}

/// A character to shape.
pub(crate) struct Typed {
    /// It.
    pub character: char,
    /// The form it takes.
    pub form: Option<Form>,
    /// The glyph the font maps it to.
    pub glyph: u16,
}

/// A run being shaped.
struct Walk<'walk, 'font> {
    /// The glyph before each that is no mark, once GPOS applies.
    bases: Vec<Option<usize>>,
    /// GDEF.
    classes: Option<Classes<'font>>,
    /// The form that the glyphs take that the lookup being applied is for, none where it is for all.
    form: Option<Form>,
    /// The places of the glyphs of each context whose lookups are being applied, the innermost last.
    frames: Vec<Vec<usize>>,
    /// Whether the glyphs are drawn from the last to the first.
    leftward: bool,
    /// The characters.
    letters: &'walk [Typed],
    /// What work is taken from.
    objects: Objects<'walk>,
    /// The font.
    program: &'walk Program,
    /// As [`Shaper::selects`].
    selects: &'walk Selects<'font>,
    /// The glyphs, one slot a character.
    slots: Vec<Slot>,
    /// As [`Shaper::sound`].
    sound: &'walk mut BTreeMap<u16, bool>,
    /// The table that applies.
    table: &'walk mut Table<'font>,
}

impl<'font> Walk<'_, 'font> {
    /// Adds to how far the glyph at `at` is drawn right and up and how far it moves on.
    fn adjust(&mut self, at: usize, [right, up, on]: [i16; 3]) {
        if let Some(slot) = self.slots.get_mut(at) {
            let [across, rise] = slot.shift;
            slot.shift = [
                across.saturating_add(right.into()),
                rise.saturating_add(up.into()),
            ];
            slot.moved = slot.moved.saturating_add(on.into());
        }
    }

    /// Applies `lookup` to the glyph at `at`: where the next glyph to look at lies, none where it
    /// does not apply.
    ///
    /// # Errors
    ///
    /// As [`Shaper::shape`].
    fn apply(&mut self, lookup: &Lookup<'font>, at: usize) -> Result<Option<usize>, PdfError> {
        spend(self.objects, 1)?;
        if !self.shows(lookup, at) || !self.takes(at) {
            return Ok(None);
        }
        for index in 0..short(lookup.data, 4).unwrap_or(0) {
            spend(self.objects, SEARCH_WORK)?;
            let Some(data) = lookup.subtable(index) else {
                continue;
            };
            let next = if self.table.places {
                position::apply(self, (lookup, data), at)?
            } else {
                substitute::apply(self, (lookup, data), at)?
            };
            if next.is_some() {
                return Ok(next);
            }
        }
        Ok(None)
    }

    /// The place of the last glyph before `at` that is no mark.
    fn base(&self, at: usize) -> Option<usize> {
        self.bases.get(at).copied().flatten()
    }

    /// Notes what [`Self::base`] gives.
    fn based(&mut self) {
        let mut last = None;
        self.bases = self
            .slots
            .iter()
            .enumerate()
            .map(|(at, slot)| {
                let before = last;
                if slot.characters > 0 && slot.class != MARK {
                    last = Some(at);
                }
                before
            })
            .collect();
    }

    /// The place of the next glyph after `from`, or the last before it where `back`, that `lookup`
    /// does not ignore.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) out of work.
    fn beside(
        &self,
        lookup: &Lookup<'_>,
        from: usize,
        back: bool,
    ) -> Result<Option<usize>, PdfError> {
        let mut at = from;
        loop {
            spend(self.objects, 1)?;
            let next = if back {
                at.checked_sub(1)
            } else {
                Some(self.past(at)).filter(|place| *place < self.slots.len())
            };
            let Some(place) = next else {
                return Ok(None);
            };
            if self.shows(lookup, place) {
                return Ok(Some(place));
            }
            at = place;
        }
    }

    /// Whether one glyph can show the characters at `places`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) out of work.
    fn carries(&self, places: Range<usize>) -> Result<bool, PdfError> {
        if places.len() > LONGEST {
            return Ok(false);
        }
        spend(self.objects, count(places.len()))?;
        Ok(self.letters.get(places).is_some_and(|own| {
            own.iter()
                .map(|letter| letter.character.len_utf16())
                .sum::<usize>()
                <= LONGEST
        }))
    }

    /// Applies the lookup at `index` to the run.
    ///
    /// # Errors
    ///
    /// As [`Shaper::shape`].
    fn each(&mut self, index: u16) -> Result<(), PdfError> {
        let Some(lookup) = self.lookup(index)? else {
            return Ok(());
        };
        // ReverseChainSingleSubst goes from the end.
        if !self.table.places && lookup.kind == 8 {
            for at in (0..self.slots.len()).rev() {
                let _next = self.apply(&lookup, at)?;
            }
            return Ok(());
        }
        let mut at = 0;
        while at < self.slots.len() {
            at = self.apply(&lookup, at)?.unwrap_or_else(|| self.past(at));
        }
        Ok(())
    }

    /// The glyph at `at`.
    fn glyph(&self, at: usize) -> Option<u16> {
        let slot = self.slots.get(at)?;
        (slot.characters > 0).then_some(slot.glyph)
    }

    /// Places the glyph at `at` by `link`, right and up of that by `shift` where it says so.
    fn link(&mut self, at: usize, link: Link, shift: [Option<i32>; 2]) {
        if let Some(slot) = self.slots.get_mut(at) {
            slot.link = Some(link);
            for (own, given) in slot.shift.iter_mut().zip(shift) {
                *own = given.unwrap_or(*own);
            }
        }
    }

    /// The lookup at `index`, none where it is damaged.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) out of work.
    fn lookup(&mut self, index: u16) -> Result<Option<Lookup<'font>>, PdfError> {
        spend(self.objects, LOOKUP_WORK)?;
        if let Some(known) = self.table.known.get(&index) {
            return Ok(*known);
        }
        let data = (self.table.data, self.table.places);
        let found = Flaw::sound(Lookup::read(self.objects, data, self.classes, index))?;
        let _none = self.table.known.insert(index, found);
        Ok(found)
    }

    /// Lays the point `entrance` right of the origin of the glyph at the second place on that `exit`
    /// right of that of the first.
    fn meet(&mut self, [first, second]: [usize; 2], [exit, entrance]: [i32; 2]) {
        let mut sides = [(first, exit), (second, entrance)];
        if self.leftward {
            sides.reverse();
        }
        let [(left, end), (right, start)] = sides;
        let width = self.glyph(left).map_or(0, |glyph| self.width(glyph));
        if let Some(slot) = self.slots.get_mut(left) {
            let [across, _] = slot.shift;
            slot.moved = clamped(
                i64::from(end)
                    .saturating_add(across.into())
                    .saturating_sub(width),
            );
        }
        if let Some(slot) = self.slots.get_mut(right) {
            let [across, up] = slot.shift;
            slot.moved = slot.moved.saturating_sub(start).saturating_sub(across);
            slot.shift = [start.saturating_neg(), up];
        }
    }

    /// The place past the glyph at `at`.
    fn past(&self, at: usize) -> usize {
        let own = self.slots.get(at).map_or(0, |slot| slot.characters);
        at.saturating_add(own.max(1))
    }

    /// Puts `glyphs` in the place of those at `places`, each but the last showing one character.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) out of work.
    fn put(&mut self, places: Range<usize>, glyphs: &[u16]) -> Result<(), PdfError> {
        spend(self.objects, count(places.len()))?;
        let last = glyphs.len().saturating_sub(1);
        let kept = places.start..places.start.saturating_add(glyphs.len());
        let rest = places.len().saturating_sub(last);
        for (index, slot) in self
            .slots
            .get_mut(places.clone())
            .unwrap_or_default()
            .iter_mut()
            .enumerate()
        {
            *slot = glyphs.get(index).map_or_else(Slot::default, |glyph| {
                Slot::new(*glyph, if index == last { rest } else { 1 }, self.classes)
            });
        }
        // The contexts it lies in now hold what took its place.
        for frame in &mut self.frames {
            spend(self.objects, 1)?;
            let [from, to] =
                [places.start, places.end].map(|end| frame.partition_point(|own| *own < end));
            if from < to && to.saturating_sub(from) != glyphs.len() {
                spend(self.objects, count(frame.len()))?;
                drop(frame.splice(from..to, kept.clone()));
            }
        }
        Ok(())
    }

    /// Whether the font has `glyph` and it can be drawn.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) out of work or for an outline past a limit.
    fn selects(&mut self, glyph: u16) -> Result<bool, PdfError> {
        if let Some(known) = self.sound.get(&glyph) {
            return Ok(*known);
        }
        let found = (self.selects)(self.objects, glyph)?;
        let _none = self.sound.insert(glyph, found);
        Ok(found)
    }

    /// Appends the glyphs to `out`, each placed from where it would be by the advances alone.
    fn settle(mut self, out: &mut Vec<Shaped>) {
        let (mut pen, mut before) = (0_i64, 0_usize);
        // Where each glyph is by the advances alone, and how many are before it.
        let mut pens = Vec::new();
        if self.slots.iter().any(|slot| slot.link.is_some()) {
            for slot in &self.slots {
                let own = if slot.characters > 0 {
                    self.width(slot.glyph).saturating_add(slot.moved.into())
                } else {
                    0
                };
                if self.leftward {
                    pen = pen.saturating_sub(own);
                }
                pens.push((pen, before));
                if !self.leftward {
                    pen = pen.saturating_add(own);
                }
                before = before.saturating_add(usize::from(slot.characters > 0));
            }
        }
        let mut chain = Vec::new();
        for start in 0..pens.len() {
            let mut at = start;
            // Each link is followed once, so a circle of them ends.
            while let Some(link) = self.slots.get_mut(at).and_then(|slot| slot.link.take()) {
                chain.push((at, link));
                at = link.place();
            }
            while let Some((own, link)) = chain.pop() {
                let to = link.place();
                let marked = self.slots.get(to).copied().unwrap_or_default();
                let [across, up] = marked.shift;
                let (right, behind) = match link {
                    Link::Cursive(_) => (0_i32, 0_usize),
                    Link::Mark(_) => {
                        let [(from, count), (base, first)] =
                            [own, to].map(|place| pens.get(place).copied().unwrap_or_default());
                        let apart = base.saturating_sub(from);
                        (
                            clamped(apart.saturating_add(across.into())),
                            count.saturating_sub(first).saturating_add(marked.behind),
                        )
                    }
                };
                if let Some(slot) = self.slots.get_mut(own) {
                    slot.behind = behind;
                    let [x, y] = slot.shift;
                    slot.shift = [x.saturating_add(right), y.saturating_add(up)];
                }
            }
        }
        let shown = self.slots.iter().filter(|slot| slot.characters > 0);
        out.extend(shown.map(|slot| Shaped {
            behind: slot.behind,
            characters: slot.characters,
            glyph: slot.glyph,
            moved: slot.moved,
            shift: slot.shift,
        }));
    }

    /// Whether a glyph is at `at` and `lookup` does not ignore it.
    fn shows(&self, lookup: &Lookup<'_>, at: usize) -> bool {
        self.slots
            .get(at)
            .is_some_and(|slot| slot.characters > 0 && !lookup.ignores(slot))
    }

    /// Whether the lookup being applied is for the glyph at `at`: a ligature takes the form of its first letter.
    fn takes(&self, at: usize) -> bool {
        self.form.is_none()
            || self
                .letters
                .get(at)
                .is_some_and(|letter| letter.form == self.form)
    }

    /// The advance of `glyph`, in font units.
    fn width(&self, glyph: u16) -> i64 {
        self.program.measured(glyph.into()).unwrap_or(0)
    }
}

/// The lookups that apply to text of `script`, each after its stage, as [`staged`] gives, then in the order of
/// the lookup list of the layout table `data`, GPOS where it `places`.
///
/// # Errors
///
/// [`Flaw::Damaged`] for a damaged table, [`Flaw::Failed`] out of work.
fn applied(
    objects: Objects<'_>,
    (data, places): (&[u8], bool),
    script: [u8; 4],
) -> Result<BTreeSet<(usize, u16)>, Flaw> {
    let mut found = BTreeSet::new();
    if data.is_empty() {
        return Ok(found);
    }
    let [scripts, features, lookups] = [4, 6, 8].map(|at| below(data, at));
    let (Some(systems), Some(named), Some(listed), Some(1)) =
        (scripts, features, lookups, short(data, 0))
    else {
        return Err(Flaw::Damaged);
    };
    holds(systems, 0, 6)?;
    holds(named, 0, 6)?;
    holds(listed, 0, 2)?;
    let count = short(systems, 0).unwrap_or(0);
    spend(objects, count.into())?;
    let place = |wanted: [u8; 4]| {
        (0..count).map(|index| entry(2, index, 6)).find(|at| {
            systems
                .get(*at..)
                .is_some_and(|own| own.starts_with(&wanted))
        })
    };
    let Some(at) = place(script).or_else(|| place(DEFAULT)) else {
        return Ok(found);
    };
    let own = below(systems, at.saturating_add(4)).ok_or(Flaw::Damaged)?;
    let Some(system) = offset(own, 0)? else {
        return Ok(found);
    };
    holds(system, 4, 2)?;
    let needed = short(system, 2).filter(|index| *index != u16::MAX);
    let others = (0..short(system, 4).unwrap_or(0))
        .filter_map(|index| Some((short(system, entry(6, index, 2))?, false)));
    for (index, required) in needed.map(|index| (index, true)).into_iter().chain(others) {
        spend(objects, 1)?;
        let record = entry(2, index, 6);
        if short(named, 0) <= Some(index) {
            return Err(Flaw::Damaged);
        }
        let tag = named.get(record..record.saturating_add(4));
        let Some(stage) = staged((script, places), tag.unwrap_or_default(), required) else {
            continue;
        };
        let feature = below(named, record.saturating_add(4)).ok_or(Flaw::Damaged)?;
        holds(feature, 2, 2)?;
        for position in 0..short(feature, 2).unwrap_or(0) {
            spend(objects, LOOKUP_WORK)?;
            found.extend(short(feature, entry(4, position, 2)).map(|lookup| (stage, lookup)));
        }
    }
    Ok(found)
}

/// Takes the work of a run of `letters`.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) out of work.
fn begin(objects: Objects<'_>, letters: &[Typed]) -> Result<(), PdfError> {
    let each = count(letters.len()).saturating_mul(LETTER_WORK);
    spend(objects, each.saturating_add(RUN_WORK))
}

/// `value` as an adjustment.
fn clamped(value: i64) -> i32 {
    i32::try_from(value).unwrap_or(if value < 0 { i32::MIN } else { i32::MAX })
}

/// `length` in 64 bits.
fn count(length: usize) -> u64 {
    u64::try_from(length).unwrap_or(u64::MAX)
}

/// The stage the feature `tag` applies in to text of `script`, by GPOS where it `places`: of [`STAGES`] for GSUB
/// and Arabic, else one for all; none where it does not and is not `required`.
fn staged((script, places): ([u8; 4], bool), tag: &[u8], required: bool) -> Option<usize> {
    let arabic = script == ARABIC;
    let own = if arabic && !places {
        STAGES.iter().position(|stage| stage.1.contains(&tag))
    } else {
        (FEATURES.contains(&tag) || arabic && tag == b"curs").then_some(0)
    };
    own.or_else(|| required.then_some(0))
}
