//! Where each image is drawn at its largest: all content walked with the matrix the renderer
//! keeps (ISO 32000-2:2020, 7.7.3.3, 8.9.5.1, 12.5.5).

use alloc::collections::BTreeMap;
use alloc::collections::btree_map::Entry;
use alloc::rc::Rc;
use alloc::sync::Arc;
use core::iter;

use crate::PdfError;
use crate::limits::reserved;
use crate::objects::ObjectId;
use crate::overlay::{Object, Overlay};
use crate::progress::Progress;
use crate::render::data::{self, Resolved};
use crate::render::fixed::Fixed;
use crate::render::geometry::{Matrix, Point};
use crate::render::interpret::Run;
use crate::render::interpret::state::{Fill, State};
use crate::render::job::Job;
use crate::render::math::hypotenuse;
use crate::render::optimize::counted;
use crate::render::optimize::walk::{
    self, Begun, Inheritance, Inherited, Keys, Memo, Scopes, Spanned, Via, Visit,
};
use crate::render::text::Font;
use crate::render::text::font::Code;
use crate::store::{Bounds, Held, Store};
use crate::writer::OPERATION;

/// Where each image is drawn.
pub(crate) struct Survey {
    /// Content that could not be read may draw some image larger.
    doubt: bool,
    /// What `uses` holds, taken from the memory budget.
    held: Held,
    /// The patterns and fonts given directly.
    keys: Keys,
    /// JPEG is asked, so images drawn past doubt may still be coded again.
    quality: bool,
    /// The resources of the content walked.
    scopes: Scopes,
    /// The size of a user space unit in points of the page walked (7.7.3.3).
    unit: Fixed,
    /// Each image's, by number.
    uses: BTreeMap<u32, Use>,
    /// Content walked, as what alone the images it draws and their sizes depend on: the Type 3
    /// font and the patterns it begins in, the key of its resources, whether colour may not be
    /// given, the linear terms of the matrices the streams that selected those patterns began
    /// with, of its matrix, the unit, and that font's size and horizontal scaling (8.7.3.3,
    /// 8.7.4.2, 9.4.4, 9.6.4).
    walked: Memo,
}

impl Survey {
    /// Adds a use of the image `id` drawn `across` by `down`, as a mask when `mask`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past the policy's objects,
    /// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) past the memory budget.
    fn add(
        &mut self,
        job: &Job<'_>,
        id: Option<ObjectId>,
        (across, down): (Fixed, Fixed),
        mask: bool,
    ) -> Result<(), PdfError> {
        let Some(found) = id else {
            return Ok(());
        };
        counted(job.objects, self.uses.len())?;
        let entry = match self.uses.entry(found.number) {
            Entry::Occupied(known) => known.into_mut(),
            Entry::Vacant(slot) => {
                self.held.take(reserved::<(u32, Use)>(1), OPERATION)?;
                slot.insert(Use::default())
            }
        };
        entry.across = entry.across.max(across);
        entry.down = entry.down.max(down);
        if mask {
            entry.mask = true;
        } else {
            entry.drawn = true;
        }
        Ok(())
    }

    /// Whether some use may not be measured.
    pub(crate) const fn doubted(&self) -> bool {
        self.doubt
    }

    /// The uses of image `number`; none where it is not drawn.
    pub(crate) fn get(&self, number: u32) -> Option<Use> {
        self.uses.get(&number).copied()
    }
}

impl Visit for Survey {
    const GLYPHS: bool = false;

    fn begin(&mut self, _run: &mut Run<'_, '_>) -> Result<(), PdfError> {
        Ok(())
    }

    fn contents(
        &mut self,
        _run: &Run<'_, '_>,
        _stream: &Resolved,
        _left: (&[State], &Begun),
    ) -> Result<(), PdfError> {
        Ok(())
    }

    fn doubt(&mut self) {
        self.doubt = true;
    }

    fn enter(
        &mut self,
        run: &Run<'_, '_>,
        (stream, resources): (&Resolved, &Resolved),
        (matrix, inherited): (Matrix, Option<Inherited>),
        via: Via,
    ) -> Result<bool, PdfError> {
        let Some(id) = stream.id() else {
            return Ok(false);
        };
        let state = &run.state;
        let text = &state.text;
        let none = Fixed::default();
        let [size, scale] = text
            .font
            .as_ref()
            .map_or([none; 2], |_font| [text.size, text.scale]);
        let [aa, bb, cc, dd, _, _] = matrix.terms;
        let terms = [aa, bb, cc, dd, self.unit, size, scale].map(Fixed::bits);
        let linear = |[ab, ba, cd, dc, _, _]: [Fixed; 6]| [ab, ba, cd, dc].map(Fixed::bits);
        let selecting = [&state.fill, &state.stroke].map(|paint| match *paint {
            Fill::Pattern(ref chosen) => chosen
                .parent
                .as_ref()
                .map_or([0; 4], |parent| linear(parent.matrix.terms)),
            Fill::None | Fill::Solid(_) => [0; 4],
        });
        let words = selecting.into_iter().flatten().chain(terms);
        let rest = iter::once(u64::from(run.locked_color)).chain(words.map(i64::cast_unsigned));
        let given = (id, resources, via);
        self.scopes
            .enter(run.job.objects, given, inherited, (&mut self.walked, rest))
    }

    fn image(
        &mut self,
        run: &Run<'_, '_>,
        found: &Resolved,
        _stencil: bool,
    ) -> Result<(), PdfError> {
        let job = run.job;
        let [aa, bb, cc, dd, _, _] = run.state.matrix.terms;
        let side = |across, down| hypotenuse(Point { across, down }).times(self.unit);
        let sides = (side(aa, bb), side(cc, dd));
        self.add(job, found.id(), sides, false)?;
        for key in [b"SMask".as_slice(), b"Mask"] {
            let mask = data::entry(job, found.value(), key)?;
            if matches!(*mask.value(), Object::Stream(..)) {
                self.add(job, mask.id(), sides, true)?;
            }
        }
        Ok(())
    }

    fn inline(&mut self, _run: &Run<'_, '_>, _name: &[u8]) -> Result<(), PdfError> {
        Ok(())
    }

    fn keys(&mut self) -> &mut Keys {
        &mut self.keys
    }

    fn leave(&mut self) {
        self.scopes.leave();
    }

    fn operator(
        &mut self,
        _run: &mut Run<'_, '_>,
        _name: &[u8],
        _operands: Option<&[Object]>,
    ) -> Result<(), PdfError> {
        Ok(())
    }

    fn page(
        &mut self,
        job: &Job<'_>,
        (id, page): (ObjectId, &Object),
        _inherited: &Rc<Inheritance>,
    ) -> Result<(), PdfError> {
        self.scopes.page(id);
        let unit = data::entry(job, page, b"UserUnit")?;
        self.unit = Fixed::from_object(unit.value())
            .filter(|size| *size > Fixed::default())
            .unwrap_or_else(|| Fixed::from_i64(1));
        Ok(())
    }

    fn shown(
        &mut self,
        _job: &Job<'_>,
        _font: &Font,
        _code: Option<&Code>,
    ) -> Result<(), PdfError> {
        Ok(())
    }

    fn spanned(&mut self, _spanned: Option<Spanned>) {}

    fn stopped(&self) -> bool {
        self.doubt && !self.quality
    }
}

/// How an image is drawn at its largest.
#[derive(Clone, Copy, Default)]
pub(crate) struct Use {
    /// The longest its first side is drawn, in points.
    pub across: Fixed,
    /// The longest its second side is drawn, in points.
    pub down: Fixed,
    /// It is drawn as an image.
    pub drawn: bool,
    /// It is the soft mask or mask of one (8.9.6, 11.6.5.3).
    pub mask: bool,
}

/// Where each image of the document of `store` and `overlay` is drawn, walked in `bounds` up
/// to doubt unless `quality`; `progress` may cancel.
///
/// # Errors
///
/// As [`walk::document`], content that cannot be read or is past a limit being doubt:
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when `progress` cancels,
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed,
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails.
pub(crate) fn survey(
    (store, bounds): (&Arc<Store>, &Bounds),
    overlay: &Arc<Overlay>,
    progress: Option<&dyn Progress>,
    quality: bool,
) -> Result<Survey, PdfError> {
    let hold = || store.hold(0, OPERATION);
    let mut found = Survey {
        doubt: false,
        held: hold()?,
        keys: Keys::new(hold()?),
        quality,
        scopes: Scopes::default(),
        unit: Fixed::default(),
        uses: BTreeMap::new(),
        walked: Memo::new(hold()?),
    };
    walk::document((store, bounds), overlay, progress, &mut found)?;
    // What only the walk needs goes before the file is written.
    (found.keys, found.walked) = (Keys::default(), Memo::default());
    Ok(found)
}
