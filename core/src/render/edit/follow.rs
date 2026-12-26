//! Keeps links, text markup and redaction marks on the characters an edit moves
//! (ISO 32000-2:2020, 12.5.6.5, 12.5.6.10, 12.5.6.23).

use alloc::collections::BTreeMap;
use core::mem::replace;

use crate::annotations::{
    AnnotationKind, appearances, array, bounds, drawing, kind_of, numbers, transformed,
};
use crate::objects::ObjectId;
use crate::overlay::Object;
use crate::page::display::{Affine, SCALE, display};
use crate::render::data::wide;
use crate::render::edit::change::{Change, Style};
use crate::render::edit::plan::{Placed, Plan};
use crate::render::edit::request::Request;
use crate::render::edit::view::View;
use crate::render::fixed::{Fixed, quotient};
use crate::render::geometry::{Matrix, Point};
use crate::render::grouping::{push, sort, union};
use crate::render::job::{Job, RESOLVE_WORK};
use crate::render::redact::marks::{cross, extent, hull};
use crate::render::rewrite::stage::Stage;
use crate::render::text::scaled;
use crate::store::{Held, work_limit};
use crate::{ErrorCode, PdfError};

/// Work of a character tried against a quadrilateral.
const CHARACTER_WORK: u64 = 4;

/// Work of a box joined to its line's.
const JOIN_WORK: u64 = 16;

/// About the bytes held for an object of a [`Memo`].
const MEMO_BYTES: u64 = 512;

/// Work of an object looked up in a [`Memo`].
const MEMO_WORK: u64 = 64;

/// About the bytes held for a number of an annotation's quadrilaterals.
const NUMBER_BYTES: u64 = 256;

/// Work of a number of an annotation's quadrilaterals read; writing it takes twice that.
const NUMBER_WORK: u64 = 64;

/// What writing a place rounds off is less than a box's height over 2 to this.
const ROUNDED: u32 = 16;

/// About the bytes held for the lines of a character's quadrilateral and annotation.
const SPOT_BYTES: u64 = 192;

/// A glyph shown anew, the number of its line and how.
type Again<'plan> = (usize, usize, &'plan Placed);

/// A character of the page.
struct Character {
    /// The center of its box, as it was.
    center: Point,
    /// Whether its paragraph is edited.
    edited: bool,
    /// Where it is now, in [`Text::spots`], first and past the last.
    spots: [usize; 2],
    /// Its box, as [`Spot::area`], as it was.
    was: [Fixed; 4],
}

/// What was read of annotations' entries.
struct Known {
    /// Kinds, by `Subtype`.
    kinds: Memo<Option<AnnotationKind>>,
    /// `QuadPoints` of redaction marks.
    marks: Memo<Quads>,
    /// Those of others.
    others: Memo<Quads>,
    /// `Rect`.
    rects: Memo<Option<[i128; 4]>>,
    /// `AP`, `C`, `CA` and the elements of arrays.
    values: Memo<Option<Object>>,
}

/// The line numbered so of a paragraph; of a character in none, [`usize::MAX`] and its glyph.
type Line = (usize, usize);

/// What objects gave, so that one many references lead to is read once.
struct Memo<T> {
    /// It, by number and generation.
    found: BTreeMap<(u32, u16), T>,
    /// The memory it takes.
    held: Held,
}

impl<T: Clone + Default> Memo<T> {
    /// One that takes its memory from `held`'s budget.
    ///
    /// # Errors
    ///
    /// As [`Held::hold`].
    fn new(job: &Job<'_>, held: &Held) -> Result<Self, PdfError> {
        Ok(Self {
            found: BTreeMap::new(),
            held: held.hold(0, job.objects.operation())?,
        })
    }

    /// What `read` gives of `value`, followed through references, and the last of them; the default
    /// where it is damaged.
    ///
    /// # Errors
    ///
    /// As [`readable`], [`Held::take`] and [`Job::spend`].
    fn read<F>(&mut self, job: &Job<'_>, value: Object, read: F) -> Result<T, PdfError>
    where
        F: FnOnce(Object, Option<ObjectId>) -> Result<T, PdfError>,
    {
        let (mut at, mut links) = (value, Vec::new());
        let found = loop {
            let Object::Reference(id) = at else {
                break readable(read(at, links.last().copied()))?.unwrap_or_default();
            };
            let key = (id.number, id.generation);
            job.spend(MEMO_WORK)?;
            if let Some(known) = self.found.get(&key) {
                break known.clone();
            }
            job.spend(RESOLVE_WORK)?;
            self.held.take(MEMO_BYTES, job.objects.operation())?;
            // Met again, the references do not end.
            let _new: Option<T> = self.found.insert(key, T::default());
            links.push(id);
            let Some(next) = readable(job.overlay.resolve(job.objects, id))? else {
                break T::default();
            };
            at = next;
        };
        for id in links {
            let _default: Option<T> = self.found.insert((id.number, id.generation), found.clone());
        }
        Ok(found)
    }
}

impl Memo<Option<Object>> {
    /// `value`, an array's elements direct; null for an array not of numbers, none where one is
    /// damaged.
    ///
    /// # Errors
    ///
    /// As [`Self::read`].
    fn elements(&mut self, job: &Job<'_>, value: Object) -> Result<Option<Object>, PdfError> {
        let Object::Array(mut items) = value else {
            return Ok(Some(value));
        };
        for item in &mut items {
            let Some(found) = self.small(job, replace(item, Object::Null))? else {
                return Ok(None);
            };
            if !matches!(found, Object::Integer(_) | Object::Real(_)) {
                return Ok(Some(Object::Null));
            }
            *item = found;
        }
        Ok(Some(Object::Array(items)))
    }

    /// `value`, followed through references; a boolean for one larger than any of use, none where
    /// it is damaged.
    ///
    /// # Errors
    ///
    /// As [`Self::read`].
    fn small(&mut self, job: &Job<'_>, value: Object) -> Result<Option<Object>, PdfError> {
        self.read(job, value, |own, _object| {
            let large = own.held() > MEMO_BYTES;
            Ok(Some(if large { Object::Boolean(true) } else { own }))
        })
    }
}

/// What becomes of an annotation's `QuadPoints`.
#[derive(Clone, Default)]
enum Quads {
    /// It has none.
    Bare,
    /// They are these, in the box after them.
    Moved(Object, [i128; 4]),
    /// They stay.
    #[default]
    Stay,
}

/// Where a character is now.
struct Spot {
    /// Its box along and across its line: start, top, end and bottom.
    area: [Fixed; 4],
    /// Its line.
    line: Line,
    /// Whether it was elsewhere.
    moved: bool,
}

/// The page's text.
struct Text<'page> {
    /// Its characters, from left to right.
    characters: Vec<Character>,
    /// The work left at which following it ends.
    floor: u64,
    /// The places of those kept.
    spots: Vec<Spot>,
    /// What the page showed.
    view: &'page View<'page>,
}

impl Text<'_> {
    /// Adds the character `index`, of `line`, as `plan` leaves it; `again` are those shown anew, by
    /// glyph.
    ///
    /// # Errors
    ///
    /// As [`push`].
    fn add(
        &mut self,
        job: &Job<'_>,
        (index, line, edited): (usize, Line, bool),
        (plan, again, request): (&Plan, &[Again<'_>], &Request),
        held: &mut Held,
    ) -> Result<(), PdfError> {
        job.spend(CHARACTER_WORK)?;
        let view = self.view;
        let Some(glyph) = view.glyphs.get(index) else {
            return Ok(());
        };
        let axes = view.along(line.0);
        let was = glyph.shape.then(&axes).extent(glyph.corners);
        let start = self.spots.len();
        if plan.gone.binary_search(&index).is_err() {
            let spot = Spot {
                area: was,
                line,
                moved: false,
            };
            push(job, held, &mut self.spots, spot)?;
        }
        let from = again.partition_point(|entry| entry.0 < index);
        let own = again.get(from..).unwrap_or_default().iter();
        for &(_, number, placed) in own.take_while(|entry| entry.0 == index) {
            job.spend(1)?;
            let Some((shape, corners)) = boxed(view, request, (index, placed)) else {
                continue;
            };
            let area = shape.then(&axes).extent(corners);
            let near = was[3].minus(was[1]).bits() >> ROUNDED;
            let moved = area
                .iter()
                .zip(was)
                .any(|(now, old)| now.minus(old).bits().saturating_abs() > near);
            let spot = Spot {
                area,
                line: (line.0, number),
                moved,
            };
            push(job, held, &mut self.spots, spot)?;
        }
        let [left, top, right, bottom] = glyph.extent;
        let middle = |low: Fixed, high: Fixed| Fixed::from_bits(low.bits().midpoint(high.bits()));
        let character = Character {
            center: Point {
                across: middle(left, right),
                down: middle(top, bottom),
            },
            edited,
            spots: [start, self.spots.len()],
            was,
        };
        push(job, held, &mut self.characters, character)
    }

    /// Whether one of the characters whose centers `quad` holds moved or went, if it holds one of
    /// a paragraph edited; joins to `lines` the boxes of those kept, or where `cut` the parts of
    /// them it held.
    ///
    /// # Errors
    ///
    /// As [`Self::spend`].
    fn covered(
        &self,
        job: &Job<'_>,
        (quad, cut): (&[Point], bool),
        lines: &mut BTreeMap<Line, [Fixed; 4]>,
    ) -> Result<Option<bool>, PdfError> {
        self.spend(job, NUMBER_WORK)?;
        let area = hull(quad.to_vec());
        let Some([left, _, right, _]) = extent(&area).filter(|_box| area.len() > 2) else {
            return Ok(None);
        };
        let first = self
            .characters
            .partition_point(|own| own.center.across < left);
        let (mut edited, mut changed, mut found) = (false, false, BTreeMap::new());
        for own in self.characters.get(first..).unwrap_or_default() {
            self.spend(job, CHARACTER_WORK)?;
            if own.center.across > right {
                break;
            }
            let mut sides = area.iter().zip(area.iter().skip(1).chain(area.first()));
            if !sides.all(|(start, end)| cross(*start, *end, own.center) >= 0) {
                continue;
            }
            edited |= own.edited;
            let [start, past] = own.spots;
            let spots = self.spots.get(start..past).unwrap_or_default();
            changed |= spots.is_empty();
            for spot in spots {
                changed |= spot.moved;
                let kept = if cut {
                    self.spend(job, NUMBER_WORK)?;
                    let along = self.view.along(spot.line.0);
                    carried(&area, &along, (own.was, spot.area))
                } else {
                    spot.area
                };
                self.joined(job, &mut found, (spot.line, kept))?;
            }
        }
        if !edited {
            return Ok(None);
        }
        for joined in found {
            self.joined(job, lines, joined)?;
        }
        Ok(Some(changed))
    }

    /// `annotation`, on a page displayed through `matrix`, on its characters kept, its new
    /// quadrilaterals and appearance in `stage`; none where it stays as it was.
    ///
    /// # Errors
    ///
    /// As [`Memo::read`], [`numbers`], [`drawing`], [`Stage::add`] and [`Self::spend`].
    fn followed(
        &self,
        job: &Job<'_>,
        (mut annotation, matrix): (Object, &Affine),
        (known, stage, held): (&mut Known, &mut Stage, &Held),
    ) -> Result<Option<Object>, PdfError> {
        let (objects, overlay) = (job.objects, &*job.overlay);
        let entry = |key: &[u8]| annotation.get(key).unwrap_or(Object::Null);
        let named = known.kinds.read(job, entry(b"Subtype"), |value, _object| {
            let alone = Object::Dictionary(vec![(b"Subtype".to_vec(), value)]);
            kind_of(objects, overlay, &alone).map(Some)
        })?;
        let Some(
            kind @ (AnnotationKind::Highlight
            | AnnotationKind::Link
            | AnnotationKind::Redact
            | AnnotationKind::Squiggly
            | AnnotationKind::Strikeout
            | AnnotationKind::Underline),
        ) = named
        else {
            return Ok(None);
        };
        let corners = known.rects.read(job, entry(b"Rect"), |value, _object| {
            let found = self.numbers(job, value, (&mut known.values, held))?;
            Ok(found.and_then(|(sides, _paid)| <[i128; 4]>::try_from(sides).ok()))
        })?;
        let Some([x0, y0, x1, y1]) = corners else {
            return Ok(None);
        };
        // A mark takes no more of a character than it did, which a neighbor may reach into.
        let cut = kind == AnnotationKind::Redact;
        let marks = !cut && kind != AnnotationKind::Link;
        let shared = if cut {
            &mut known.marks
        } else {
            &mut known.others
        };
        let listed = shared.read(job, entry(b"QuadPoints"), |value, object| {
            if matches!(value, Object::Null) {
                return Ok(Quads::Bare);
            }
            let Some((old, _paid)) = self.numbers(job, value, (&mut known.values, held))? else {
                return Ok(Quads::Stay);
            };
            let Some(made) = self.moved(job, (&old, cut), matrix)? else {
                return Ok(Quads::Stay);
            };
            let mut quads = array(&made);
            if object.is_some() {
                quads = Object::Reference(stage.add(job, quads)?);
            }
            Ok(Quads::Moved(quads, bounds(&made)))
        })?;
        let (quads, rect) = match listed {
            Quads::Bare => {
                let old = [x0, y1, x1, y1, x0, y0, x1, y0];
                let Some(made) = self.moved(job, (&old, cut), matrix)? else {
                    return Ok(None);
                };
                let around = bounds(&made);
                let [left, low, right, high] = around;
                let whole = made.as_chunks::<2>().0.iter().all(|&[across, up]| {
                    (across == left || across == right) && (up == low || up == high)
                });
                // Applied, a mark takes all its Rect touches where it has no QuadPoints.
                ((marks || cut && !whole).then(|| array(&made)), around)
            }
            Quads::Moved(found, around) => (Some(found), around),
            Quads::Stay => return Ok(None),
        };
        annotation.set(b"Rect", Some(array(&rect)));
        if quads.is_some() {
            annotation.set(b"QuadPoints", quads);
        }
        if marks {
            let own = |key: &[u8]| annotation.get(key).unwrap_or(Object::Null);
            let Some(before) = known.values.small(job, own(b"AP"))? else {
                return Ok(None);
            };
            if matches!(before, Object::Null) {
                return Ok(Some(annotation));
            }
            let mut shown = annotation.clone();
            for key in [b"C".as_slice(), b"CA"] {
                let Some(value) = known.values.small(job, own(key))? else {
                    return Ok(None);
                };
                let Some(found) = known.values.elements(job, value)? else {
                    return Ok(None);
                };
                shown.set(key, Some(found));
            }
            if let Some(Object::Reference(id)) = shown.get(b"QuadPoints") {
                shown.set(b"QuadPoints", Some(stage.get(job, id)?));
            }
            if let Some(Object::Array(ref items)) = shown.get(b"QuadPoints") {
                self.spend(job, wide(items.len()).saturating_mul(NUMBER_WORK << 1_u32))?;
            }
            let look = drawing(objects, overlay, &shown, kind, matrix)?;
            annotation.set(b"AP", Some(appearances(stage.add(job, look)?)));
            annotation.set(b"AS", None);
        }
        Ok(Some(annotation))
    }

    /// Joins the box `area` to that of `line` in `lines`.
    ///
    /// # Errors
    ///
    /// As [`Self::spend`].
    fn joined(
        &self,
        job: &Job<'_>,
        lines: &mut BTreeMap<Line, [Fixed; 4]>,
        (line, area): (Line, [Fixed; 4]),
    ) -> Result<(), PdfError> {
        self.spend(job, JOIN_WORK)?;
        let _box = lines
            .entry(line)
            .and_modify(|held| *held = union(*held, area))
            .or_insert(area);
        Ok(())
    }

    /// The numbers, x and y by turns, of the quadrilaterals `old`, on a page displayed through
    /// `matrix`, as they follow their characters, for a redaction mark where `cut`; none where they
    /// stay.
    ///
    /// # Errors
    ///
    /// As [`Self::spend`].
    fn moved(
        &self,
        job: &Job<'_>,
        (old, cut): (&[i128], bool),
        matrix: &Affine,
    ) -> Result<Option<Vec<i128>>, PdfError> {
        let (quads, &[]) = old.as_chunks::<8>() else {
            return Ok(None);
        };
        let Some(shown) = transformed(matrix, old, true) else {
            return Ok(None);
        };
        let mut lines = BTreeMap::new();
        let (mut staying, mut changed) = (Vec::new(), false);
        for (quad, given) in shown.as_chunks::<8>().0.iter().zip(quads) {
            // Past what text can have, it is damaged.
            let Some(points) = points(quad) else {
                return Ok(None);
            };
            match self.covered(job, (&points, cut), &mut lines)? {
                Some(found) => changed |= found,
                None => staying.extend(given),
            }
        }
        if !changed || lines.is_empty() {
            return Ok(None);
        }
        let mut placed = Vec::new();
        for (&(paragraph, _), area) in &lines {
            let [left, upper, right, lower] = *area;
            // So that what rounding adds meets no character beside a mark.
            let less = if cut {
                Fixed::from_bits(lower.minus(upper).bits() >> ROUNDED)
            } else {
                Fixed::default()
            };
            let (start, top) = (left.plus(less), upper.plus(less));
            let (end, bottom) = (right.minus(less), lower.minus(less));
            let [aa, bb, cc, dd, ee, ff] = self.view.along(paragraph).terms;
            // The inverse of a turn.
            let back = Matrix {
                terms: [aa, cc, bb, dd, ee, ff],
            };
            for (across, down) in [(start, top), (end, top), (start, bottom), (end, bottom)] {
                let point = back.apply(Point { across, down });
                placed.extend([point.across, point.down].map(units));
            }
        }
        let Some(mut made) = transformed(matrix, &placed, false) else {
            return Ok(None);
        };
        made.append(&mut staying);
        self.spend(job, wide(made.len()).saturating_mul(NUMBER_WORK << 1_u32))?;
        Ok(Some(made))
    }

    /// The page's text as `plan` leaves it where `change` is of it, held in `held`.
    ///
    /// # Errors
    ///
    /// As [`push`] and [`sort`].
    fn new<'page>(
        job: &Job<'_>,
        view: &'page View<'page>,
        (change, plan, request): (&Change<'_>, &Plan, &Request),
        held: &mut Held,
    ) -> Result<Text<'page>, PdfError> {
        let floor = job.work.get().saturating_sub(work_limit(job.objects, 0));
        let mut again: Vec<Again<'_>> = Vec::new();
        for placed in &plan.placed {
            job.spend(1)?;
            if let Some((glyph, number)) = placed.kept {
                push(job, held, &mut again, (glyph, number, placed))?;
            }
        }
        sort(job, &mut again, |&(glyph, number, placed)| {
            (glyph, number, placed.turn)
        })?;
        let mut text = Text {
            characters: Vec::new(),
            floor,
            spots: Vec::new(),
            view,
        };
        let left = (plan, again.as_slice(), request);
        let mut alone = Vec::new();
        held.reserve(&mut alone, view.glyphs.len(), job.objects.operation())?;
        alone.resize(view.glyphs.len(), true);
        for paragraph in 0..view.groups.paragraphs.len() {
            job.spend(CHARACTER_WORK)?;
            let elements = &change.elements;
            let edited = elements
                .binary_search_by_key(&paragraph, |own| own.paragraph)
                .is_ok();
            let lines = view.lines(paragraph);
            let [first, past] = view.items(paragraph);
            for item in first..past {
                job.spend(1)?;
                let Some(style) = Style::of(view, lines, item) else {
                    continue;
                };
                if let Some(slot) = alone.get_mut(style.glyph) {
                    *slot = false;
                }
                let own = (style.glyph, (paragraph, style.line), edited);
                text.add(job, own, left, held)?;
            }
        }
        // Blanks of no line.
        for (glyph, _) in alone.iter().enumerate().filter(|entry| *entry.1) {
            text.add(job, (glyph, (usize::MAX, glyph), false), left, held)?;
        }
        held.take(
            wide(text.spots.len()).saturating_mul(SPOT_BYTES),
            job.objects.operation(),
        )?;
        sort(job, &mut text.characters, |own| {
            (own.center.across, own.center.down, own.spots)
        })?;
        Ok(text)
    }

    /// The numbers of the array `value` in fixed point, and the memory they take; none when it is
    /// not an array of numbers.
    ///
    /// # Errors
    ///
    /// As [`Memo::elements`], [`numbers`], [`Held::hold`] and [`Self::spend`].
    fn numbers(
        &self,
        job: &Job<'_>,
        value: Object,
        (values, held): (&mut Memo<Option<Object>>, &Held),
    ) -> Result<Option<(Vec<i128>, Held)>, PdfError> {
        let Object::Array(ref items) = value else {
            return Ok(None);
        };
        let count = wide(items.len());
        self.spend(job, count.saturating_mul(NUMBER_WORK))?;
        let paid = held.hold(count.saturating_mul(NUMBER_BYTES), job.objects.operation())?;
        let direct = values.elements(job, value)?;
        let found = numbers(job.objects, &job.overlay, direct)?;
        Ok(found.map(|sides| (sides, paid)))
    }

    /// Takes `units` of work, of what following the text may take: what reading a page may.
    ///
    /// # Errors
    ///
    /// As [`Job::spend`], and [`ErrorCode::LimitExceeded`] past that.
    fn spend(&self, job: &Job<'_>, units: u64) -> Result<(), PdfError> {
        job.spend(units)?;
        if job.work.get() < self.floor {
            return Err(job.limit());
        }
        Ok(())
    }
}

/// The map from glyph space to displayed points of `glyph` as `placed` shows it, and its box there.
fn boxed(
    view: &View<'_>,
    request: &Request,
    (glyph, placed): (usize, &Placed),
) -> Option<(Matrix, [Fixed; 4])> {
    let (origin, show) = view.origin(glyph)?;
    let mut settings = show.settings.clone();
    settings.size = placed.factor.size(settings.size);
    let (offset, corners) = if let Some(index) = placed.mark.font {
        let [descent, ascent] = request.fonts.get(index)?.extent();
        let advance = placed.mark.advance.over(placed.mark.divisor)?;
        let none = Fixed::default();
        ([none; 2], [none, descent, advance, ascent])
    } else {
        (origin.code.origin, view.glyphs.get(glyph)?.corners)
    };
    let mut text = show.text;
    [text.terms[4], text.terms[5]] = [placed.place.across, placed.place.down];
    let shape = scaled(&settings, offset).then(&text).then(&show.matrix);
    Some((shape, corners))
}

/// Of the box `now` of a character, the part that lies in it as what of its box `was` the polygon
/// `mark` held did, both `along` its line.
fn carried(mark: &[Point], along: &Matrix, (was, now): ([Fixed; 4], [Fixed; 4])) -> [Fixed; 4] {
    let turned: Vec<Point> = mark.iter().map(|point| along.apply(*point)).collect();
    let Some([start, top, end, bottom]) = extent(&turned) else {
        return now;
    };
    let ([left, upper, right, lower], [first, high, last, low]) = (was, now);
    let part = |value: Fixed, (from, to): (Fixed, Fixed), (onto, past): (Fixed, Fixed)| {
        let share = value.max(from).min(to).minus(from).over(to.minus(from));
        share.map(|found| onto.plus(found.times(past.minus(onto))))
    };
    let across = |value: Fixed| part(value, (left, right), (first, last));
    let down = |value: Fixed| part(value, (upper, lower), (high, low));
    [
        across(start).unwrap_or(first),
        down(top).unwrap_or(high),
        across(end).unwrap_or(last),
        down(bottom).unwrap_or(low),
    ]
}

/// Has the links, text markup and redaction marks of the page `id` follow its text, changed as
/// `edit` says, in `stage`.
///
/// Each that covers a character kept, where one it covers moved or went, gets a quadrilateral for
/// each line those kept are on; one that cannot be read stays as it was.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Malformed`] for a damaged page, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
pub(super) fn follow(
    job: &Job<'_>,
    view: &View<'_>,
    edit: (&Change<'_>, &Plan, &Request),
    (id, stage, held): (ObjectId, &mut Stage, &Held),
) -> Result<(), PdfError> {
    let (objects, overlay) = (job.objects, &*job.overlay);
    let mut page = stage.get(job, id)?;
    let Some(Object::Array(mut items)) = readable(overlay.entry(objects, &page, b"Annots"))? else {
        return Ok(());
    };
    let matrix = display(objects, overlay, &page)?.matrix;
    let mut own = held.hold(0, job.objects.operation())?;
    let text = Text::new(job, view, edit, &mut own)?;
    let mut known = Known {
        kinds: Memo::new(job, held)?,
        marks: Memo::new(job, held)?,
        others: Memo::new(job, held)?,
        rects: Memo::new(job, held)?,
        values: Memo::new(job, held)?,
    };
    let (mut done, mut direct) = (Memo::new(job, held)?, false);
    for item in &mut items {
        text.spend(job, MEMO_WORK)?;
        let mut written = None;
        // One listed again is followed already.
        let _done: bool = done.read(job, item.clone(), |value, object| {
            if !matches!(value, Object::Dictionary(_)) {
                return Ok(true);
            }
            let found = text.followed(job, (value, &matrix), (&mut known, &mut *stage, &own))?;
            match (object, found) {
                (Some(place), Some(annotation)) => stage.set(job, place, annotation)?,
                (None, Some(annotation)) => written = Some(annotation),
                (_, None) => {}
            }
            Ok(true)
        })?;
        if let Some(annotation) = written {
            *item = annotation;
            direct = true;
        }
    }
    if direct {
        page.set(b"Annots", Some(Object::Array(items)));
        stage.set(job, id, page)?;
    }
    Ok(())
}

/// The points `quad`, x and y by turns, holds; none for one out of range.
fn points(quad: &[i128; 8]) -> Option<Vec<Point>> {
    let fixed = |value: i128| {
        let bits = quotient(value.checked_mul(1_i128 << 32_u32)?, SCALE)?;
        i64::try_from(bits).ok().map(Fixed::from_bits)
    };
    let pairs = quad.as_chunks::<2>().0.iter();
    pairs
        .map(|&[across, down]| {
            Some(Point {
                across: fixed(across)?,
                down: fixed(down)?,
            })
        })
        .collect()
}

/// What `found` read; none where it is damaged.
///
/// # Errors
///
/// `found`'s, but [`ErrorCode::Malformed`], [`ErrorCode::Unsupported`] and that of references that do not end.
fn readable<T>(found: Result<T, PdfError>) -> Result<Option<T>, PdfError> {
    match found {
        Ok(value) => Ok(Some(value)),
        Err(error)
            if matches!(error.code(), ErrorCode::Malformed | ErrorCode::Unsupported)
                || error.is_unended() =>
        {
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

/// `value` in units of [`SCALE`].
fn units(value: Fixed) -> i128 {
    let scaled = i128::from(value.bits()).saturating_mul(SCALE);
    quotient(scaled, 1_i128 << 32_u32).unwrap_or_default()
}
