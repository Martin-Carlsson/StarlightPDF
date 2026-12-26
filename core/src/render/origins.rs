//! Where in the content each character a page shows comes from, and what it was shown with
//! (ISO 32000-2:2020, 8.10, 9.3, 9.4).

use alloc::rc::Rc;
use core::mem;

use crate::PdfError;
use crate::objects::ObjectId;
use crate::overlay::Object;
use crate::render::data;
use crate::render::geometry::{Matrix, Point};
use crate::render::interpret::state::State;
use crate::render::text::font::{Code, Font};
use crate::render::text::{self, Settings};
use crate::store::Held;

/// The most bytes of a code (9.7.6.2).
const CODE: usize = 4;

/// A form drawn: with those it is drawn in, the path of its invocation.
pub(crate) struct Call {
    /// Where its `Do` operation, operand first, begins in the content that draws it.
    pub at: u64,
    /// The form's stream.
    pub form: Option<ObjectId>,
    /// The call whose content draws it; none for the page's.
    pub within: Option<usize>,
}

/// What lasts as long as one stream.
#[derive(Default)]
pub(crate) struct Level {
    /// The call that runs it; none for the page's content.
    call: Option<usize>,
    /// The font its last `Tf` set.
    named: Option<Rc<Named>>,
    /// Those `q` saved.
    saved: Vec<Option<Rc<Named>>>,
}

/// A font as `Tf` set it.
struct Named {
    /// The font.
    font: Rc<Font>,
    /// Its resource name.
    name: Rc<[u8]>,
}

/// Where a character comes from.
pub(crate) struct Origin {
    /// Its code, with its advance.
    pub code: Code,
    /// Its place among the codes its operator shows.
    pub index: usize,
    /// Its code's bytes, then zeros.
    pub padded: [u8; CODE],
    /// Where the text matrix puts it: e and f.
    pub place: Point,
    /// Its operator, in [`Origins::shows`].
    pub show: usize,
}

impl Origin {
    /// Its code's bytes.
    pub(crate) fn bytes(&self) -> &[u8] {
        self.padded.get(..self.code.length).unwrap_or_default()
    }
}

/// Where a page's characters come from.
#[derive(Default)]
pub(crate) struct Origins {
    /// The forms drawn, in order, each after the one it is drawn in.
    pub calls: Vec<Call>,
    /// Each character's, in content order.
    pub of: Vec<Origin>,
    /// The operators that show a character, in order.
    pub shows: Vec<Show>,
}

impl Origins {
    /// The text matrix at `origin`, one of these.
    pub(crate) fn matrix(&self, origin: &Origin) -> Option<Matrix> {
        let [aa, bb, cc, dd, _, _] = self.shows.get(origin.show)?.text.terms;
        let Point { across, down } = origin.place;
        Some(Matrix {
            terms: [aa, bb, cc, dd, across, down],
        })
    }
}

/// Notes origins as content is walked.
#[derive(Default)]
pub(crate) struct Recorder {
    /// Where the operation being run begins.
    at: u64,
    /// How many codes it showed.
    codes: usize,
    /// The stream being run.
    level: Level,
    /// Those noted.
    origins: Origins,
}

impl Recorder {
    /// Notes the character of `code`, the first of `bytes`, shown at the text matrix `matrix` in
    /// `state`, held in `held`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) where it does not fit.
    pub(crate) fn add(
        &mut self,
        (state, matrix): (&State, Matrix),
        (code, bytes): (&Code, &[u8]),
        (held, operation): (&mut Held, &'static str),
    ) -> Result<(), PdfError> {
        let origins = &mut self.origins;
        if self.codes == 0 {
            let font = state.text.font.as_ref();
            let named = self.level.named.as_ref();
            let name = named
                .filter(|known| font.is_some_and(|shown| Rc::ptr_eq(shown, &known.font)))
                .map(|known| Rc::clone(&known.name));
            let last = origins.shows.last().and_then(|show| show.name.as_ref());
            if let Some(kept) = name.as_ref()
                && last.is_none_or(|other| !Rc::ptr_eq(other, kept))
            {
                held.take(u64::try_from(kept.len()).unwrap_or(u64::MAX), operation)?;
            }
            held.reserve(&mut origins.shows, 1, operation)?;
            origins.shows.push(Show {
                at: self.at,
                call: self.level.call,
                matrix: state.matrix,
                name,
                settings: state.text.clone(),
                text: matrix,
            });
        }
        let mut kept = [0; CODE];
        for (slot, byte) in kept.iter_mut().zip(bytes.iter().take(code.length)) {
            *slot = *byte;
        }
        let [_, _, _, _, across, down] = matrix.terms;
        held.reserve(&mut origins.of, 1, operation)?;
        origins.of.push(Origin {
            code: *code,
            index: self.codes,
            padded: kept,
            place: Point { across, down },
            show: origins.shows.len().saturating_sub(1),
        });
        self.codes = self.codes.saturating_add(1);
        Ok(())
    }

    /// Begins the text showing operation at `at`.
    pub(crate) const fn begin(&mut self, at: u64) {
        (self.at, self.codes) = (at, 0);
    }

    /// Enters the content of `form`, drawn by the operation at `at`; what [`Self::leave`] takes.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) where it does not fit.
    pub(crate) fn enter(
        &mut self,
        (at, form): (u64, Option<ObjectId>),
        (held, operation): (&mut Held, &'static str),
    ) -> Result<Level, PdfError> {
        let calls = &mut self.origins.calls;
        held.reserve(calls, 1, operation)?;
        let inner = Level {
            call: Some(calls.len()),
            ..Level::default()
        };
        calls.push(Call {
            at,
            form,
            within: self.level.call,
        });
        Ok(mem::replace(&mut self.level, inner))
    }

    /// The origins noted.
    pub(crate) fn finish(self) -> Origins {
        self.origins
    }

    /// Goes back to `outer`.
    pub(crate) fn leave(&mut self, outer: Level) {
        self.level = outer;
    }

    /// Follows the operator `name` of the graphics or text state, which gave `state`.
    pub(crate) fn state(&mut self, state: &State, name: &[u8], operands: &[Object]) {
        let level = &mut self.level;
        match name {
            b"q" => level.saved.push(level.named.clone()),
            b"Q" => {
                if let Some(kept) = level.saved.pop() {
                    level.named = kept;
                }
            }
            b"Tf" => {
                let key = operands.first().and_then(data::name);
                level.named = state
                    .text
                    .font
                    .as_ref()
                    .zip(key.filter(|given| given.len() <= text::NAME))
                    .map(|(font, given)| {
                        Rc::new(Named {
                            font: Rc::clone(font),
                            name: Rc::from(given),
                        })
                    });
            }
            _ => {}
        }
    }
}

/// An operator that shows text.
pub(crate) struct Show {
    /// Where its operation, operands first, begins in its content: the page's joined, a form's
    /// decoded.
    pub at: u64,
    /// The call whose content it is in; none for the page's.
    pub call: Option<usize>,
    /// From user space to displayed points.
    pub matrix: Matrix,
    /// A resource name of its font in the content it is in; none where only a caller, `gs` or a
    /// name too long named it.
    pub name: Option<Rc<[u8]>>,
    /// The text state.
    pub settings: Settings,
    /// The text matrix at its first code.
    pub text: Matrix,
}
