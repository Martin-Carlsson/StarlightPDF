//! Characters grouped into words, lines, paragraphs and columns, in reading order.

use core::cmp::Reverse;

use crate::extract::{Block, BlockUnit};
use crate::render::bidi::{self, Class, Reading};
use crate::render::characters::real;
use crate::render::fixed::Fixed;
use crate::render::geometry::{Matrix, Point};
use crate::render::job::Job;
use crate::render::math;
use crate::store::Held;
use crate::{ErrorCode, PdfError};

/// The deepest heading.
const DEEPEST: u8 = 6;

/// The direction of no turn.
const EAST: Point = Point {
    across: Fixed::from_i64(1),
    down: Fixed::from_i64(0),
};

/// A whole turn, in quarters.
const FULL: Fixed = Fixed::from_i64(4);

/// Two sizes are the same where they differ by at most the larger over 2 to this.
const SIZE_SHIFT: u32 = 10;

/// The most a direction differs from the least in the same direction, in quarter turns.
const TURN: Fixed = Fixed::from_bits(1_i64 << 22_u32);

/// Paragraphs one below another.
#[derive(Clone, Copy)]
struct Column {
    /// Left, top, right and bottom.
    bounds: [Fixed; 4],
    /// Its place in reading order; [`usize::MAX`] before it has one.
    rank: usize,
}

/// Where a character stands in the text of its line.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum Edge {
    /// It starts the line.
    Line,
    /// It continues a word.
    Within,
    /// It starts a word after the line's first.
    Word,
}

/// A character as shown.
pub(crate) struct Glyph {
    /// Its box in glyph space: left, bottom, right and top.
    pub corners: [Fixed; 4],
    /// Its box as displayed: left, top, right and bottom.
    pub extent: [Fixed; 4],
    /// From glyph space to displayed points.
    pub shape: Matrix,
    /// The text.
    pub text: String,
}

/// Characters grouped into blocks.
struct Grouped {
    /// The directions.
    frames: Vec<Point>,
    /// The lines.
    lines: Vec<Line>,
    /// The characters by line, those of words in the order read.
    placed: Vec<Placed>,
    /// The blocks' words in order.
    sequence: Vec<usize>,
    /// The blocks.
    spans: Vec<Span>,
    /// The words.
    words: Vec<Word>,
}

impl Grouped {
    /// The glyphs of `word`, in order.
    fn glyphs(&self, word: Word) -> impl Iterator<Item = usize> {
        let [first, past] = word.glyphs;
        let items = self.placed.get(first..past).unwrap_or_default();
        items.iter().map(|item| item.glyph)
    }

    /// The words of the block at `position`.
    fn members(&self, position: usize) -> &[usize] {
        let past = self
            .spans
            .get(position.saturating_add(1))
            .map_or(self.sequence.len(), |next| next.first);
        let first = self.spans.get(position).map_or(past, |span| span.first);
        self.sequence.get(first..past).unwrap_or_default()
    }
}

/// The paragraphs [`blocks`] gives, by line and character, in reading order.
#[derive(Default)]
pub(crate) struct Groups {
    /// The white-space characters of the lines, line by line.
    pub blanks: Vec<Member>,
    /// The paragraphs' text; the spaces between two lines, or before the first or after the last, lie
    /// beside their items.
    pub items: Vec<Item>,
    /// The places in `items` of what a line shows at a level above 0, in order, and that level (UAX #9).
    pub levels: Vec<(usize, u8)>,
    /// The lines.
    pub lines: Vec<LineGroup>,
    /// The paragraphs' lines, first and past the last.
    pub paragraphs: Vec<[usize; 2]>,
}

/// What a paragraph's text is made of.
#[derive(Clone, Copy)]
pub(crate) enum Item {
    /// A character that is no white space.
    Character(Member),
    /// U+0020, and the blank it is; none where a gap or the end of a line stands for it.
    Space(Option<usize>),
}

/// Words along one baseline.
#[derive(Clone, Copy)]
struct Line {
    /// Least and most along its direction.
    along: [Fixed; 2],
    /// Across its direction, downwards.
    baseline: Fixed,
    /// Left, top, right and bottom.
    bounds: [Fixed; 4],
    /// Its direction.
    class: usize,
    /// Its paragraph.
    paragraph: usize,
    /// Its characters' most common size.
    size: Fixed,
    /// Its words, first and past the last.
    words: [usize; 2],
}

/// A line of [`Groups`].
#[derive(Clone, Copy)]
pub(crate) struct LineGroup {
    /// How far across `direction`, downwards, it lies from the origin of displayed space.
    pub baseline: Fixed,
    /// Its direction as displayed, one long.
    pub direction: Point,
    /// Its items, first and past the last.
    pub items: [usize; 2],
    /// The blanks before its first word, first and past the last.
    pub leading: [usize; 2],
    /// Its characters' most common font size as displayed.
    pub size: Fixed,
    /// The blanks after its last word, first and past the last.
    pub trailing: [usize; 2],
}

/// A character of [`Groups`].
#[derive(Clone, Copy)]
pub(crate) struct Member {
    /// Its glyph.
    pub glyph: usize,
    /// Its font size as displayed.
    pub size: Fixed,
}

/// Lines one below another.
#[derive(Clone, Copy)]
struct Paragraph {
    /// Left, top, right and bottom.
    bounds: [Fixed; 4],
    /// Its column.
    column: usize,
    /// Its lines' size.
    size: Fixed,
}

/// A character in the frame of its direction.
#[derive(Clone, Copy)]
struct Placed {
    /// Least and most across its direction, downwards.
    across: [Fixed; 2],
    /// Least and most along its direction.
    along: [Fixed; 2],
    /// Its origin across its direction.
    baseline: Fixed,
    /// Its direction.
    class: usize,
    /// Its glyph.
    glyph: usize,
    /// Its level and that of the gap before it (UAX #9).
    levels: [u8; 2],
    /// Its line.
    line: usize,
    /// Its font size as displayed.
    size: Fixed,
    /// Its text is all white space.
    space: bool,
    /// Its direction, in quarter turns.
    turn: Fixed,
}

/// A line being built.
#[derive(Clone, Copy)]
struct Run {
    /// The most along its direction.
    end: Fixed,
    /// Its last character.
    last: usize,
}

/// A block's words.
#[derive(Clone, Copy)]
struct Span {
    /// Where its words start in the sequence.
    first: usize,
    /// Its heading.
    heading: u8,
    /// Its column, paragraph or line; [`usize::MAX`] for a word.
    key: usize,
}

/// Characters of a line between spaces and gaps.
#[derive(Clone, Copy)]
struct Word {
    /// Least and most along its direction.
    along: [Fixed; 2],
    /// Left, top, right and bottom.
    bounds: [Fixed; 4],
    /// Its characters, first and past the last.
    glyphs: [usize; 2],
}

impl Word {
    /// Adds the character `item` with box `extent`, at `index`.
    fn add(&mut self, item: &Placed, extent: [Fixed; 4], index: usize) {
        let [start, end] = item.along;
        let [least, most] = self.along;
        self.along = [least.min(start), most.max(end)];
        self.bounds = union(self.bounds, extent);
        self.glyphs[1] = index.saturating_add(1);
    }

    /// The word of the character `item` with box `extent`, at `index`.
    const fn new(item: &Placed, extent: [Fixed; 4], index: usize) -> Self {
        Self {
            along: item.along,
            bounds: extent,
            glyphs: [index, index.saturating_add(1)],
        }
    }
}

/// Whether `one` lies above `other` and overlaps it horizontally.
fn above(one: &Column, other: &Column) -> bool {
    let [left, top, right, _] = one.bounds;
    let [other_left, other_top, other_right, _] = other.bounds;
    top < other_top && overlap([left, right], [other_left, other_right]) > Fixed::default()
}

/// The magnitude of `value`.
const fn absolute(value: Fixed) -> Fixed {
    Fixed::from_bits(value.bits().saturating_abs())
}

/// Adds the characters `placed` to `blanks`: where they are there, first and past the last.
///
/// # Errors
///
/// As [`blocks`].
fn blank(
    job: &Job<'_>,
    placed: &[Placed],
    blanks: &mut Vec<Member>,
    scratch: &mut Held,
) -> Result<[usize; 2], PdfError> {
    let first = blanks.len();
    spend(job, placed.len())?;
    scratch.reserve(blanks, placed.len(), job.objects.operation())?;
    blanks.extend(placed.iter().map(member));
    Ok([first, blanks.len()])
}

/// The blocks of `glyphs` in `unit`, in reading order, their bytes in `held`, what grouping holds
/// meanwhile in `scratch`.
///
/// Where `apart`, a paragraph's lines are apart by U+000A and each U+0009 to U+000D within them is
/// a space.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] past the work, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] or [`ErrorCode::StaleHandle`] as `Job::spend`.
pub(crate) fn blocks(
    job: &Job<'_>,
    glyphs: &[Glyph],
    (unit, apart): (BlockUnit, bool),
    (scratch, held): (&mut Held, &mut Held),
) -> Result<Vec<Block>, PdfError> {
    let found = grouped(job, glyphs, unit, scratch)?;
    let starts = apart.then_some(found.lines.as_slice());
    emitted(job, &found, glyphs, starts, held)
}

/// Adds `word`, where there is one, to `words`.
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`] where it does not fit.
fn close(
    job: &Job<'_>,
    held: &mut Held,
    words: &mut Vec<Word>,
    word: Option<Word>,
) -> Result<(), PdfError> {
    word.map_or(Ok(()), |done| push(job, held, words, done))
}

/// Joins `paragraphs` into columns: each joins the column of the nearest above it that it overlaps
/// horizontally, where they overlap by more than half the wider.
///
/// # Errors
///
/// As [`blocks`].
fn columns(
    job: &Job<'_>,
    paragraphs: &mut [Paragraph],
    scratch: &mut Held,
) -> Result<Vec<Column>, PdfError> {
    let mut order = indices(job, paragraphs.len(), scratch)?;
    sort(job, &mut order, |&index| {
        let bounds = paragraphs.get(index).map(|paragraph| paragraph.bounds);
        (bounds.map(|[left, top, ..]| (top, left)), index)
    })?;
    let mut columns: Vec<Column> = Vec::new();
    for (position, &index) in order.iter().enumerate() {
        let Some(&paragraph) = paragraphs.get(index) else {
            continue;
        };
        let [left, top, right, _] = paragraph.bounds;
        let mut joined = None;
        for &earlier in order.get(..position).unwrap_or_default().iter().rev() {
            job.spend(1)?;
            let Some(upper) = paragraphs.get(earlier) else {
                continue;
            };
            let [upper_left, upper_top, upper_right, _] = upper.bounds;
            let shared = overlap([upper_left, upper_right], [left, right]);
            if upper_top < top && shared > Fixed::default() {
                let wider = upper_right.minus(upper_left).max(right.minus(left));
                if shared.plus(shared) > wider {
                    joined = Some(upper.column);
                }
                break;
            }
        }
        let column = if let Some(found) = joined
            && let Some(column) = columns.get_mut(found)
        {
            column.bounds = union(column.bounds, paragraph.bounds);
            found
        } else {
            push(
                job,
                scratch,
                &mut columns,
                Column {
                    bounds: paragraph.bounds,
                    rank: usize::MAX,
                },
            )?;
            columns.len().saturating_sub(1)
        };
        if let Some(slot) = paragraphs.get_mut(index) {
            slot.column = column;
        }
    }
    Ok(columns)
}

/// The most common of `sizes`, each counted as the largest of those the same as their least; of
/// two as common, the larger. Sorts `sizes`.
///
/// # Errors
///
/// As [`Job::spend`].
fn common(job: &Job<'_>, sizes: &mut [Fixed]) -> Result<Fixed, PdfError> {
    sort(job, sizes, |&size| size)?;
    spend(job, sizes.len())?;
    let (mut best, mut most, mut count) = (Fixed::default(), 0_usize, 0_usize);
    // The least of the sizes counted with `count`.
    let mut head = None;
    for &size in &*sizes {
        if head.is_some_and(|least| same(least, size)) {
            count = count.saturating_add(1);
        } else {
            (head, count) = (Some(size), 1);
        }
        if count >= most {
            (best, most) = (size, count);
        }
    }
    Ok(best)
}

/// `glyphs` placed in the frame of their direction; directions within [`TURN`] of the least of one,
/// round the turn too, are one. The directions follow.
///
/// # Errors
///
/// As [`blocks`].
fn directed(
    job: &Job<'_>,
    glyphs: &[Glyph],
    scratch: &mut Held,
) -> Result<(Vec<Placed>, Vec<Point>), PdfError> {
    let mut placed = Vec::new();
    scratch.reserve(&mut placed, glyphs.len(), job.objects.operation())?;
    let none = Fixed::default();
    for (index, glyph) in glyphs.iter().enumerate() {
        job.spend(1)?;
        placed.push(Placed {
            across: [none; 2],
            along: [none; 2],
            baseline: none,
            class: 0,
            glyph: index,
            levels: [0; 2],
            line: 0,
            size: none,
            space: glyph.text.chars().all(char::is_whitespace),
            turn: turn(forward(glyph)),
        });
    }
    sort(job, &mut placed, |item| (item.turn, item.glyph))?;
    let mut frames = Vec::new();
    // The least turn of the direction.
    let mut head = None;
    for item in &mut placed {
        job.spend(1)?;
        if head.is_none_or(|least: Fixed| item.turn.minus(least) > TURN) {
            let frame = glyphs.get(item.glyph).map_or(EAST, forward);
            push(job, scratch, &mut frames, frame)?;
            head = Some(item.turn);
        }
        item.class = frames.len().saturating_sub(1);
    }
    if let (Some(first), Some(last)) = (placed.first(), placed.last())
        && last.class > 0
        && first.turn.plus(FULL).minus(last.turn) <= TURN
    {
        let merged = last.class;
        for item in placed.iter_mut().rev() {
            job.spend(1)?;
            if item.class != merged {
                break;
            }
            item.class = 0;
        }
        frames.truncate(merged);
    }
    for item in &mut placed {
        job.spend(1)?;
        if let Some(glyph) = glyphs.get(item.glyph) {
            located(item, glyph, frames.get(item.class).copied().unwrap_or(EAST));
        }
    }
    Ok((placed, frames))
}

/// The length of `point` along `axis`.
pub(crate) fn dot(point: Point, axis: Point) -> Fixed {
    point
        .across
        .times(axis.across)
        .plus(point.down.times(axis.down))
}

/// The blocks `found` of `glyphs`, their bytes in `held`; where `lines` are given, as [`blocks`]
/// does where `apart`.
///
/// # Errors
///
/// As [`blocks`].
fn emitted(
    job: &Job<'_>,
    found: &Grouped,
    glyphs: &[Glyph],
    lines: Option<&[Line]>,
    held: &mut Held,
) -> Result<Vec<Block>, PdfError> {
    let texts = |word: &Word| {
        found
            .glyphs(*word)
            .filter_map(|index| glyphs.get(index))
            .map(|glyph| glyph.text.as_str())
    };
    let words = &found.words;
    let operation = job.objects.operation();
    let mut made = Vec::new();
    held.reserve(&mut made, found.spans.len(), operation)?;
    for (position, span) in found.spans.iter().enumerate() {
        let members = found.members(position);
        let mut length = members.len().saturating_sub(1);
        let mut bounds = None;
        for word in members.iter().filter_map(|&index| words.get(index)) {
            for text in texts(word) {
                job.spend(1)?;
                length = length.saturating_add(text.len());
            }
            bounds = Some(bounds.map_or(word.bounds, |kept| union(kept, word.bounds)));
        }
        let Some([left, top, right, bottom]) = bounds else {
            continue;
        };
        held.take(u64::try_from(length).unwrap_or(u64::MAX), operation)?;
        let mut text = String::new();
        text.try_reserve_exact(length)
            .map_err(|_error| PdfError::new(ErrorCode::BudgetExceeded, operation))?;
        let more = text.capacity().saturating_sub(length);
        held.take(u64::try_from(more).unwrap_or(u64::MAX), operation)?;
        let present = members
            .iter()
            .filter_map(|&index| Some((index, words.get(index)?)));
        for (count, (index, word)) in present.enumerate() {
            if count > 0 {
                let starts = if let Some(all) = lines {
                    spend(job, halvings(all.len()))?;
                    all.binary_search_by_key(&index, |line| line.words[0])
                        .is_ok()
                } else {
                    false
                };
                text.push(if starts { '\n' } else { ' ' });
            }
            for part in texts(word) {
                job.spend(1)?;
                if lines.is_some() {
                    text.extend(part.chars().map(spaced));
                } else {
                    text.push_str(part);
                }
            }
        }
        made.push(Block {
            heading: span.heading,
            height: real(bottom.minus(top)),
            text,
            width: real(right.minus(left)),
            x: real(left),
            y: real(top),
        });
    }
    Ok(made)
}

/// Adds the space that the blanks after the last line of `made` show, if any, to its items.
///
/// # Errors
///
/// As [`push`].
fn ending(job: &Job<'_>, made: &mut Groups, scratch: &mut Held) -> Result<(), PdfError> {
    let trailing = made.lines.last().map_or([0; 2], |line| line.trailing);
    if trailing[0] == trailing[1] {
        return Ok(());
    }
    spaces(job, trailing, (&mut made.items, scratch))
}

/// The direction of `glyph`'s baseline, one long; across where it has none.
fn forward(glyph: &Glyph) -> Point {
    let [aa, bb, ..] = glyph.shape.terms;
    math::unit(Point {
        across: aa,
        down: bb,
    })
    .unwrap_or(EAST)
}

/// The blocks of `glyphs` in `unit`, in reading order, what grouping holds in `scratch`.
///
/// # Errors
///
/// As [`blocks`].
fn grouped(
    job: &Job<'_>,
    glyphs: &[Glyph],
    unit: BlockUnit,
    scratch: &mut Held,
) -> Result<Grouped, PdfError> {
    let (mut placed, frames) = directed(job, glyphs, scratch)?;
    lined(job, &mut placed, scratch)?;
    let (words, mut lines) = split(job, glyphs, &mut placed, scratch)?;
    let mut sizes = Vec::new();
    scratch.reserve(&mut sizes, placed.len(), job.objects.operation())?;
    spend(job, placed.len())?;
    sizes.extend(
        placed
            .iter()
            .filter(|item| !item.space)
            .map(|item| item.size),
    );
    let usual = common(job, &mut sizes)?;
    sizes.clear();
    spend(job, lines.len())?;
    sizes.extend(
        lines
            .iter()
            .map(|line| line.size)
            .filter(|&size| size > usual && !same(size, usual)),
    );
    sort(job, &mut sizes, |&size| Reverse(size))?;
    spend(job, sizes.len())?;
    sizes.dedup_by(|size, kept| same(*size, *kept));
    let mut paragraphs = paragraphs(job, &mut lines, scratch)?;
    let mut columns = columns(job, &mut paragraphs, scratch)?;
    ranked(job, &mut columns, scratch)?;
    let order = ordered(job, (&lines, &paragraphs, &columns), scratch)?;
    let (spans, sequence) = spanned(
        job,
        (unit, &order),
        (&lines, &paragraphs),
        (usual, &sizes),
        scratch,
    )?;
    Ok(Grouped {
        frames,
        lines,
        placed,
        sequence,
        spans,
        words,
    })
}

/// The paragraphs [`blocks`] gives of `glyphs`, by line and character, held in `scratch`.
///
/// A white-space character of a line without words is in none.
///
/// # Errors
///
/// As [`blocks`].
pub(crate) fn groups(
    job: &Job<'_>,
    glyphs: &[Glyph],
    scratch: &mut Held,
) -> Result<Groups, PdfError> {
    let found = grouped(job, glyphs, BlockUnit::Line, scratch)?;
    let placed = &found.placed;
    let mut made = Groups::default();
    let mut paragraph = None;
    for (position, span) in found.spans.iter().enumerate() {
        let mut words = found
            .members(position)
            .iter()
            .filter_map(|&index| found.words.get(index));
        let (Some(line), Some(head)) = (found.lines.get(span.key), words.next()) else {
            continue;
        };
        let [first, mut past] = head.glyphs;
        let number = placed.get(first).map(|item| item.line);
        let own = |item: &&Placed| Some(item.line) == number;
        let earlier = placed.get(..first).unwrap_or_default();
        let count = earlier.iter().rev().take_while(own).count();
        let before = earlier.get(first.saturating_sub(count)..);
        let leading = blank(job, before.unwrap_or_default(), &mut made.blanks, scratch)?;
        let joined = made
            .lines
            .last()
            .filter(|_line| paragraph == Some(line.paragraph));
        if let Some(above) = joined {
            let between = [above.trailing[0], leading[1]];
            spaces(job, between, (&mut made.items, scratch))?;
        } else {
            ending(job, &mut made, scratch)?;
            let next = made.lines.len();
            push(job, scratch, &mut made.paragraphs, [next, next])?;
            if leading[0] != leading[1] {
                spaces(job, leading, (&mut made.items, scratch))?;
            }
        }
        paragraph = Some(line.paragraph);
        let start = made.items.len();
        members(job, &found, *head, (&mut made, scratch))?;
        for word in words {
            let [begins, ends] = word.glyphs;
            let between = placed.get(past..begins).unwrap_or_default();
            let shown = blank(job, between, &mut made.blanks, scratch)?;
            let gap = placed.get(begins).filter(|_item| between.is_empty());
            let parted = between.iter().map(|item| item.levels[0]);
            let levels = parted.chain(gap.map(|item| item.levels[1]));
            raised(job, levels, (&mut made, scratch))?;
            spaces(job, shown, (&mut made.items, scratch))?;
            members(job, &found, *word, (&mut made, scratch))?;
            past = ends;
        }
        let later = placed.get(past..).unwrap_or_default();
        let rest = later.get(..later.iter().take_while(own).count());
        let trailing = blank(job, rest.unwrap_or_default(), &mut made.blanks, scratch)?;
        let direction = found.frames.get(line.class).copied().unwrap_or(EAST);
        let group = LineGroup {
            baseline: line.baseline,
            direction,
            items: [start, made.items.len()],
            leading,
            size: line.size,
            trailing,
        };
        push(job, scratch, &mut made.lines, group)?;
        if let Some(lines) = made.paragraphs.last_mut() {
            lines[1] = made.lines.len();
        }
    }
    ending(job, &mut made, scratch)?;
    Ok(made)
}

/// How often `count` halves before none is left: the comparisons of a binary search.
fn halvings(count: usize) -> usize {
    usize::try_from(count.checked_ilog2().map_or(0, |log| log.saturating_add(1)))
        .unwrap_or(usize::MAX)
}

/// The heading of a block of `size`: the rank of the `larger` sizes, largest first, not above 6;
/// 0 where it is not larger than `usual`.
fn heading(size: Fixed, (usual, larger): (Fixed, &[Fixed])) -> u8 {
    if size <= usual || same(size, usual) {
        return 0;
    }
    let before = larger.partition_point(|&other| other > size && !same(other, size));
    u8::try_from(before.saturating_add(1))
        .unwrap_or(DEEPEST)
        .min(DEEPEST)
}

/// The numbers to `count`, held in `scratch`.
///
/// # Errors
///
/// As [`blocks`].
fn indices(job: &Job<'_>, count: usize, scratch: &mut Held) -> Result<Vec<usize>, PdfError> {
    let mut found = Vec::new();
    scratch.reserve(&mut found, count, job.objects.operation())?;
    spend(job, count)?;
    found.extend(0..count);
    Ok(found)
}

/// Whether `next` continues the line ending at `end` whose last character is `last`: they overlap
/// across by more than half the smaller height and lie at most 2 × the larger size apart.
///
/// Where the smaller height is none, touching across is enough.
fn joins(last: &Placed, next: &Placed, end: Fixed) -> bool {
    let [low, high] = last.across;
    let [next_low, next_high] = next.across;
    let shared = overlap(last.across, next.across);
    let lower = high.minus(low).min(next_high.minus(next_low));
    let none = Fixed::default();
    let size = last.size.max(next.size);
    let [start, _] = next.along;
    (shared.plus(shared) > lower || (lower == none && shared >= none))
        && start.minus(end) <= size.plus(size)
}

/// Sets the line of each of `placed`, sorted along their direction: a character joins the first
/// open line it continues, else opens one.
///
/// # Errors
///
/// As [`blocks`].
fn lined(job: &Job<'_>, placed: &mut [Placed], scratch: &mut Held) -> Result<(), PdfError> {
    sort(job, placed, |item| (item.class, item.along, item.glyph))?;
    spend(job, placed.len())?;
    let largest = placed
        .iter()
        .map(|item| item.size)
        .max()
        .unwrap_or_default();
    // Past this behind a character, a line can take no later one.
    let reach = largest.plus(largest);
    let mut runs: Vec<Run> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    let mut class = None;
    for index in 0..placed.len() {
        let Some(&item) = placed.get(index) else {
            break;
        };
        if class != Some(item.class) {
            open.clear();
            class = Some(item.class);
        }
        spend(job, open.len().saturating_mul(2).saturating_add(1))?;
        let [start, end] = item.along;
        open.retain(|&kept| {
            runs.get(kept)
                .is_some_and(|run| run.end.plus(reach) >= start)
        });
        let continued = open.iter().copied().find(|&kept| {
            runs.get(kept).is_some_and(|run| {
                placed
                    .get(run.last)
                    .is_some_and(|last| joins(last, &item, run.end))
            })
        });
        let line = if let Some(found) = continued {
            found
        } else {
            push(job, scratch, &mut runs, Run { end, last: index })?;
            let opened = runs.len().saturating_sub(1);
            push(job, scratch, &mut open, opened)?;
            opened
        };
        if let Some(run) = runs.get_mut(line) {
            run.end = run.end.max(end);
            run.last = index;
        }
        if let Some(slot) = placed.get_mut(index) {
            slot.line = line;
        }
    }
    Ok(())
}

/// Calls `visit` with each of `glyphs` in the lines [`blocks`] gives in unit [`BlockUnit::Line`],
/// in order, where it stands and its font size as displayed, what grouping holds in `scratch`.
///
/// # Errors
///
/// As [`blocks`], and those of `visit`.
pub(crate) fn lines<F>(
    job: &Job<'_>,
    glyphs: &[Glyph],
    scratch: &mut Held,
    mut visit: F,
) -> Result<(), PdfError>
where
    F: FnMut(usize, Edge, Fixed) -> Result<(), PdfError>,
{
    let found = grouped(job, glyphs, BlockUnit::Line, scratch)?;
    for position in 0..found.spans.len() {
        let members = found.members(position).iter();
        for (count, word) in members
            .filter_map(|&index| found.words.get(index))
            .enumerate()
        {
            let mut edge = if count == 0 { Edge::Line } else { Edge::Word };
            let [first, past] = word.glyphs;
            for item in found.placed.get(first..past).unwrap_or_default() {
                visit(item.glyph, edge, item.size)?;
                edge = Edge::Within;
            }
        }
    }
    Ok(())
}

/// Places `item`, of `glyph`, in the frame of the direction `frame`.
fn located(item: &mut Placed, glyph: &Glyph, frame: Point) {
    let lower = math::turned(frame);
    let [left, bottom, right, top] = glyph.corners;
    let corners = [(left, bottom), (right, bottom), (right, top), (left, top)]
        .map(|(across, down)| glyph.shape.apply(Point { across, down }));
    let span = |axis: Point| {
        let lengths = corners.map(|corner| dot(corner, axis));
        let [first, ..] = lengths;
        lengths.iter().fold([first, first], |[low, high], &length| {
            [low.min(length), high.max(length)]
        })
    };
    item.along = span(frame);
    item.across = span(lower);
    let [_, _, cc, dd, ee, ff] = glyph.shape.terms;
    item.baseline = dot(
        Point {
            across: ee,
            down: ff,
        },
        lower,
    );
    item.size = absolute(dot(
        Point {
            across: cc,
            down: dd,
        },
        lower,
    ));
}

/// `item` as [`Groups`] has it.
const fn member(item: &Placed) -> Member {
    Member {
        glyph: item.glyph,
        size: item.size,
    }
}

/// Adds the characters of `word` of `found` to the items of `made`, which `scratch` holds.
///
/// # Errors
///
/// As [`blocks`].
fn members(
    job: &Job<'_>,
    found: &Grouped,
    word: Word,
    (made, scratch): (&mut Groups, &mut Held),
) -> Result<(), PdfError> {
    let [first, past] = word.glyphs;
    let placed = found.placed.get(first..past).unwrap_or_default();
    spend(job, placed.len())?;
    let levels = placed.iter().map(|item| item.levels[0]);
    raised(job, levels, (&mut *made, &mut *scratch))?;
    scratch.reserve(&mut made.items, placed.len(), job.objects.operation())?;
    let items = placed.iter().map(member).map(Item::Character);
    made.items.extend(items);
    Ok(())
}

/// The order of `lines`: by the rank of their column, then their paragraph top down, then top down
/// in their own frame.
///
/// # Errors
///
/// As [`blocks`].
fn ordered(
    job: &Job<'_>,
    (lines, paragraphs, columns): (&[Line], &[Paragraph], &[Column]),
    scratch: &mut Held,
) -> Result<Vec<usize>, PdfError> {
    let mut order = indices(job, lines.len(), scratch)?;
    sort(job, &mut order, |&index| {
        let line = lines.get(index);
        let paragraph = line.and_then(|found| paragraphs.get(found.paragraph));
        let column = paragraph.and_then(|found| columns.get(found.column));
        (
            column.map(|found| found.rank),
            paragraph.map(|found| {
                let [left, top, ..] = found.bounds;
                (top, left)
            }),
            line.map(|found| (found.paragraph, found.baseline, found.along)),
            index,
        )
    })?;
    Ok(order)
}

/// How much `one` and `other`, each least and most, overlap; negative where apart.
fn overlap(one: [Fixed; 2], other: [Fixed; 2]) -> Fixed {
    let [low, high] = one;
    let [other_low, other_high] = other;
    high.min(other_high).minus(low.max(other_low))
}

/// Joins `lines` into paragraphs: each joins the paragraph of the nearest line above it in its own
/// frame that it overlaps along it, where they have the same size and lie at most 1.5 × size
/// apart.
///
/// # Errors
///
/// As [`blocks`].
fn paragraphs(
    job: &Job<'_>,
    lines: &mut [Line],
    scratch: &mut Held,
) -> Result<Vec<Paragraph>, PdfError> {
    let mut order = indices(job, lines.len(), scratch)?;
    sort(job, &mut order, |&index| {
        let line = lines.get(index);
        (
            line.map(|found| (found.class, found.baseline, found.along)),
            index,
        )
    })?;
    let mut paragraphs: Vec<Paragraph> = Vec::new();
    for (position, &index) in order.iter().enumerate() {
        let Some(&line) = lines.get(index) else {
            continue;
        };
        let reach = line.size.plus(Fixed::from_bits(line.size.bits() >> 1_u32));
        let mut joined = None;
        for &earlier in order.get(..position).unwrap_or_default().iter().rev() {
            job.spend(1)?;
            let Some(upper) = lines.get(earlier) else {
                continue;
            };
            if upper.class != line.class || line.baseline.minus(upper.baseline) > reach {
                break;
            }
            if upper.baseline < line.baseline && overlap(upper.along, line.along) > Fixed::default()
            {
                if same(upper.size, line.size) {
                    joined = Some(upper.paragraph);
                }
                break;
            }
        }
        let paragraph = if let Some(found) = joined
            && let Some(paragraph) = paragraphs.get_mut(found)
        {
            paragraph.bounds = union(paragraph.bounds, line.bounds);
            found
        } else {
            push(
                job,
                scratch,
                &mut paragraphs,
                Paragraph {
                    bounds: line.bounds,
                    column: 0,
                    size: line.size,
                },
            )?;
            paragraphs.len().saturating_sub(1)
        };
        if let Some(slot) = lines.get_mut(index) {
            slot.paragraph = paragraph;
        }
    }
    Ok(paragraphs)
}

/// Adds `item` to `items`, whose capacity `held` holds.
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`] where it does not fit.
pub(crate) fn push<T>(
    job: &Job<'_>,
    held: &mut Held,
    items: &mut Vec<T>,
    item: T,
) -> Result<(), PdfError> {
    held.reserve(items, 1, job.objects.operation())?;
    items.push(item);
    Ok(())
}

/// Notes in `made`, which `scratch` holds, the `levels` of the next items.
///
/// # Errors
///
/// As [`push`].
fn raised(
    job: &Job<'_>,
    levels: impl Iterator<Item = u8>,
    (made, scratch): (&mut Groups, &mut Held),
) -> Result<(), PdfError> {
    for (index, level) in (made.items.len()..).zip(levels) {
        if level > 0 {
            push(job, scratch, &mut made.levels, (index, level))?;
        }
    }
    Ok(())
}

/// Ranks `columns`: next comes one that no unranked column lies above, the leftmost, then the
/// topmost.
///
/// # Errors
///
/// As [`blocks`].
fn ranked(job: &Job<'_>, columns: &mut [Column], scratch: &mut Held) -> Result<(), PdfError> {
    let count = columns.len();
    let mut blocking = Vec::new();
    scratch.reserve(&mut blocking, count, job.objects.operation())?;
    for column in &*columns {
        spend(job, count)?;
        blocking.push(columns.iter().filter(|other| above(other, column)).count());
    }
    for rank in 0..count {
        spend(job, count.saturating_mul(2))?;
        let next = columns
            .iter()
            .zip(&blocking)
            .enumerate()
            .filter(|&(_, (column, _))| column.rank == usize::MAX)
            .min_by_key(|&(index, (column, &blocked))| {
                let [left, top, ..] = column.bounds;
                (blocked, left, top, index)
            })
            .map(|(index, _)| index);
        let Some(chosen) = next.and_then(|index| columns.get_mut(index)) else {
            break;
        };
        chosen.rank = rank;
        let picked = *chosen;
        for (column, blocked) in columns.iter().zip(&mut blocking) {
            if column.rank == usize::MAX && above(&picked, column) {
                *blocked = blocked.saturating_sub(1);
            }
        }
    }
    Ok(())
}

/// Puts the characters of the line `chunk`, which starts at `base`, in the order read (UAX #9), sets their levels and
/// cuts its words, those from `first` on, anew; `moved` and `reading` are reused.
///
/// A line without a character of class R or AL stays.
///
/// # Errors
///
/// As [`blocks`].
fn read(
    job: &Job<'_>,
    glyphs: &[Glyph],
    (base, chunk): (usize, &mut [Placed]),
    (first, words): (usize, &mut Vec<Word>),
    (moved, reading): (&mut Vec<Option<Placed>>, &mut Reading),
    scratch: &mut Held,
) -> Result<(), PdfError> {
    let (mut backward, mut strong) = (0_usize, 0_usize);
    for item in &*chunk {
        let text = glyphs.get(item.glyph).map_or("", |glyph| &glyph.text);
        spend(job, text.len())?;
        for class in text.chars().map(bidi::class) {
            backward = backward.saturating_add(usize::from(bidi::backward(class)));
            strong = strong.saturating_add(usize::from(bidi::strong(class)));
        }
    }
    if backward == 0 {
        return Ok(());
    }
    moved.clear();
    reading.clear();
    let mut opened = words.drain(first..).map(|word| word.glyphs[0]).peekable();
    for (index, &item) in (base..).zip(&*chunk) {
        job.spend(1)?;
        // A gap parts it from the word before.
        if opened.next_if_eq(&index).is_some()
            && moved
                .last()
                .is_some_and(|last: &Option<Placed>| last.is_some_and(|before| !before.space))
        {
            reading.add(job, scratch, Class::WhiteSpace)?;
            push(job, scratch, moved, None)?;
        }
        let head = glyphs
            .get(item.glyph)
            .and_then(|glyph| glyph.text.chars().next());
        let class = if item.space {
            Class::WhiteSpace
        } else {
            head.map_or(Class::OtherNeutral, bidi::class)
        };
        reading.add(job, scratch, class)?;
        push(job, scratch, moved, Some(item))?;
    }
    drop(opened);
    let (order, levels) =
        reading.order(job, scratch, backward > strong.saturating_sub(backward))?;
    spend(job, moved.len())?;
    let mut slots = (base..).zip(chunk);
    let mut word: Option<Word> = None;
    let mut gap = 0;
    for (unit, level) in order
        .iter()
        .filter_map(|&unit| moved.get(unit).zip(levels.get(unit)))
    {
        let Some(item) = unit.as_ref() else {
            gap = *level;
            close(job, scratch, words, word.take())?;
            continue;
        };
        let Some((index, slot)) = slots.next() else {
            break;
        };
        *slot = Placed {
            levels: [*level, gap],
            ..*item
        };
        if item.space {
            close(job, scratch, words, word.take())?;
            continue;
        }
        let extent = glyphs
            .get(item.glyph)
            .map_or_else(Default::default, |glyph| glyph.extent);
        if let Some(open) = word.as_mut() {
            open.add(item, extent, index);
        } else {
            word = Some(Word::new(item, extent, index));
        }
    }
    close(job, scratch, words, word)
}

/// Whether sizes `one` and `other` are the same.
fn same(one: Fixed, other: Fixed) -> bool {
    one.minus(other).bits().unsigned_abs() <= one.max(other).bits().unsigned_abs() >> SIZE_SHIFT
}

/// Sorts `items` by `key`, which tells every two apart, spending the work of the comparisons.
///
/// # Errors
///
/// As [`Job::spend`].
pub(crate) fn sort<T, K, F>(job: &Job<'_>, items: &mut [T], key: F) -> Result<(), PdfError>
where
    K: Ord,
    F: FnMut(&T) -> K,
{
    spend(job, items.len().saturating_mul(halvings(items.len())))?;
    items.sort_unstable_by_key(key);
    Ok(())
}

/// `character`, but a space for U+0009 to U+000D, which would break converted text's lines.
pub(crate) const fn spaced(character: char) -> char {
    if matches!(character, '\t'..='\r') {
        ' '
    } else {
        character
    }
}

/// Adds a space for each of the blanks from `first` to `past`, or one that is none, to `items`, which
/// `scratch` holds.
///
/// # Errors
///
/// As [`blocks`].
fn spaces(
    job: &Job<'_>,
    [first, past]: [usize; 2],
    (items, scratch): (&mut Vec<Item>, &mut Held),
) -> Result<(), PdfError> {
    if first >= past {
        return push(job, scratch, items, Item::Space(None));
    }
    let count = past.saturating_sub(first);
    spend(job, count)?;
    scratch.reserve(items, count, job.objects.operation())?;
    items.extend((first..past).map(Some).map(Item::Space));
    Ok(())
}

/// The blocks in `unit` of the lines in `order`, each its words in the sequence, with headings by
/// `usual` and the `larger` sizes.
///
/// # Errors
///
/// As [`blocks`].
fn spanned(
    job: &Job<'_>,
    (unit, order): (BlockUnit, &[usize]),
    (lines, paragraphs): (&[Line], &[Paragraph]),
    sizes: (Fixed, &[Fixed]),
    scratch: &mut Held,
) -> Result<(Vec<Span>, Vec<usize>), PdfError> {
    let (mut spans, mut sequence) = (Vec::new(), Vec::new());
    for &index in order {
        let Some(line) = lines.get(index) else {
            continue;
        };
        let paragraph = paragraphs.get(line.paragraph);
        let (_, larger) = sizes;
        spend(job, halvings(larger.len()))?;
        let (key, level) = match unit {
            BlockUnit::Column => (paragraph.map_or(0, |found| found.column), 0),
            BlockUnit::Line => (index, heading(line.size, sizes)),
            BlockUnit::Paragraph => (
                line.paragraph,
                paragraph.map_or(0, |found| heading(found.size, sizes)),
            ),
            BlockUnit::Character | BlockUnit::Word => (usize::MAX, 0),
        };
        let [first, past] = line.words;
        for word in first..past {
            job.spend(1)?;
            if key == usize::MAX || spans.last().is_none_or(|span: &Span| span.key != key) {
                let span = Span {
                    first: sequence.len(),
                    heading: level,
                    key,
                };
                push(job, scratch, &mut spans, span)?;
            }
            push(job, scratch, &mut sequence, word)?;
        }
    }
    Ok((spans, sequence))
}

/// Takes `units` of work.
///
/// # Errors
///
/// As [`Job::spend`].
fn spend(job: &Job<'_>, units: usize) -> Result<(), PdfError> {
    job.spend(u64::try_from(units).unwrap_or(u64::MAX))
}

/// The words and lines of `placed` of `glyphs`: a line is cut at each space and each gap wider than
/// 0.25 × the larger size, then put in the order read; a line without words is none.
///
/// # Errors
///
/// As [`blocks`].
fn split(
    job: &Job<'_>,
    glyphs: &[Glyph],
    placed: &mut [Placed],
    scratch: &mut Held,
) -> Result<(Vec<Word>, Vec<Line>), PdfError> {
    sort(job, placed, |item| (item.line, item.along, item.glyph))?;
    let (mut words, mut lines, mut sizes) = (Vec::new(), Vec::new(), Vec::new());
    let (mut moved, mut reading) = (Vec::new(), Reading::new(job));
    let mut base = 0_usize;
    for chunk in placed.chunk_by_mut(|one, other| one.line == other.line) {
        let first = words.len();
        let mut word: Option<Word> = None;
        let mut last = Fixed::default();
        sizes.clear();
        for (offset, item) in chunk.iter().enumerate() {
            job.spend(1)?;
            if item.space {
                close(job, scratch, &mut words, word.take())?;
                continue;
            }
            push(job, scratch, &mut sizes, item.size)?;
            let index = base.saturating_add(offset);
            let extent = glyphs
                .get(item.glyph)
                .map_or_else(Default::default, |glyph| glyph.extent);
            let [start, _] = item.along;
            let larger = last.max(item.size);
            let gap = Fixed::from_bits(larger.bits() >> 2_u32);
            if let Some(open) = word.as_mut()
                && start.minus(open.along[1]) <= gap
            {
                open.add(item, extent, index);
            } else {
                close(job, scratch, &mut words, word.take())?;
                word = Some(Word::new(item, extent, index));
            }
            last = item.size;
        }
        close(job, scratch, &mut words, word.take())?;
        let start = base;
        base = base.saturating_add(chunk.len());
        let made = words.get(first..).unwrap_or_default();
        let (Some(head), Some(class)) = (made.first(), chunk.first().map(|item| item.class)) else {
            continue;
        };
        let size = common(job, &mut sizes)?;
        let mut line = Line {
            along: head.along,
            baseline: Fixed::default(),
            bounds: head.bounds,
            class,
            paragraph: 0,
            size,
            words: [first, words.len()],
        };
        for made_word in made {
            job.spend(1)?;
            line.along[1] = line.along[1].max(made_word.along[1]);
            line.bounds = union(line.bounds, made_word.bounds);
        }
        spend(job, chunk.len())?;
        if let Some(item) = chunk
            .iter()
            .find(|item| !item.space && same(item.size, size))
        {
            line.baseline = item.baseline;
        }
        read(
            job,
            glyphs,
            (start, chunk),
            (first, &mut words),
            (&mut moved, &mut reading),
            scratch,
        )?;
        line.words[1] = words.len();
        push(job, scratch, &mut lines, line)?;
    }
    Ok((words, lines))
}

/// Where `direction`, one long, points, in quarter turns from across, 0 to 4, by a measure that
/// grows with the angle.
fn turn(direction: Point) -> Fixed {
    let none = Fixed::default();
    let Point { across, down } = direction;
    let part = |near: Fixed, far: Fixed| near.over(near.plus(far)).unwrap_or_default();
    let (quarters, within) = if down >= none {
        if across > none {
            (0, part(down, across))
        } else {
            (1, part(none.minus(across), down))
        }
    } else if across < none {
        (2, part(none.minus(down), none.minus(across)))
    } else {
        (3, part(across, none.minus(down)))
    };
    Fixed::from_i64(quarters).plus(within)
}

/// The least box around boxes `one` and `other`, each left, top, right and bottom.
pub(crate) fn union(one: [Fixed; 4], other: [Fixed; 4]) -> [Fixed; 4] {
    let [left, top, right, bottom] = one;
    let [other_left, other_top, other_right, other_bottom] = other;
    [
        left.min(other_left),
        top.min(other_top),
        right.max(other_right),
        bottom.max(other_bottom),
    ]
}
