//! The gaps and places removed glyphs leave: written only once a glyph that paints is shown after
//! them, as they tell what was removed (ISO 32000-2:2020, 9.4.2 to 9.4.4).

use core::mem;

use crate::PdfError;
use crate::render::fixed::Fixed;
use crate::render::geometry::Matrix;
use crate::render::job::Job;
use crate::render::redact::walk::Edit;
use crate::render::redact::{glyph, marks};
use crate::render::text::Settings;
use crate::render::text::font::THOUSAND;
use crate::syntax::write_string;

/// Fraction digits of a gap: a glyph is a thousand units wide, so more show nowhere, but tell which
/// widths were added up.
pub(super) const DIGITS: u32 = 3;

/// What writes a gap closed.
#[derive(Default)]
pub(super) struct Closed {
    /// Operators between arrays.
    pub between: Option<String>,
    /// What follows operators before, begun where they begin.
    pub edits: Vec<Edit>,
    /// The operator that begins the line, before what else the operator there becomes.
    pub line: Option<Edit>,
    /// The number in the array shown.
    pub number: Option<Fixed>,
}

/// What moved the text's place since a glyph last held it.
#[derive(Clone, Default)]
pub(super) struct Gap {
    /// The lines begun.
    line: Option<Line>,
    /// Glyphs were removed, even if they moved nothing.
    open: bool,
    /// What writes the ways goes where they begin.
    pinned: bool,
    /// On the line, across, and down in vertical writing.
    ways: [Option<Way>; 2],
}

impl Gap {
    /// Adds `amount`, as [`Way::total`] in `settings`, moved by the operator at `at` by the code of
    /// `code` bytes, spaced or not.
    pub(super) fn add(
        &mut self,
        (at, settings, vertical): Place<'_>,
        amount: Fixed,
        code: (usize, bool),
    ) {
        let none = Fixed::default();
        let scale = if vertical {
            Fixed::from_i64(1)
        } else {
            settings.scale
        };
        if amount == none || scale == none {
            return;
        }
        let [ref mut across, ref mut down] = self.ways;
        let slot = if vertical { down } else { across };
        let mut made = Way {
            at,
            code,
            scale,
            settings: settings.clone(),
            total: amount,
        };
        *slot = Some(match slot.take() {
            None => made,
            Some(mut held) if held.scale == scale && held.settings.size == settings.size => {
                held.total = held.total.plus(amount);
                held
            }
            // Where a number moves further it is the more exact; at size 0 it moves nothing.
            Some(held) if made.reach() > held.reach() => {
                made.total = amount.plus(made.amount(held.ahead()));
                made
            }
            Some(mut held) => {
                held.total = held.total.plus(held.amount(made.ahead()));
                held
            }
        });
    }

    /// Adds what `number` of a `TJ` array at `place` moves: nothing at size 0.
    pub(super) fn add_number(&mut self, place: Place<'_>, number: Fixed) {
        if place.1.size != Fixed::default() {
            self.add(place, number, (0, false));
        }
    }

    /// Closes it before a glyph shown at `place`, and where open gives what writes it, the text line
    /// matrix now being `matrix`: in that operator, or, as edits, after those before.
    ///
    /// # Errors
    ///
    /// As [`Way::text`].
    pub(super) fn close(
        &mut self,
        job: &Job<'_>,
        place: Place<'_>,
        matrix: &Matrix,
    ) -> Result<Closed, PdfError> {
        let mut closed = Closed::default();
        let (at, ..) = place;
        let found = mem::take(self);
        if !found.open {
            return Ok(closed);
        }
        closed.line = found.line.map(|line| line.edit(matrix));
        for (way, down) in found.ways.into_iter().zip([false, true]) {
            let Some(held) = way.filter(Way::shows) else {
                continue;
            };
            let here = (!found.pinned && down == place.2)
                .then(|| held.number(place.1, down))
                .flatten();
            if here.is_some() {
                closed.number = here;
            } else if held.at == at {
                closed.between = Some(held.text(job)?);
            } else {
                closed.edits.push(Edit {
                    from: held.at,
                    text: held.text(job)?,
                    to: held.at,
                });
            }
        }
        Ok(closed)
    }

    /// Whether the operator at `at` begins the line.
    pub(super) fn is_line(&self, at: u64) -> bool {
        self.line.as_ref().is_some_and(|line| line.at == at)
    }

    /// Whether glyphs were removed since one held the place.
    pub(super) const fn is_open(&self) -> bool {
        self.open
    }

    /// The operator at `at` begins a line `by` from the last, or anywhere where none.
    pub(super) fn next_line(&mut self, at: u64, by: Option<[Fixed; 2]>) {
        let last = self.line.take();
        let placed = by.is_none() || last.as_ref().is_some_and(|line| line.placed);
        let [across, down] = by.unwrap_or_default();
        let [left, up] = last.map_or_default(|line| line.by);
        self.line = Some(Line {
            at,
            by: [left.plus(across), up.plus(down)],
            placed,
        });
        self.ways = [None, None];
        self.pinned = false;
    }

    /// Glyphs are removed: what writes the place is written anew.
    pub(super) const fn open(&mut self) {
        self.open = true;
    }

    /// A line begins that stays as it is.
    pub(super) fn restart(&mut self) {
        *self = self.since();
    }

    /// It after the text object: nothing but whether it is open.
    pub(super) fn since(&self) -> Self {
        Self {
            open: self.open,
            ..Self::default()
        }
    }

    /// Another text object may begin here: what writes the line, where open, the text line matrix
    /// now being `matrix`; what follows is not to move by what came before.
    pub(super) fn split(&mut self, matrix: &Matrix) -> Option<Edit> {
        let line = self.line.take();
        if !self.open {
            self.ways = [None, None];
            return None;
        }
        self.pinned = true;
        line.map(|found| found.edit(matrix))
    }
}

/// The lines begun since a glyph held the place.
#[derive(Clone)]
struct Line {
    /// Where the last operator that begins one begins.
    at: u64,
    /// How far they go.
    by: [Fixed; 2],
    /// A `Tm` is among them.
    placed: bool,
}

impl Line {
    /// The one operator that does as they do, the text line matrix after them being `matrix`.
    fn edit(&self, matrix: &Matrix) -> Edit {
        let mut out = String::new();
        if self.placed {
            marks::combined(&mut out, matrix);
            out.push_str("Tm");
        } else {
            for distance in self.by {
                marks::summed(&mut out, distance);
                out.push(' ');
            }
            out.push_str("Td");
        }
        Edit {
            from: self.at,
            text: out,
            to: self.at,
        }
    }
}

/// Where what moves is shown: where its operator begins, the text state, and in vertical writing.
pub(super) type Place<'place> = (u64, &'place Settings, bool);

/// A gap one way, in the units of the operator that writes it.
#[derive(Clone)]
struct Way {
    /// Where that operator begins.
    at: u64,
    /// The bytes of a code it removes, and whether word spacing follows that.
    code: (usize, bool),
    /// The horizontal scaling; 1 in vertical writing.
    scale: Fixed,
    /// Its text state.
    settings: Settings,
    /// How far it moves back, in thousandths of the size, or at size 0 on, before scaling.
    total: Fixed,
}

impl Way {
    /// How far on the total moves, in text space.
    fn ahead(&self) -> Fixed {
        let size = self.settings.size;
        let moved = if size == Fixed::default() {
            self.total
        } else {
            let back = self.total.times(size).over(THOUSAND).unwrap_or_default();
            Fixed::default().minus(back)
        };
        moved.times(self.scale)
    }

    /// The total that moves `ahead`.
    fn amount(&self, ahead: Fixed) -> Fixed {
        let size = self.settings.size;
        let moved = ahead.over(self.scale).unwrap_or_default();
        moved
            .times(THOUSAND)
            .over(size)
            .map_or(moved, |thousandths| Fixed::default().minus(thousandths))
    }

    /// The number that moves as far, `down` or across, where `settings` are; none where none does.
    fn number(&self, settings: &Settings, down: bool) -> Option<Fixed> {
        let mut there = self.clone();
        there.settings = settings.clone();
        if !down {
            there.scale = settings.scale;
        }
        if there.reach() == 0 {
            return None;
        }
        if there.scale == self.scale && settings.size == self.settings.size {
            return Some(self.total);
        }
        let found = there.amount(self.ahead());
        (found.bits().saturating_abs() < i64::MAX).then_some(found)
    }

    /// How far a number moves, whichever way.
    fn reach(&self) -> i64 {
        let reach = self.settings.size.times(self.scale);
        reach.bits().saturating_abs()
    }

    /// Whether it moves by more than what adding up rounded.
    fn shows(&self) -> bool {
        let units = if self.settings.size == Fixed::default() {
            Fixed::from_i64(100_000)
        } else {
            THOUSAND
        };
        let least = Fixed::from_i64(1).over(units).unwrap_or_default();
        self.total.bits().saturating_abs() >= least.bits() >> 1_u32
    }

    /// The operators that move as far: a number, or at size 0, where that moves nothing, a blank
    /// whose character spacing does (9.3.2, 9.4.4).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) where the font has no blank, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past the work limit, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when cancelled, [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed.
    fn text(&self, job: &Job<'_>) -> Result<String, PdfError> {
        let mut out = String::new();
        if self.settings.size != Fixed::default() {
            out.push('[');
            marks::rounded(&mut out, self.total, DIGITS);
            out.push_str("] TJ");
            return Ok(out);
        }
        let shown = self.settings.font.as_deref();
        let blank = glyph::blank(job, shown.ok_or_else(|| job.unsupported())?, self.code)?;
        let word = if self.code.1 {
            self.settings.word
        } else {
            Fixed::default()
        };
        marks::summed(&mut out, self.total.minus(word));
        out.push_str(" Tc ");
        write_string(&mut out, &blank);
        out.push_str(" Tj ");
        marks::decimal(&mut out, self.settings.character);
        out.push_str(" Tc");
        Ok(out)
    }
}
