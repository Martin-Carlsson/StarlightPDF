//! Stamping text or an image on pages (ISO 32000-2:2020, 8.3.4, 14.8.2.2).
//!
//! Numbers are fixed point, [`SCALE`] units per point.

use alloc::sync::Arc;

#[cfg(feature = "rendering")]
use stringprep::tables::bidi_r_or_al;

use super::append::{Shared, Stamp};
use super::display::{Affine, Display, SCALE, fixed, product, turned};
use super::image::Picture;
#[cfg(feature = "rendering")]
use super::text::{Writer, hidden, named};
use super::{Page, find, tree};
use crate::drawing::DrawImageOptions;
#[cfg(feature = "rendering")]
use crate::drawing::DrawTextOptions;
use crate::edit::{Anchor, StampOptions};
use crate::input::Source;
#[cfg(feature = "rendering")]
use crate::overlay::fonts;
use crate::overlay::{Overlay, Reading};
use crate::part::Leaves;
use crate::progress::Progress;
use crate::sine::BITS;
use crate::store::{Objects, Store};
use crate::{ErrorCode, PdfError};

/// The operation errors name.
const STAMP: &str = "Document::stamp";

/// What is stamped.
enum Content {
    /// An image.
    Image(Box<Picture>),
    /// Text.
    #[cfg(feature = "rendering")]
    Text(Box<Writer>),
}

impl Content {
    /// That of `image` or `options`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::InvalidArgument`] for both text and an image or neither, [`ErrorCode::CapabilityMissing`] for text without rendering built in, [`ErrorCode::NotImplemented`] for text in an added font or from right to left, [`ErrorCode::Unsupported`] for a character that shows nothing, else as [`Picture::read`] and [`Writer::new`](super::text::Writer::new).
    fn new(
        (objects, overlay): (Objects<'_>, &Overlay),
        image: Option<&Source>,
        options: &StampOptions,
    ) -> Result<Self, PdfError> {
        match (image, options.text.is_empty()) {
            (Some(source), true) => {
                let drawn = DrawImageOptions {
                    height: options.height,
                    opacity: options.opacity,
                    width: options.width,
                    ..DrawImageOptions::default()
                };
                Picture::read(objects, source, &drawn)
                    .map(|picture| Self::Image(Box::new(picture)))
                    .map_err(|error| error.in_operation(STAMP))
            }
            (None, false) => {
                #[cfg(feature = "rendering")]
                {
                    if fonts::find(overlay, named(&options.font)).is_some() {
                        return Err(PdfError::new(ErrorCode::NotImplemented, STAMP));
                    }
                    if options.text.contains(bidi_r_or_al) {
                        return Err(PdfError::new(ErrorCode::NotImplemented, STAMP));
                    }
                    let drawn = DrawTextOptions {
                        color: options.color.clone(),
                        font: options.font.clone(),
                        font_size: options.font_size,
                        opacity: options.opacity,
                        text: options.text.clone(),
                        ..DrawTextOptions::default()
                    };
                    let writer = Writer::new(overlay, &drawn, STAMP)?;
                    if options.text.contains(hidden) {
                        return Err(PdfError::new(ErrorCode::Unsupported, STAMP));
                    }
                    Ok(Self::Text(Box::new(writer)))
                }
                #[cfg(not(feature = "rendering"))]
                {
                    let _: &Overlay = overlay;
                    Err(PdfError::new(ErrorCode::CapabilityMissing, STAMP))
                }
            }
            (Some(_), false) | (None, true) => {
                Err(PdfError::new(ErrorCode::InvalidArgument, STAMP))
            }
        }
    }
}

/// Where a stamp goes.
struct Placing {
    /// Where on the page.
    anchor: Anchor,
    /// From the edges it touches.
    margin: i128,
    /// The sine and cosine of its clockwise turn.
    turn: [i128; 2],
}

impl Placing {
    /// The `cm` operands that put a box of `width` and `height`, its top-left corner at 0, 0, on the
    /// page `shown`, turned about its centre (ISO 32000-2:2020, 8.3.3); `None` past the fixed-point
    /// range.
    fn place(&self, shown: &Display, [width, height]: [i128; 2]) -> Option<Affine> {
        let [wide, high] = shown.size;
        let near = |_side: i128, _length: i128| Some(self.margin);
        let middle = |side: i128, length: i128| side.checked_sub(length)?.checked_div(2);
        let far = |side: i128, length: i128| side.checked_sub(self.margin)?.checked_sub(length);
        let (across, down): (&Start<'_>, &Start<'_>) = match self.anchor {
            Anchor::Bottom => (&middle, &far),
            Anchor::BottomLeft => (&near, &far),
            Anchor::BottomRight => (&far, &far),
            Anchor::Center => (&middle, &middle),
            Anchor::Left => (&near, &middle),
            Anchor::Right => (&far, &middle),
            Anchor::Top => (&middle, &near),
            Anchor::TopLeft => (&near, &near),
            Anchor::TopRight => (&far, &near),
        };
        let left = across(product(wide, shown.unit)?, width)?;
        let top = down(product(high, shown.unit)?, height)?;
        let [sin, cos] = self.turn;
        let [x, y] = [width.checked_div(2)?, height.checked_div(2)?];
        // The centre stays; y goes down, so a growing angle turns clockwise.
        let moved_x = product(cos, x)?.checked_sub(product(sin, y)?)?;
        let moved_y = product(sin, x)?.checked_add(product(cos, y)?)?;
        Some([
            cos,
            sin,
            sin.checked_neg()?,
            cos,
            left.checked_add(x)?.checked_sub(moved_x)?,
            top.checked_add(y)?.checked_sub(moved_y)?,
        ])
    }
}

/// Where a box starts along a side of the page, given the lengths of both.
type Start<'placing> = dyn Fn(i128, i128) -> Option<i128> + 'placing;

/// Stamps the text of `options` or `image` on the pages they list, each as often as listed, all or
/// nothing; `progress` is told each.
///
/// # Errors
///
/// [`ErrorCode::InvalidArgument`] for a page past the last or a margin or angle not finite or too large, [`ErrorCode::Cancelled`] when `progress` cancels, [`ErrorCode::StaleHandle`] once the document changed; as [`Content::new`], [`Picture::append`], [`Writer::lines`](super::text::Writer::lines), [`Writer::append`](super::text::Writer::append), [`Leaves::next`] and [`find`].
pub(crate) fn stamp(
    (store, overlay): (&Arc<Store>, &Arc<Overlay>),
    image: Option<&Source>,
    progress: Option<&dyn Progress>,
    options: &StampOptions,
) -> Result<(), PdfError> {
    let objects = store.objects(STAMP);
    let invalid = || PdfError::new(ErrorCode::InvalidArgument, STAMP);
    let content = Content::new((objects, overlay), image, options)?;
    let [Some(margin), Some(degrees)] = [options.margin, options.degrees].map(fixed) else {
        return Err(invalid());
    };
    let placing = Placing {
        anchor: options.anchor,
        margin,
        turn: turned(degrees)
            .ok_or_else(invalid)?
            .map(|part| part.saturating_mul(SCALE) >> BITS),
    };
    let reading = Reading::new(overlay);
    let count =
        u32::try_from(tree::pages(objects, overlay)?).map_err(|_error| objects.malformed())?;
    let listed = options.pages.as_deref();
    if listed.is_some_and(|indices| indices.iter().any(|index| *index >= count)) {
        return Err(invalid());
    }
    let total = listed.map_or_else(
        || u64::from(count),
        |indices| u64::try_from(indices.len()).unwrap_or(u64::MAX),
    );
    if total == 0 {
        return Ok(());
    }
    let stage = Arc::new(reading.stage(store, STAMP)?);
    let mut shared = Shared::new(objects);
    // Walked once where every page is stamped.
    let mut leaves = if listed.is_none() {
        Some(Leaves::new(objects, overlay)?)
    } else {
        None
    };
    let every = listed.is_none().then_some(0..count);
    let indices = every
        .into_iter()
        .flatten()
        .chain(listed.unwrap_or_default().iter().copied());
    for (before, index) in (0_u64..).zip(indices) {
        let id = match leaves.as_mut() {
            Some(left) => left
                .next(objects, overlay)?
                .ok_or_else(|| objects.malformed())?,
            None => find(store, overlay, index)?.object(),
        };
        let stamped = Page::new(id, store, &stage);
        match content {
            Content::Image(ref picture) => picture.append(
                &stamped,
                [0, 0],
                Some(Stamp {
                    place: &|shown| placing.place(shown, picture.sides()),
                    shared: &mut shared,
                    under: options.under,
                }),
            )?,
            #[cfg(feature = "rendering")]
            Content::Text(ref writer) => {
                let first = u128::from(options.bates_start.unwrap_or(1));
                let text = options
                    .text
                    // Lines without characters have no box.
                    .trim_matches('\n')
                    .replace("{page}", &index.saturating_add(1).to_string())
                    .replace("{pages}", &count.to_string())
                    .replace("{bates}", &first.saturating_add(before.into()).to_string());
                let lines = writer.lines(objects, &store.hold(0, STAMP)?, &text)?;
                writer.append(
                    objects,
                    &stamped,
                    &lines,
                    Some(Stamp {
                        place: &|shown| placing.place(shown, lines.size()),
                        shared: &mut shared,
                        under: options.under,
                    }),
                )?;
            }
        }
        if progress.is_some_and(|told| !told.update(before.saturating_add(1), total)) {
            return Err(PdfError::new(ErrorCode::Cancelled, STAMP));
        }
    }
    reading.merge(&stage, STAMP)
}
