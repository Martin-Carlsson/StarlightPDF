//! The order a paragraph's lines were shown in (UAX #9, Unicode 16.0).

use crate::PdfError;
use crate::page::bidi::{Paragraph, order};
use crate::page::text::hidden;
use crate::render::bidi;
use crate::render::data::wide;
use crate::render::edit::request::is_backward;
use crate::render::edit::view::View;
use crate::render::job::Job;
use crate::store::Held;

/// The order the lines of a paragraph with a character read from the right were shown in, each as it is read.
pub(super) struct Shown {
    /// Its first item.
    pub first: usize,
    /// Whether most of its strong characters are read from the right.
    pub leftward: bool,
    /// The level of each item within a line, by its text.
    pub levels: Vec<u8>,
    /// The items of each line from left to right as the page has them, in the places of those of the line.
    pub places: Vec<usize>,
    /// Where in `places` each item is.
    pub ranks: Vec<usize>,
}

impl Shown {
    /// The item `steps` right of the item `index` of the line of `items`; none past the line's ends.
    pub(super) fn beside(&self, items: [usize; 2], index: usize, steps: isize) -> Option<usize> {
        let rank = self.ranks.get(index.checked_sub(self.first)?)?;
        let at = rank.checked_add_signed(steps)?.checked_add(self.first)?;
        self.place(items, at.checked_sub(items[0])?)
    }

    /// The level of the item at `index`.
    pub(super) fn level(&self, index: usize) -> Option<u8> {
        self.levels.get(index.checked_sub(self.first)?).copied()
    }

    /// That of the paragraph at `index`, held in `held`; none where all is read from the left.
    ///
    /// # Errors
    ///
    /// As [`Paragraph::all`] and [`order`].
    pub(super) fn new(
        job: &Job<'_>,
        view: &View<'_>,
        index: usize,
        held: &mut Held,
    ) -> Result<Option<Self>, PdfError> {
        let [first, past] = view.items(index);
        let items = view.groups.items.get(first..past).unwrap_or_default();
        let text = |at: usize| view.text(view.groups.items.get(at));
        let mut backward = false;
        for at in first..past {
            job.spend(wide(text(at).len()).saturating_add(1))?;
            backward = backward || text(at).contains(is_backward);
        }
        if !backward {
            return Ok(None);
        }
        let operation = job.objects.operation();
        let mut made = Self {
            first,
            leftward: false,
            levels: Vec::new(),
            places: Vec::new(),
            ranks: Vec::new(),
        };
        held.reserve(&mut made.levels, items.len(), operation)?;
        held.reserve(&mut made.places, items.len(), operation)?;
        held.reserve(&mut made.ranks, items.len(), operation)?;
        made.levels.resize(items.len(), 0);
        made.places.extend(first..past);
        made.ranks.extend(0..items.len());
        // How many more are read from the right than from the left.
        let mut all = 0_i64;
        for line in view.lines(index) {
            let mut scratch = held.hold(0, operation)?;
            let [start, end] = line.items;
            let mut characters = Vec::new();
            scratch.reserve(&mut characters, end.saturating_sub(start), operation)?;
            characters.extend((start..end).map(|at| head(text(at))));
            let mut most = 0_i64;
            for character in (start..end).flat_map(|at| text(at).chars()) {
                let class = bidi::class(character);
                if bidi::strong(class) {
                    most = most.saturating_add(if bidi::backward(class) { 1 } else { -1 });
                }
            }
            all = all.saturating_add(most);
            let base = u8::from(most > 0);
            let read = Paragraph::all(job.objects, &mut scratch, &characters, Some(base))?;
            let from = start.saturating_sub(first);
            let own = made.levels.get_mut(from..).unwrap_or_default();
            for (slot, level) in own.iter_mut().zip(read.levels) {
                *slot = level.unwrap_or(base);
            }
            job.spend(wide(characters.len()))?;
            let mut levels = Vec::new();
            scratch.reserve(&mut levels, characters.len(), operation)?;
            levels.resize(characters.len(), Some(0));
            let raised = &view.groups.levels;
            let own_raised = raised.partition_point(|&(item, _)| item < start);
            for &(item, level) in raised.get(own_raised..).unwrap_or_default() {
                let Some(slot) = levels.get_mut(item.saturating_sub(start)) else {
                    break;
                };
                *slot = Some(level);
            }
            // Without a text, by L2 alone.
            let places = order(job.objects, &mut scratch, &[], &mut levels, base)?;
            for (rank, place) in (from..).zip(places) {
                if let Some(slot) = made.places.get_mut(rank) {
                    *slot = start.saturating_add(place);
                }
                if let Some(slot) = made.ranks.get_mut(from.saturating_add(place)) {
                    *slot = rank;
                }
            }
        }
        made.leftward = all > 0;
        Ok(Some(made))
    }

    /// The item at `place` from the left of the line of `items`.
    pub(super) fn place(&self, [start, end]: [usize; 2], place: usize) -> Option<usize> {
        let at = start.checked_add(place).filter(|own| *own < end)?;
        self.places.get(at.checked_sub(self.first)?).copied()
    }
}

/// What orders a glyph that shows `text`: its first character, a neutral where X9 removes that.
pub(super) fn head(text: &str) -> char {
    let removed = |own: &char| hidden(*own) && !bidi::strong(bidi::class(*own));
    let first = text.chars().next().filter(|own| !removed(own));
    first.unwrap_or(char::REPLACEMENT_CHARACTER)
}
