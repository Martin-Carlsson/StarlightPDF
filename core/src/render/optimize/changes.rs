//! What a save changes in streams and objects as it writes them: colour turned grey, then
//! images made smaller, then fonts subset (ISO 32000-2:2020, 8.9.5, 9.9, 10.4.2.2).

use alloc::sync::Arc;

use crate::PdfError;
use crate::overlay::{Data, Dictionary, Object, Overlay};
use crate::progress::Progress;
use crate::render::optimize::gray::Gray;
use crate::render::optimize::images::Images;
use crate::render::optimize::subset::Subset;
use crate::store::{Bounds, Store};
use crate::writer::{Body, Change, Rewrite};

/// The changes asked.
pub(crate) struct Changes {
    /// Colour turned grey.
    gray: Option<Gray>,
    /// Images made smaller.
    images: Option<Images>,
    /// Fonts subset.
    subset: Option<Subset>,
}

impl Changes {
    /// Stream `olds`, the one written then those merged into it, `entries` and `data`, grey,
    /// then resized, or resized; none where neither changes it.
    ///
    /// # Errors
    ///
    /// As [`Gray::change`], [`Gray::referred`], [`Images::size`] and [`Images::change`]:
    /// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) or
    /// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for entries or stored data that
    /// cannot be read, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit,
    /// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
    /// [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails,
    /// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when progress cancels,
    /// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed.
    fn coloured<'run>(
        &self,
        run: &Rewrite<'run>,
        olds: &[u32],
        entries: &Dictionary,
        data: &Data,
    ) -> Result<Option<(Dictionary, Body<'run>)>, PdfError> {
        // A copy Gray makes is drawn as the image it copies.
        let sources = self
            .gray
            .as_ref()
            .map_or_else(|| olds.to_vec(), |found| found.sources(run, olds));
        if let Some(found) = self.gray.as_ref() {
            // Samples turned grey are resized as they are; a space turned grey, after, as the
            // source's entries plan it, then referred to.
            let to = match self.images.as_ref() {
                Some(images) => images.size(run, &sources, entries)?,
                None => None,
            };
            let changed = match found.change(run, olds, (entries, data), to) {
                // One whose entries refer on without end stays as it is (7.3.10).
                Err(error) if error.is_unended() => None,
                other => other?,
            };
            if let Some((greyed, body)) = changed {
                let space = greyed
                    .iter()
                    .find(|pair| pair.0 == b"ColorSpace")
                    .map(|pair| pair.1.clone());
                let resized = if let Some(images) = self.images.as_ref()
                    && let Body::Kept(ref kept) = body
                {
                    images.change(run, &sources, (entries, &greyed), kept)?
                } else {
                    None
                };
                let made = resized.unwrap_or((greyed, body));
                return found
                    .referred(run, (olds, entries, space.as_ref()), made)
                    .map(Some);
            }
        }
        self.images.as_ref().map_or_else(
            || Ok(None),
            |found| found.change(run, &sources, (entries, entries), data),
        )
    }

    /// The changes to the document of `store` and `overlay`, walked in `bounds`: grey when `gray`,
    /// images coded as JPEG at `quality` and downsampled to `resolution`, fonts subset when
    /// `subset`; none when none is asked. `progress` may cancel.
    ///
    /// # Errors
    ///
    /// As [`Gray::new`], [`Images::new`] and [`Subset::new`]:
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit while turning
    /// grey, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
    /// [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails,
    /// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when progress cancels,
    /// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed.
    pub(crate) fn new(
        store: &Arc<Store>,
        bounds: &Bounds,
        overlay: &Arc<Overlay>,
        progress: Option<&dyn Progress>,
        (gray, quality, resolution, subset): (bool, Option<u8>, Option<u32>, bool),
    ) -> Result<Option<Self>, PdfError> {
        let images = Images::new((store, bounds), overlay, progress, (quality, resolution))?;
        let colour = if gray {
            Some(Gray::new((store, bounds), overlay, progress, quality)?)
        } else {
            None
        };
        let fonts = if subset {
            Subset::new((store, bounds), overlay, progress)?
        } else {
            None
        };
        Ok(
            (colour.is_some() || images.is_some() || fonts.is_some()).then_some(Self {
                gray: colour,
                images,
                subset: fonts,
            }),
        )
    }

    /// What changing object `old` depends on beside it, read in `bounds`: objects of other keys
    /// stay apart.
    pub(crate) fn owner(&self, bounds: &Bounds, old: u32) -> Option<u64> {
        self.gray.as_ref()?.owner(bounds, old)
    }
}

impl Change for Changes {
    fn change<'run>(
        &self,
        run: &Rewrite<'run>,
        olds: &[u32],
        entries: &Dictionary,
        data: &Data,
    ) -> Result<Option<(Dictionary, Body<'run>)>, PdfError> {
        let made = self.coloured(run, olds, entries, data)?;
        let Some(found) = self.subset.as_ref() else {
            return Ok(made);
        };
        // What it holds of fonts is tagged as subsets, as the fonts are.
        match made {
            Some((dictionary, body)) => {
                let tagged = found.tags(run, &dictionary)?;
                Ok(Some((tagged.unwrap_or(dictionary), body)))
            }
            None => found.change(run, olds, entries, data),
        }
    }

    fn merged(&self, kept: &dyn Fn(u32) -> Option<u32>) -> Result<(), PdfError> {
        self.subset
            .as_ref()
            .map_or(Ok(()), |found| found.merged(kept))
    }

    fn object(
        &self,
        run: &Rewrite<'_>,
        old: u32,
        object: &Object,
    ) -> Result<Option<Object>, PdfError> {
        let grey = match self.gray.as_ref() {
            Some(found) => found.object(run, old, object)?,
            None => None,
        };
        let Some(found) = self.subset.as_ref() else {
            return Ok(grey);
        };
        let tagged = found.object(run, old, grey.as_ref().unwrap_or(object))?;
        Ok(tagged.or(grey))
    }
}
