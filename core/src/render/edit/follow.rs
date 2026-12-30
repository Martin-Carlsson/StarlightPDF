//! Links, text markup and redaction marks kept on the characters they cover
//! (ISO 32000-2:2020, 12.5.6.5, 12.5.6.10, 12.5.6.23).

use alloc::collections::BTreeMap;
use alloc::collections::btree_map::Entry;

use crate::PdfError;
use crate::annotations::{self, AnnotationKind, array, bounds, tolerated};
use crate::limits::{OBJECT_COUNTED, mapped};
use crate::objects::ObjectId;
use crate::overlay::Object;
use crate::page::display::{Affine, SCALE, display, units};
use crate::render::data;
use crate::render::edit::host::{NEAR, is_near};
use crate::render::edit::plan::{Placed, Plan};
use crate::render::edit::request::Request;
use crate::render::edit::tokens::Source;
use crate::render::edit::view::View;
use crate::render::fixed::{Fixed, quotient, saturated};
use crate::render::geometry::{Matrix, Point};
use crate::render::grouping::{Item, push, sort, union};
use crate::render::job::Job;
use crate::render::math;
use crate::render::redact::marks::{cross, hull};
use crate::render::rewrite::stage::Stage;
use crate::render::text::font::THOUSAND;
use crate::render::text::{Settings, scaled};
use crate::store::Held;

/// Work of reading a byte.
const BYTE_WORK: u64 = 24;

/// Work of drawing a byte.
const DRAWN_WORK: u64 = 0x60;

/// About the bytes a number of a quadrilateral takes: read, mapped, written and drawn.
const NUMBER: u64 = 0x100;

/// Work of writing such a number, or mapping eight.
const NUMBER_WORK: u64 = 0x400;

/// Work of following a reference.
const REFERENCE_WORK: u64 = 0x600;

/// Work of testing whether an area holds a character, or noting one it does.
const TEST_WORK: u64 = 0x40;

/// A character of a line before the edit.
struct Character {
    /// Its box's center as displayed.
    middle: Point,
    /// It moves or goes.
    moved: bool,
    /// Its places after, in [`Moves::ranks`], first and past the last; none where it goes.
    places: [usize; 2],
}

/// What a link, text markup or redaction mark covers.
struct Covering {
    /// Its kind.
    kind: AnnotationKind,
    /// It has `QuadPoints`, or gets them.
    listed: bool,
    /// The quadrilaterals it covers in default user space, eight numbers each.
    quads: Vec<i128>,
}

/// A paragraph and a line of it, as laid out.
type Line = (usize, usize);

/// The characters of a page's lines before and after an edit.
struct Moves<'page> {
    /// They after it, by line and along it.
    after: Vec<Place>,
    /// They before it, from the top.
    before: Vec<Character>,
    /// The lines after it, in order, and the box around the characters of each, as theirs.
    lines: Vec<(Line, [Fixed; 4])>,
    /// Where in `after` the places of each of `before` are.
    ranks: Vec<usize>,
    /// What the page showed.
    view: &'page View<'page>,
}

impl<'page> Moves<'page> {
    /// Adds the characters `glyphs` of `line`, spaces where told, held in `held`, those shown again as
    /// `anew` tells in the order of their glyphs.
    ///
    /// # Errors
    ///
    /// As [`push`] and [`Job::spend`].
    fn add(
        &mut self,
        job: &Job<'_>,
        (line, glyphs): (Line, impl Iterator<Item = (usize, bool)>),
        (request, plan, anew): (&Request, &Plan, &[(usize, &Placed)]),
        held: &mut Held,
    ) -> Result<(), PdfError> {
        let turn = turned(self.view, line.0);
        for (index, space) in glyphs {
            job.spend(1)?;
            let Some(glyph) = self.view.glyphs.get(index) else {
                continue;
            };
            let first = self.ranks.len();
            let shape = glyph.shape.then(&turn);
            let old = Place::new((line, index), &shape, glyph.corners, (space, Source::Kept));
            let edges = old.edges;
            if plan.gone.binary_search(&index).is_err() {
                push(job, held, &mut self.ranks, index)?;
                push(job, held, &mut self.after, old)?;
            }
            let mut moved = false;
            let code = |at: usize| self.view.glyphs.len().saturating_add(at);
            let earlier = plan.joined.partition_point(|entry| entry.0 < index);
            let shared = plan.joined.get(earlier..).unwrap_or_default();
            for &(_, before) in shared.iter().take_while(|entry| entry.0 == index) {
                job.spend(1)?;
                push(job, held, &mut self.ranks, code(before))?;
                moved = true;
            }
            let from = anew.partition_point(|entry| entry.0 < index);
            let own = anew.get(from..).unwrap_or_default();
            // Those that show it again are first.
            for &(_, placed) in own.iter().take_while(|entry| entry.0 == index) {
                job.spend(1)?;
                let Some((map, corners)) = shown(self.view, request, placed, glyph.corners) else {
                    continue;
                };
                let at = ((line.0, placed.line), code(placed.turn));
                let is = (placed.space, placed.source);
                let new = Place::new(at, &map.then(&turn), corners, is);
                if placed.source == Source::Kept {
                    moved |= !edges
                        .into_iter()
                        .zip(new.edges)
                        .all(|(one, next)| is_near(one, next));
                    push(job, held, &mut self.ranks, at.1)?;
                }
                push(job, held, &mut self.after, new)?;
            }
            let past = self.ranks.len();
            moved |= past == first;
            let [left, top, right, bottom] = glyph.extent;
            let character = Character {
                middle: Point {
                    across: half(left, right),
                    down: half(top, bottom),
                },
                moved,
                places: [first, past],
            };
            push(job, held, &mut self.before, character)?;
        }
        Ok(())
    }

    /// Where the areas of `covering`, on a page displayed through `matrix`, go; none where no character
    /// they cover moves or goes, none stays on the page or a coordinate overflows.
    ///
    /// Each run of the characters covered on a line gets one: a character that stayed and is neither
    /// covered nor a space ends it, as do typed ones between two that no area covers both of. `noted`
    /// holds, for each of `after`, the last `number` that covered it, whether by an area replaced, and
    /// the last one before it that an area covering it covers too.
    ///
    /// # Errors
    ///
    /// As [`Held::take`] and [`Job::spend`].
    fn areas(
        &self,
        job: &Job<'_>,
        covering: &Covering,
        matrix: &Affine,
        (noted, number): (&mut [Note], usize),
        held: &mut Held,
    ) -> Result<Option<Vec<i128>>, PdfError> {
        let Some(shown) = annotations::transformed(matrix, &covering.quads, true) else {
            return Ok(None);
        };
        let mut covered = Vec::new();
        let mut inside = Vec::new();
        let mut stays = Vec::new();
        let (mut kept, mut moved) = (false, false);
        for (quad, own) in covering
            .quads
            .as_chunks::<8>()
            .0
            .iter()
            .zip(shown.as_chunks::<8>().0)
        {
            job.spend(NUMBER_WORK)?;
            let Some(area) = polygon(own) else {
                return Ok(None);
            };
            let low = area.iter().map(|point| point.down).min();
            let high = area.iter().map(|point| point.down).max();
            let from = self
                .before
                .partition_point(|found| Some(found.middle.down) < low);
            let past = self
                .before
                .partition_point(|found| Some(found.middle.down) <= high);
            let band = self.before.get(from..past).unwrap_or_default();
            job.spend(data::wide(band.len()).saturating_mul(TEST_WORK))?;
            let mut replaced = false;
            for found in band.iter().filter(|found| holds(&area, found.middle)) {
                replaced |= found.moved;
                kept |= found.places[0] < found.places[1];
            }
            moved |= replaced;
            if !replaced {
                stays.extend(quad);
            }
            inside.clear();
            for found in band.iter().filter(|found| holds(&area, found.middle)) {
                let [first, last] = found.places;
                for &rank in self.ranks.get(first..last).unwrap_or_default() {
                    job.spend(TEST_WORK)?;
                    push(job, held, &mut inside, rank)?;
                }
            }
            sort(job, &mut inside, |&rank| rank)?;
            inside.dedup();
            let mut before = None;
            for &rank in &inside {
                match noted.get_mut(rank) {
                    Some(known) if known.0 == number => {
                        known.1 |= replaced;
                        known.2 = known.2.max(before);
                    }
                    Some(known) => {
                        *known = (number, replaced, before);
                        push(job, held, &mut covered, rank)?;
                    }
                    None => {}
                }
                before = Some(rank);
            }
        }
        if !(kept && moved) {
            return Ok(None);
        }
        sort(job, &mut covered, |&rank| rank)?;
        let mut places = Vec::new();
        held.reserve(&mut places, covered.len(), job.objects.operation())?;
        places.extend(
            covered
                .iter()
                .filter_map(|&rank| Some((rank, self.after.get(rank)?, noted.get(rank)?.1))),
        );
        let mut made = Vec::new();
        let shared =
            |from: usize, rank: usize| noted.get(rank).is_some_and(|own| own.2 == Some(from));
        for run in places.chunk_by(|&(from, one, _), &(rank, next, _)| {
            one.line == next.line
                && next.solid[0] <= one.solid[1]
                && (next.typed == one.typed || shared(from, rank))
        }) {
            held.take(NUMBER.saturating_mul(8), job.objects.operation())?;
            let clear = covering.kind == AnnotationKind::Redact;
            made.extend(self.around(run, clear).into_iter().flatten());
        }
        Ok(
            annotations::transformed(matrix, &made, false).map(|mut found| {
                found.append(&mut stays);
                found
            }),
        )
    }

    /// The corners of the least quadrilateral around the characters of `run` told to move, each by its
    /// place in `after`: two sides along their line, the others leaning as the first and last do; none
    /// where none is told to. The first two are along its upper edge, the others below them.
    ///
    /// Where `clear`, for a mark that takes all it meets, it is [`Self::cleared`].
    fn around(&self, run: &[(usize, &Place, bool)], clear: bool) -> Option<[i128; 8]> {
        let moving = run.iter().filter(|entry| entry.2);
        let ends = [moving.clone().next()?, moving.clone().next_back()?];
        let [first, last] = ends.map(|entry| entry.1);
        let boxes = moving.map(|&(_, place, _)| {
            let [_, top, _, bottom] = place.edges;
            let ([left, _], [_, right]) = (place.sides(first.slant), place.sides(last.slant));
            [left[0], top, right[1], bottom]
        });
        let mut found = boxes.reduce(union)?;
        if clear {
            found = self.cleared(ends, found);
        }
        let [start, upper, end, lower] = found;
        let [aa, bb, cc, dd, ee, ff] = turned(self.view, first.line.0).terms;
        // The inverse of a turn.
        let back = Matrix {
            terms: [aa, cc, bb, dd, ee, ff],
        };
        let mut made = [0; 8];
        let corners = [upper, lower].map(|down| {
            [(start, first.slant), (end, last.slant)].map(|(along, slant)| Point {
                across: along.plus(slant.times(down)),
                down,
            })
        });
        let slots = made.as_chunks_mut::<2>().0;
        for (slot, &corner) in slots.iter_mut().zip(corners.as_flattened()) {
            let point = back.apply(corner);
            *slot = [point.across, point.down].map(|value| {
                let scaled = i128::from(value.bits()).saturating_mul(SCALE);
                quotient(scaled, 1_i128 << 32_u32).unwrap_or_default()
            });
        }
        Some(made)
    }

    /// The box `found` from the first to the last of `ends`, its sides leaning as they do, drawn in by a
    /// quarter at most to clear the lines above and below and the characters beside it: one that may
    /// paint past its box by that quarter.
    fn cleared(
        &self,
        [&(start, first, _), &(end, last, _)]: [&(usize, &Place, bool); 2],
        found: [Fixed; 4],
    ) -> [Fixed; 4] {
        let [mut left, mut top, mut right, mut bottom] = found;
        let quarter = |from: Fixed, to: Fixed| Fixed::from_bits(to.minus(from).bits() >> 2_u32);
        let beside = |rank: Option<usize>| {
            let place = self.after.get(rank?)?;
            (place.line == first.line).then_some(place)
        };
        let apart = |place: &Place, most: Fixed| {
            if place.space { NEAR } else { most }
        };
        if let Some(place) = beside(start.checked_sub(1)) {
            let most = quarter(first.edges[0], first.edges[2]);
            let clear = place.sides(first.slant)[1][1].plus(apart(place, most));
            left = left.max(clear.min(left.plus(most)));
        }
        if let Some(place) = beside(end.checked_add(1)) {
            let most = quarter(last.edges[0], last.edges[2]);
            let clear = place.sides(last.slant)[0][0].minus(apart(place, most));
            right = right.min(clear.max(right.minus(most)));
        }
        let most = quarter(top, bottom);
        let (paragraph, number) = first.line;
        let line = |other: Option<usize>| {
            let own = (paragraph, other?);
            let at = self
                .lines
                .binary_search_by_key(&own, |entry| entry.0)
                .ok()?;
            Some(self.lines.get(at)?.1)
        };
        if let Some([_, _, _, lower]) = line(number.checked_sub(1)) {
            top = top.max(lower.plus(NEAR).min(top.plus(most)));
        }
        if let Some([_, upper, _, _]) = line(number.checked_add(1)) {
            bottom = bottom.min(upper.minus(NEAR).max(bottom.minus(most)));
        }
        [left, top, right, bottom]
    }

    /// The characters of what `view` shows, which `plan` changes as `request` asks.
    ///
    /// # Errors
    ///
    /// As [`Self::add`] and [`sort`].
    fn new(
        job: &Job<'_>,
        view: &'page View<'page>,
        (request, plan): (&Request, &Plan),
        held: &mut Held,
    ) -> Result<Self, PdfError> {
        let mut anew = Vec::new();
        for placed in &plan.placed {
            job.spend(1)?;
            push(job, held, &mut anew, (placed.glyph, placed))?;
        }
        sort(job, &mut anew, |entry| {
            (entry.0, entry.1.source != Source::Kept)
        })?;
        let mut made = Self {
            after: Vec::new(),
            before: Vec::new(),
            lines: Vec::new(),
            ranks: Vec::new(),
            view,
        };
        for paragraph in 0..view.groups.paragraphs.len() {
            for (number, line) in view.lines(paragraph).iter().enumerate() {
                let [first, past] = line.items;
                let items = view.groups.items.get(first..past).unwrap_or_default();
                let shown = items.iter().filter_map(|item| match *item {
                    Item::Character(member) => Some((member.glyph, false)),
                    Item::Space(_) => None,
                });
                let blanks = line.leading[0]..line.trailing[1];
                let spaces = blanks.filter_map(|at| Some((view.blank(at)?.glyph, true)));
                let given = ((paragraph, number), shown.chain(spaces));
                made.add(job, given, (request, plan, &anew), held)?;
            }
        }
        sort(job, &mut made.before, |found| {
            (found.middle.down, found.places)
        })?;
        sort(job, &mut made.after, |place| {
            (place.line, place.middle(), place.index)
        })?;
        let count = view.glyphs.len().saturating_add(plan.placed.len());
        let mut ranks = Vec::new();
        held.reserve(&mut ranks, count, job.objects.operation())?;
        ranks.resize(count, usize::MAX);
        let (mut solid, mut typed) = (0_usize, 0_usize);
        for (rank, place) in made.after.iter_mut().enumerate() {
            job.spend(1)?;
            let [_, own] = place.solid;
            place.solid = [solid, solid.saturating_add(own)];
            solid = place.solid[1];
            typed = typed.saturating_add(place.typed);
            place.typed = typed;
            if let Some(slot) = ranks.get_mut(place.index) {
                *slot = rank;
            }
        }
        for place in &mut made.ranks {
            job.spend(1)?;
            *place = ranks.get(*place).copied().unwrap_or(usize::MAX);
        }
        for line in made.after.chunk_by(|one, next| one.line == next.line) {
            job.spend(data::wide(line.len()))?;
            let around = line.iter().map(|place| (place.line, place.edges));
            if let Some(found) = around.reduce(|one, next| (one.0, union(one.1, next.1))) {
                push(job, held, &mut made.lines, found)?;
            }
        }
        Ok(made)
    }
}

/// What is known of a character covered, as [`Moves::areas`] notes it.
type Note = (usize, bool, Option<usize>);

/// A character after the edit.
struct Place {
    /// Its box: left, top, right and bottom, its line being level and its sides upright.
    edges: [Fixed; 4],
    /// The glyph it is of or, past the page's, the [`Placed::turn`] of the code.
    index: usize,
    /// The line it is on.
    line: Line,
    /// How far along its line its sides lean, by how far down.
    slant: Fixed,
    /// How many characters that were on the page, but spaces, come before it, and up to it.
    solid: [usize; 2],
    /// Whether it is a space.
    space: bool,
    /// How many typed characters there are up to it.
    typed: usize,
}

impl Place {
    /// How far along its line its box's middle is.
    fn middle(&self) -> Fixed {
        let [left, top, right, bottom] = self.edges;
        half(left, right).plus(self.slant.times(half(top, bottom)))
    }

    /// That of a glyph of the box `corners`, which `shape` maps to where `line` is level, a space or
    /// not and from `source`.
    fn new(
        (line, index): (Line, usize),
        shape: &Matrix,
        corners: [Fixed; 4],
        (space, source): (bool, Source),
    ) -> Self {
        let [_, _, along, across, _, _] = shape.terms;
        let slant = along.over(across).unwrap_or_default();
        let (one, none) = (Fixed::from_i64(1), Fixed::default());
        let upright = Matrix {
            terms: [one, none, none.minus(slant), one, none, none],
        };
        Self {
            edges: shape.then(&upright).extent(corners),
            index,
            line,
            slant,
            solid: [0, usize::from(source == Source::Kept && !space)],
            space,
            typed: usize::from(source == Source::Typed),
        }
    }

    /// Its left and its right side, each the least and most, where lines leaning by `slant` through its
    /// corners meet the origin's level.
    fn sides(&self, slant: Fixed) -> [[Fixed; 2]; 2] {
        let [left, top, right, bottom] = self.edges;
        let [one, other] = [top, bottom].map(|down| self.slant.minus(slant).times(down));
        [left, right].map(|side| [side.plus(one.min(other)), side.plus(one.max(other))])
    }
}

/// The annotations and `Annots` arrays met, by number and generation: of an array, itself where none of its annotations
/// moved, else the page that has them, or the new array once another page lists it.
pub(super) type Seen = BTreeMap<(u32, u16), Option<ObjectId>>;

/// What `annotation` covers; none for one of another kind or not valid.
///
/// Its `QuadPoints`, or its `Rect` without them or, of a link, where they go outside it
/// (12.5.2, 12.5.6.5, 12.5.6.10, 12.5.6.23).
///
/// # Errors
///
/// As [`read`].
fn covering(job: &Job<'_>, annotation: &Object) -> Result<Option<Covering>, PdfError> {
    let Some(Object::Name(subtype)) = read(job, annotation, b"Subtype")? else {
        return Ok(None);
    };
    let kind = annotations::kind(&subtype);
    let follows = matches!(
        kind,
        AnnotationKind::Highlight
            | AnnotationKind::Link
            | AnnotationKind::Redact
            | AnnotationKind::Squiggly
            | AnnotationKind::Strikeout
            | AnnotationKind::Underline
    );
    if !follows || !matches!(*annotation, Object::Dictionary(_)) {
        return Ok(None);
    }
    let sides = read(job, annotation, b"Rect")?.and_then(|given| numbers(&given));
    let Some(rect) = sides.filter(|found| found.len() == 4) else {
        return Ok(None);
    };
    let [left, bottom, right, top] = bounds(&rect);
    let whole = vec![left, top, right, top, left, bottom, right, bottom];
    let Some(given) = read(job, annotation, b"QuadPoints")? else {
        return Ok(None);
    };
    if matches!(given, Object::Null) {
        return Ok(Some(Covering {
            kind,
            listed: kind != AnnotationKind::Link,
            quads: whole,
        }));
    }
    let Some(found) =
        numbers(&given).filter(|found| !found.is_empty() && found.len().is_multiple_of(8))
    else {
        return Ok(None);
    };
    let [near, low, far, high] = bounds(&found);
    let outside = near < left || low < bottom || far > right || high > top;
    Ok(Some(Covering {
        kind,
        listed: true,
        quads: if kind == AnnotationKind::Link && outside {
            whole
        } else {
            found
        },
    }))
}

/// `value` followed through references, and the last; none where it cannot be read or is in `seen`.
///
/// # Errors
///
/// As [`tolerated`] and [`Job::spend`].
fn ended(
    job: &Job<'_>,
    value: Object,
    seen: &Seen,
) -> Result<Option<(Object, Option<ObjectId>)>, PdfError> {
    let (mut found, mut last) = (value, None);
    for _ in 0..=job.objects.depth_limit() {
        let Object::Reference(id) = found else {
            job.spend(data::size(&found).saturating_mul(BYTE_WORK))?;
            return Ok(Some((found, last)));
        };
        if seen.contains_key(&key(id)) {
            return Ok(None);
        }
        job.spend(REFERENCE_WORK)?;
        let next = job.overlay.resolve(job.objects, id).map(Some);
        let Some(reached) = tolerated(job.objects, next, None)? else {
            // Fails if no work was left to read it.
            job.spend(1)?;
            return Ok(None);
        };
        (found, last) = (reached, Some(id));
    }
    let unended = PdfError::unended(job.objects.operation());
    tolerated(job.objects, Err(unended), None)
}

/// Puts the annotations of the page `id`, which showed `view`, on the characters they cover where
/// `plan`, written in `stage`, has them, as `request` asks; one that cannot be read stays.
///
/// Those in `seen` are skipped; a page whose `Annots` array is there takes it as moved. Those met are added, annotations
/// held in `kept`.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) under strict for a damaged object, else as
/// [`Moves::new`], [`Moves::areas`] and [`Stage::set`].
pub(super) fn followed(
    job: &Job<'_>,
    view: &View<'_>,
    (id, request, plan): (ObjectId, &Request, &Plan),
    (stage, held): (&mut Stage, &Held),
    (seen, kept): (&mut Seen, &mut Held),
) -> Result<(), PdfError> {
    let (objects, overlay) = (job.objects, &*job.overlay);
    let page = stage.get(job, id)?;
    let (annots, source) = tolerated(objects, listing(job, &page, seen), (Object::Null, None))?;
    if let Object::Reference(own) = annots {
        return shared(job, (id, page), own, (stage, seen));
    }
    let mut listed = if let Object::Array(items) = annots {
        items
    } else {
        Vec::new()
    };
    // Fails if no work was left to read them.
    job.spend(1)?;
    if listed.is_empty() {
        return Ok(());
    }
    if let Some(own) = source {
        // First, as it may list itself.
        let _old: Option<Option<ObjectId>> = seen.insert(key(own), Some(own));
    }
    let matrix = display(objects, overlay, &page)?.matrix;
    let mut lent = held.hold(0, job.objects.operation())?;
    let moves = Moves::new(job, view, (request, plan), &mut lent)?;
    let mut noted = Vec::new();
    lent.reserve(&mut noted, moves.after.len(), job.objects.operation())?;
    noted.resize(moves.after.len(), (0, false, None));
    let mut direct = false;
    let size = data::wide(size_of::<Object>());
    let entry = mapped::<(u32, u16), Option<ObjectId>>(1);
    for (number, item) in (1..).zip(&mut listed) {
        lent.take(size.saturating_mul(2), objects.operation())?;
        job.spend(1)?;
        let found = ended(job, item.clone(), seen)?;
        if let Object::Reference(given) = *item {
            let last = found.as_ref().and_then(|met| met.1).unwrap_or(given);
            if let Entry::Vacant(free) = seen.entry(key(last)) {
                let _none: &mut Option<ObjectId> = free.insert(None);
                lent.give(entry);
                kept.take(entry, objects.operation())?;
            }
        }
        let Some((annotation, own)) = found else {
            continue;
        };
        let Some(covered) = covering(job, &annotation)? else {
            continue;
        };
        let count = data::wide(covered.quads.len());
        let mut scratch = held.hold(count.saturating_mul(NUMBER), job.objects.operation())?;
        let Some(quads) =
            moves.areas(job, &covered, &matrix, (&mut noted, number), &mut scratch)?
        else {
            continue;
        };
        job.spend(data::wide(quads.len()).saturating_mul(NUMBER_WORK))?;
        let places = [
            (b"QuadPoints".to_vec(), array(&quads)),
            (b"Rect".to_vec(), array(&bounds(&quads))),
        ];
        let Some(look) = look(job, (&annotation, covered.kind), &places, &matrix)? else {
            continue;
        };
        // As staged: it may be an object the text's change also set.
        let mut made = match own {
            Some(reached) => stage.get(job, reached)?,
            None => annotation,
        };
        for (key, value) in places {
            if covered.listed || key == b"Rect" {
                made.set(&key, Some(value));
            }
        }
        if !matches!(look, Object::Null) {
            let drawn = stage.add(job, look)?;
            made.set(b"AP", Some(annotations::appearances(drawn)));
            made.set(b"AS", None);
        }
        if let Some(reached) = own {
            stage.set(job, reached, made)?;
        } else {
            *item = made;
            direct = true;
        }
    }
    if direct {
        let mut dictionary = stage.get(job, id)?;
        dictionary.set(b"Annots", Some(Object::Array(listed)));
        stage.set(job, id, dictionary)?;
        if let Some(own) = source {
            let _old: Option<Option<ObjectId>> = seen.insert(key(own), Some(id));
        }
    }
    Ok(())
}

/// The middle of `one` and `other`.
const fn half(one: Fixed, other: Fixed) -> Fixed {
    Fixed::from_bits(one.bits().midpoint(other.bits()))
}

/// Whether the convex polygon `area`, counterclockwise, holds `point`, on its edge too; one without
/// an area holds none.
fn holds(area: &[Point], point: Point) -> bool {
    let next = area.iter().skip(1).chain(area.first());
    area.len() > 2
        && area
            .iter()
            .zip(next)
            .all(|(&from, &to)| cross(from, to, point) >= 0)
}

/// What [`Seen`] knows `id` by.
const fn key(id: ObjectId) -> (u32, u16) {
    (id.number, id.generation)
}

/// The `Annots` of the page `dictionary`, an array or null, and the last reference to it; the reference itself where it
/// is an array in `seen`, which is not read (7.7.3.3).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for another value, else as [`Overlay::direct`](crate::overlay::Overlay::direct).
fn listing(
    job: &Job<'_>,
    dictionary: &Object,
    seen: &Seen,
) -> Result<(Object, Option<ObjectId>), PdfError> {
    let mut found = dictionary.get(b"Annots").unwrap_or(Object::Null);
    let mut last = None;
    for _ in 0..=job.objects.depth_limit() {
        if let Object::Reference(id) = found
            && !matches!(seen.get(&key(id)), Some(&Some(_)))
        {
            found = job.overlay.resolve(job.objects, id)?;
            last = Some(id);
        } else if matches!(
            found,
            Object::Array(_) | Object::Null | Object::Reference(_)
        ) {
            return Ok((found, last));
        } else {
            return Err(job.objects.malformed());
        }
    }
    Err(PdfError::unended(job.objects.operation()))
}

/// The appearance of `annotation` of `kind` put at `places`, its new entries, on a page displayed
/// through `matrix`; null where it has none or none is drawn here, none where it cannot be read
/// (12.5.5).
///
/// # Errors
///
/// As [`read`].
fn look(
    job: &Job<'_>,
    (annotation, kind): (&Object, AnnotationKind),
    places: &[(Vec<u8>, Object)],
    matrix: &Affine,
) -> Result<Option<Object>, PdfError> {
    let Some(old) = read(job, annotation, b"AP")? else {
        return Ok(None);
    };
    let Some(normal) = read(job, &old, b"N")? else {
        return Ok(None);
    };
    if !annotations::drawn(kind) || !matches!(normal, Object::Dictionary(_) | Object::Stream(..)) {
        return Ok(Some(Object::Null));
    }
    // Read here, so charged.
    let mut entries = places.to_vec();
    for key in [b"C".as_slice(), b"CA"] {
        let Some(value) = read(job, annotation, key)? else {
            return Ok(None);
        };
        entries.push((key.to_vec(), value));
    }
    let shown = Object::Dictionary(entries);
    let made = annotations::drawing(job.objects, &job.overlay, &shown, kind, matrix);
    let Some(stream) = tolerated(job.objects, made.map(Some), None)? else {
        return Ok(None);
    };
    job.spend(stream.held_as(OBJECT_COUNTED, 0).saturating_mul(DRAWN_WORK))?;
    Ok(Some(stream))
}

/// The numbers of the array `value` in fixed point; none when it is not an array of numbers.
fn numbers(value: &Object) -> Option<Vec<i128>> {
    let Object::Array(ref items) = *value else {
        return None;
    };
    items.iter().map(units).collect()
}

/// The convex polygon around the points `quad`; none where a coordinate overflows.
fn polygon(quad: &[i128; 8]) -> Option<Vec<Point>> {
    let fixed = |units: i128| {
        let bits = quotient(units.checked_mul(1_i128 << 32_u32)?, SCALE)?;
        Some(Fixed::from_bits(saturated(bits)))
    };
    let points = quad.as_chunks::<2>().0.iter().map(|&[across, down]| {
        Some(Point {
            across: fixed(across)?,
            down: fixed(down)?,
        })
    });
    points.collect::<Option<_>>().map(hull)
}

/// The value of `key` of `object`, followed through references; null when missing, none where it
/// cannot be read.
///
/// An array's items are followed too, one reached that is not a number becoming null.
///
/// # Errors
///
/// As [`ended`].
fn read(job: &Job<'_>, object: &Object, key: &[u8]) -> Result<Option<Object>, PdfError> {
    let value = object.get(key).unwrap_or(Object::Null);
    let Some((mut found, _)) = ended(job, value, &Seen::new())? else {
        return Ok(None);
    };
    if let Object::Array(ref mut items) = found {
        for item in items {
            if let Object::Reference(_) = *item {
                let Some((reached, _)) = ended(job, item.clone(), &Seen::new())? else {
                    return Ok(None);
                };
                *item = units(&reached).map_or(Object::Null, |_number| reached);
            }
        }
    }
    Ok(Some(found))
}

/// Lists on the page `id`, `page`, the array `own` of `seen` as moved, a new object from the second page on; nothing
/// where none of its annotations moved.
///
/// # Errors
///
/// As [`Job::spend`], [`Stage::add`] and [`Stage::set`].
fn shared(
    job: &Job<'_>,
    (id, mut page): (ObjectId, Object),
    own: ObjectId,
    (stage, seen): (&mut Stage, &mut Seen),
) -> Result<(), PdfError> {
    let known = seen.get(&key(own)).copied().flatten();
    let Some(last) = known.filter(|&found| found != own) else {
        return Ok(());
    };
    let first = stage.look(job, last)?;
    let array = if let Some(moved) = first.get(b"Annots") {
        job.spend(data::size(&moved).saturating_mul(BYTE_WORK))?;
        job.spend(data::size(&first))?;
        let mut dictionary = first.into_owned();
        let added = stage.add(job, moved)?;
        dictionary.set(b"Annots", Some(Object::Reference(added)));
        stage.set(job, last, dictionary)?;
        let _page: Option<Option<ObjectId>> = seen.insert(key(own), Some(added));
        added
    } else {
        last
    };
    page.set(b"Annots", Some(Object::Reference(array)));
    stage.set(job, id, page)
}

/// The map to displayed points and the box there of what `placed` shows on the page of `view`, that
/// of the glyph it shows again being `corners`; none for an operator or font not known.
fn shown(
    view: &View<'_>,
    request: &Request,
    placed: &Placed,
    corners: [Fixed; 4],
) -> Option<(Matrix, [Fixed; 4])> {
    let show = view.origins.shows.get(placed.show)?;
    let [_, bottom, _, top] = corners;
    let [descent, ascent] = match placed.mark.font {
        None => [bottom, top],
        Some(index) => request.fonts.get(index)?.reach().map(|units| {
            let thousandths = Fixed::from_bits(saturated(units.saturating_mul(1_i128 << 16_u32)));
            thousandths.over(THOUSAND).unwrap_or_default()
        }),
    };
    let settings = Settings {
        size: placed.factor.size(show.settings.size),
        ..show.settings.clone()
    };
    let [aa, bb, cc, dd, _, _] = show.text.terms;
    let text = Matrix {
        terms: [aa, bb, cc, dd, placed.place.across, placed.place.down],
    };
    let shape = scaled(&settings, [Fixed::default(); 2])
        .then(&text)
        .then(&show.matrix);
    let wide = placed.mark.advance.over(placed.mark.divisor);
    let end = wide.unwrap_or_default();
    Some((shape, [Fixed::default(), descent, end, ascent]))
}

/// The map from displayed points to how far they are along the lines of `paragraph` of `view` and
/// across them, downwards.
fn turned(view: &View<'_>, paragraph: usize) -> Matrix {
    let first = view.lines(paragraph).first();
    first.map_or_else(Matrix::identity, |line| {
        let (along, across) = (line.direction, math::turned(line.direction));
        let none = Fixed::default();
        Matrix {
            terms: [
                along.across,
                across.across,
                along.down,
                across.down,
                none,
                none,
            ],
        }
    })
}
