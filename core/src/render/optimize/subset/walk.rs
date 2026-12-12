//! The glyphs each embedded program shows: all content walked as the renderer reads its text
//! (ISO 32000-2:2020, 9.4.3, 9.6.5.4, 12.5.5, 12.7.4.3).

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::rc::Rc;
use alloc::sync::Arc;
use core::iter;

use crate::PdfError;
use crate::objects::ObjectId;
use crate::overlay::{Object, Overlay};
use crate::progress::Progress;
use crate::render::data::Resolved;
use crate::render::geometry::Matrix;
use crate::render::interpret::Run;
use crate::render::interpret::state::State;
use crate::render::job::Job;
use crate::render::optimize::subset::program;
use crate::render::optimize::walk::{
    self, Begun, Inheritance, Inherited, Keys, Memo, Scopes, Spanned, Via, Visit,
};
use crate::render::optimize::{counted, kept};
use crate::render::text::Font;
use crate::render::text::font::Code;
use crate::store::{Bounds, Objects, Store};
use crate::writer::OPERATION;

/// What the walk finds.
#[derive(Default)]
struct Found {
    /// Content that could not be read may show any glyph.
    doubt: bool,
    /// What is walked is a form field's appearance (12.7.4.3).
    field: bool,
    /// The patterns and fonts given directly.
    keys: Keys,
    /// The resources whose fonts were listed, by the number of the object holding them and the
    /// generation they are referred to by, none where given directly (7.7.3.4).
    listed: BTreeSet<(u32, Option<u16>)>,
    /// The resources of the content walked.
    scopes: Scopes,
    /// The glyphs shown of each program the content walked shows or its resources list.
    used: Used,
    /// Content walked, by stream number, the key of its resources, the font and the patterns it
    /// begins in, whether as a field's and whether colour may not be given there, of which alone
    /// the glyphs it shows depend (8.7.3.3, 8.7.4.2, 8.10.1, 9.6.4).
    walked: Memo,
    /// The programs that stay whole, by number.
    whole: BTreeSet<u32>,
}

impl Found {
    /// Keeps whole the programs of the fonts of the form's resources.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) or
    /// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an object it cannot read,
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or the policy's
    /// objects, [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails,
    /// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
    /// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
    /// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) from pacing.
    fn form(&mut self, objects: Objects<'_>, overlay: &Overlay) -> Result<(), PdfError> {
        let trailer = Object::Dictionary(overlay.trailer(objects)?);
        let catalog = overlay.entry(objects, &trailer, b"Root")?;
        let form = overlay.entry(objects, &catalog, b"AcroForm")?;
        let resources = overlay.entry(objects, &form, b"DR")?;
        self.held(objects, overlay, &resources)
    }

    /// Keeps whole the programs of the fonts of `resources`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) or
    /// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an object it cannot read,
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or the policy's
    /// objects, [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails,
    /// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
    /// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
    /// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) from pacing.
    fn held(
        &mut self,
        objects: Objects<'_>,
        overlay: &Overlay,
        resources: &Object,
    ) -> Result<(), PdfError> {
        let Object::Dictionary(fonts) = overlay.entry(objects, resources, b"Font")? else {
            return Ok(());
        };
        for (_, listed) in fonts {
            let font = overlay.direct(objects, listed)?;
            if let Some(id) = program(objects, overlay, &font)? {
                counted(objects, self.whole.len())?;
                let _new: bool = self.whole.insert(id.number);
            }
        }
        Ok(())
    }

    /// Notes the programs of the fonts of `resources`, held as `holder` keys them in
    /// [`Self::listed`] where given, once per holder; one that cannot be read stays whole.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past the policy's objects,
    /// else reading a font: [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when
    /// memory runs out, [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails,
    /// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when progress cancels,
    /// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed.
    fn list(
        &mut self,
        objects: Objects<'_>,
        overlay: &Overlay,
        (resources, holder): (&Object, Option<(u32, Option<u16>)>),
    ) -> Result<(), PdfError> {
        if let Some(key) = holder {
            counted(objects, self.listed.len())?;
            if !self.listed.insert(key) {
                return Ok(());
            }
        }
        let Some(Object::Dictionary(fonts)) = kept(overlay.entry(objects, resources, b"Font"))?
        else {
            return Ok(());
        };
        for (_, listed) in fonts {
            let read = overlay
                .direct(objects, listed)
                .and_then(|font| program(objects, overlay, &font));
            if let Some(id) = kept(read)?.flatten() {
                counted(objects, self.used.len())?;
                let _glyphs: &mut BTreeSet<u32> = self.used.entry(id.number).or_default();
            }
        }
        Ok(())
    }
}

impl Visit for Found {
    const GLYPHS: bool = true;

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
        (_matrix, inherited): (Matrix, Option<Inherited>),
        via: Via,
    ) -> Result<bool, PdfError> {
        let job = run.job;
        let Some(id) = stream.id() else {
            return Ok(false);
        };
        match via {
            Via::Appearance(_) => self.field = false,
            Via::Field(_) => {
                self.field = true;
                self.held(job.objects, &job.overlay, resources.value())?;
            }
            Via::Glyph | Via::Mask | Via::Resource(_) => {}
        }
        let rest = [self.field, run.locked_color].map(u64::from);
        let given = (id, resources, via);
        let fresh = self
            .scopes
            .enter(job.objects, given, inherited, (&mut self.walked, rest))?;
        // A field's fonts stay whole (12.7.4.3).
        if fresh && !self.field {
            let holder = resources
                .id()
                .map(|found| (found.number, Some(found.generation)));
            self.list(job.objects, &job.overlay, (resources.value(), holder))?;
        }
        Ok(fresh)
    }

    fn image(
        &mut self,
        _run: &Run<'_, '_>,
        _found: &Resolved,
        _stencil: bool,
    ) -> Result<(), PdfError> {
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
        (id, _page): (ObjectId, &Object),
        inherited: &Rc<Inheritance>,
    ) -> Result<(), PdfError> {
        self.field = false;
        self.scopes.page(id);
        let referred = inherited.referred.map(|found| found.generation);
        let held = Some((inherited.holder, referred)).filter(|found| found.0 != 0);
        self.list(job.objects, &job.overlay, (&inherited.resources, held))
    }

    fn shown(&mut self, job: &Job<'_>, font: &Font, code: Option<&Code>) -> Result<(), PdfError> {
        let Some(shown) = code else {
            // A field's program, or one whose codes cannot be read, stays whole.
            if let Some(number) = font
                .file()
                .filter(|_number| self.field || !font.is_readable())
            {
                let _new: bool = self.whole.insert(number);
            }
            return Ok(());
        };
        let Some((number, glyph)) = font.glyph(shown) else {
            if let Some(number) = font.file() {
                let _new: bool = self.whole.insert(number);
            }
            return Ok(());
        };
        counted(job.objects, self.used.len())?;
        let glyphs = self.used.entry(number).or_default();
        // Each glyph 9.6.5.4 lets a viewer choose for the code.
        for found in iter::once(glyph.unwrap_or(0)).chain(font.alternates(shown)) {
            counted(job.objects, glyphs.len())?;
            let _new: bool = glyphs.insert(found);
        }
        Ok(())
    }

    fn spanned(&mut self, _spanned: Option<Spanned>) {}

    fn stopped(&self) -> bool {
        self.doubt
    }
}

/// The glyphs shown of each program met, by the number of its stream; empty for one only listed.
pub(super) type Used = BTreeMap<u32, BTreeSet<u32>>;

/// The glyphs shown of each program of the document of `store` and `overlay`, walked in
/// `bounds`, and the programs that stay whole; none when some content cannot be read. `progress`
/// may cancel.
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when progress cancels,
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed; content
/// that cannot be read or is past a limit gives none.
pub(super) fn glyphs(
    (store, bounds): (&Arc<Store>, &Bounds),
    overlay: &Arc<Overlay>,
    progress: Option<&dyn Progress>,
) -> Result<Option<(Used, BTreeSet<u32>)>, PdfError> {
    let mut found = Found::default();
    // The form's resources, which its fields' `DA` name, stay whole (12.7.4.3).
    if kept(found.form(store.objects(OPERATION), overlay))?.is_none() {
        return Ok(None);
    }
    walk::document((store, bounds), overlay, progress, &mut found)?;
    Ok((!found.doubt).then_some((found.used, found.whole)))
}
