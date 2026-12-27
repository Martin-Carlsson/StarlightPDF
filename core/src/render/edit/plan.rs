//! What an edit makes of the operators that show text (ISO 32000-2:2020, 9.4.3).

use crate::PdfError;
use crate::render::edit::tokens::{Growth, Source};
use crate::render::edit::view::Mark;
use crate::render::geometry::Point;
use crate::render::grouping::{push, sort};
use crate::render::job::Job;
use crate::render::origins::Origins;
use crate::store::Held;

/// A code to show at a new place.
pub(super) struct Placed {
    /// How much larger than the operator's it is.
    pub factor: Growth,
    /// The glyph it shows again or, new, looks as.
    pub glyph: usize,
    /// The line of its paragraph it is on.
    pub line: usize,
    /// The code.
    pub mark: Mark,
    /// The first glyph of those shown after it; it itself may be past its operator's last.
    pub next: usize,
    /// Where the text matrix puts it: e and f.
    pub place: Point,
    /// Whether it takes the new color.
    pub recolored: bool,
    /// The operator whose state it takes, and among whose codes it is shown.
    pub show: usize,
    /// Where it comes from.
    pub source: Source,
    /// Whether it is a space.
    pub space: bool,
    /// Its place among those before the same glyph.
    pub turn: usize,
}

/// What an edit makes of a page's text.
#[derive(Default)]
pub(super) struct Plan {
    /// The calls on the way to an operator of `shows`.
    pub calls: Vec<Spot>,
    /// The operators whose text changes.
    pub changed: Vec<usize>,
    /// The glyphs their operators no longer show.
    pub gone: Vec<usize>,
    /// The glyphs of what the code before shows too, each with that's [`Placed::turn`].
    pub joined: Vec<(usize, usize)>,
    /// The codes shown anew.
    pub placed: Vec<Placed>,
    /// The operators written anew.
    pub shows: Vec<Spot>,
}

impl Plan {
    /// Puts all in the order content is read, for a page of `origins`.
    ///
    /// # Errors
    ///
    /// As [`push`] and [`sort`].
    pub(super) fn finish(
        &mut self,
        job: &Job<'_>,
        origins: &Origins,
        held: &mut Held,
    ) -> Result<(), PdfError> {
        sort(job, &mut self.changed, |&show| show)?;
        sort(job, &mut self.gone, |&glyph| glyph)?;
        sort(job, &mut self.joined, |&entry| entry)?;
        sort(job, &mut self.placed, |placed| {
            (placed.show, placed.next, placed.turn)
        })?;
        let mut last = None;
        let hosts = self.placed.iter().map(|placed| Some(placed.show));
        let losing = self.gone.iter();
        let showing = losing.map(|&glyph| origins.of.get(glyph).map(|origin| origin.show));
        for index in showing.chain(hosts).flatten() {
            job.spend(1)?;
            if last == Some(index) {
                continue;
            }
            last = Some(index);
            if let Some(show) = origins.shows.get(index) {
                push(job, held, &mut self.shows, (show.call, show.at, index))?;
            }
        }
        sort(job, &mut self.shows, |&spot| spot)?;
        self.shows.dedup();
        for &(call, _, _) in &self.shows {
            let mut inner = call;
            while let Some((index, found)) =
                inner.and_then(|index| Some((index, origins.calls.get(index)?)))
            {
                job.spend(1)?;
                push(job, held, &mut self.calls, (found.within, found.at, index))?;
                inner = found.within;
            }
        }
        sort(job, &mut self.calls, |&spot| spot)?;
        self.calls.dedup();
        Ok(())
    }
}

/// The call whose content holds an operator, where the operator begins and what it is, by index.
pub(super) type Spot = (Option<usize>, u64, usize);

/// What of `spots`, in order, the operator at `at` of `call`'s content is.
pub(super) fn located(spots: &[Spot], call: Option<usize>, at: u64) -> Option<usize> {
    let next = spots.partition_point(|spot| (spot.0, spot.1) < (call, at));
    spots
        .get(next)
        .filter(|spot| (spot.0, spot.1) == (call, at))
        .map(|spot| spot.2)
}
