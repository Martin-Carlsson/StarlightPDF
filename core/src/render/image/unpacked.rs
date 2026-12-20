//! Images as unfiltered data holds them, for the optimizer (7.4, 8.9.5).

use alloc::rc::Rc;

use crate::PdfError;
use crate::overlay::Object;
use crate::render::codec::{self, fax};
use crate::render::data::{self, Resolved};
use crate::render::fixed::Fixed;
use crate::render::image::cursor::{self, Cursor, Decoded};
use crate::render::image::samples::{self, Layout};
use crate::render::image::{Coding, Header, MISSIZED, Role, channels, fitted, flagged};
use crate::render::interpret::Run;
use crate::render::job::Job;

/// Where an image's rows come from.
enum Origin<'data> {
    /// A decoder that gives them in order.
    Cursor(Cursor<'data>),
    /// CCITT data, decoded as [`Rows::each`] reads it, the layout of its rows cut to the size the
    /// image declares, and whether the data is not of that size.
    Fax(fax::Coded, Layout, bool),
}

/// An image's rows, as unfiltered data holds them.
pub(crate) struct Rows<'data> {
    /// Where they come from.
    origin: Origin<'data>,
    /// Bytes per row.
    stride: usize,
    /// Its colours are YCC, which become RGB: samples per pixel, and the channel that is no colour.
    ycc: Option<(usize, Option<usize>)>,
}

impl Rows<'_> {
    /// Gives `each` rows 0 to `height` in order, as [`Self::row`] reads them, and the pixels their
    /// data holds whole. CCITT data's come as it is decoded, from row 0 again where it is decoded
    /// again.
    ///
    /// # Errors
    ///
    /// The first error of `each`, else as [`Self::row`], [`fax::Coded::rows`] and [`Job::warn`].
    pub(crate) fn each(
        &mut self,
        job: &Job<'_>,
        height: u32,
        each: &mut Take<'_>,
    ) -> Result<(), PdfError> {
        let mut raw = Vec::new();
        let Origin::Fax(ref coded, layout, missized) = self.origin else {
            // As CCITT data's rows.
            job.spend(u64::from(height).saturating_mul(fax::ROW_WORK))?;
            for index in 0..height {
                let present = self.row(job, index, &mut raw)?;
                each(index, &mut raw, present)?;
            }
            return Ok(());
        };
        let stride = self.stride;
        coded.rows(job, &mut |index, got| {
            raw.clear();
            raw.extend_from_slice(got.get(..stride).unwrap_or(got));
            each(index, &mut raw, layout.present(got.len()))
        })?;
        // After the rows, as where they are held whole.
        if missized {
            job.warn("8.9.5", MISSIZED)?;
        }
        Ok(())
    }

    /// Reads row `index` into `out`, of its bytes per row, 0 past its data; rows come in order.
    /// The pixels its data holds whole.
    ///
    /// # Errors
    ///
    /// As [`Cursor::seek`]: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for damaged JPEG data, CCITT data only [`Self::each`] reads or, under strict, damaged or short data, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter or coding feature, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
    pub(crate) fn row(
        &mut self,
        job: &Job<'_>,
        index: u32,
        out: &mut Vec<u8>,
    ) -> Result<u32, PdfError> {
        let Origin::Cursor(ref mut cursor) = self.origin else {
            return Err(job.objects.malformed());
        };
        cursor.seek(job, index)?;
        let got = cursor.row();
        let present = cursor.layout().present(got.len());
        out.clear();
        out.extend_from_slice(got.get(..self.stride).unwrap_or(got));
        out.resize(self.stride, 0);
        let Some((count, alpha)) = self.ycc else {
            return Ok(present);
        };
        let skipped = alpha.unwrap_or(usize::MAX);
        let at = |place: usize| place.saturating_add(usize::from(place >= skipped));
        for pixel in out.chunks_exact_mut(count.max(1)) {
            let mut raw = [0_u16; 3];
            for (place, slot) in raw.iter_mut().enumerate() {
                *slot = u16::from(pixel.get(at(place)).copied().unwrap_or(0));
            }
            samples::full_colour(&mut raw);
            for (place, value) in raw.into_iter().enumerate() {
                if let Some(slot) = pixel.get_mut(at(place)) {
                    *slot = u8::try_from(value).unwrap_or(u8::MAX);
                }
            }
        }
        Ok(present)
    }
}

/// Takes row `index`, of its bytes per row, and the pixels its data holds whole.
type Take<'take> = dyn FnMut(u32, &mut Vec<u8>, u32) -> Result<(), PdfError> + 'take;

/// An image's samples as unfiltered data holds them, read row by row (7.4, 8.9.5).
pub(crate) struct Unpacked<'data> {
    /// The channel of JPX data that is no colour (7.4.9).
    pub alpha: Option<usize>,
    /// Bits per sample.
    pub bits: u32,
    /// Columns.
    pub columns: u32,
    /// Samples per pixel.
    pub components: usize,
    /// Its colour space is the device space of its colours, not as its dictionary names it.
    pub device: bool,
    /// Rows.
    pub height: u32,
    /// The bytes it holds decoded whole, as lent, and its profile; 0 where read row by row.
    pub held: u64,
    /// JPX data, whose `Decode` counts only for a mask (7.4.9).
    pub jpx: bool,
    /// The `Matte` of the soft mask that channel is; empty: none (11.6.5.3).
    pub matte: Vec<i64>,
    /// That channel is opacity, by `SMaskInData`.
    pub opacity: bool,
    /// The ICC profile of JPX data, its colour space in place of the device one.
    pub profile: Option<Vec<u8>>,
    /// Its rows.
    pub rows: Rows<'data>,
    /// Bytes per row.
    pub stride: usize,
}

impl Unpacked<'_> {
    /// Takes how the colours of JPX data `made`, which `header` reads, are named, its channel
    /// beside them, and whether YCC becomes RGB (7.4.9, 8.9.5), as `coloured` reads them.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an object stream in an unknown filter, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
    fn coloured(
        &mut self,
        job: &Job<'_>,
        owner: &Object,
        (header, made): (&Header, &Decoded),
        profile: Option<Vec<u8>>,
    ) -> Result<(), PdfError> {
        let count = self.components;
        let inside = if matches!(*data::entry(job, owner, b"SMask")?.value(), Object::Null) {
            let kind = data::entry(job, owner, b"SMaskInData")?;
            Fixed::from_object(kind.value()).map_or(0, Fixed::floor)
        } else {
            0
        };
        let given = header.space.as_ref();
        let (alpha, colours) = channels(given, Some(made), (count, inside), true);
        let fitting = fitted(given, colours);
        let implied = made
            .space
            .as_ref()
            .is_some_and(|space| space.components() == colours);
        self.profile = profile.filter(|_bytes| fitting.is_none() && implied);
        self.device = fitting.is_none() && self.profile.is_none();
        self.alpha = alpha;
        self.opacity = alpha.is_some() && inside > 0;
        if self.opacity && (inside == 2 || made.premultiplied) {
            let most = u32::from(samples::largest(self.bits));
            self.matte = (0..colours)
                .map(|component| {
                    fitting.map_or(0, |space| {
                        let [low, _] = space.default_decode(component, most);
                        low.floor()
                    })
                })
                .collect();
        }
        if fitting.is_none() && colours == 3 && made.ycc && self.bits == 8 {
            self.rows.ycc = Some((count, alpha));
        }
        Ok(())
    }
}

/// As [`unpacked`]; CCITT data is decoded only as [`Rows::each`] reads it where `by_rows`.
///
/// # Errors
///
/// As [`unpacked`].
fn opened<'doc>(
    run: &mut Run<'_, 'doc>,
    image: &Resolved,
    soft: bool,
    by_rows: bool,
) -> Result<Unpacked<'doc>, PdfError> {
    let job = run.job;
    let owner = image.value();
    let role = if flagged(job, owner, b"ImageMask")? {
        Role::Cutout
    } else if soft {
        Role::Soft
    } else {
        Role::Colour
    };
    let opened = data::coded(job, image)?;
    let header = Header::read(run, owner, opened.image, role)?;
    let open = || data::coded(job, image).map(|found| found.data);
    let mut first = opened.data;
    let (mut profile, mut decoded, mut lent) = (None, None, 0);
    let origin = match header.coding {
        Coding::Plain => {
            let layout = header.declared.ok_or_else(|| job.objects.malformed())?;
            Origin::Cursor(Cursor::plain(layout, first, None))
        }
        Coding::Dct => {
            // Its own, as the rows outlive `open`'s borrow.
            let again = || data::coded(job, image).map(|found| found.data);
            Origin::Cursor(Cursor::jpeg(job, &again, &header.parameters, None)?)
        }
        Coding::Fax if by_rows => {
            let read = data::shared(job, &mut *first, &open, codec::readable(job))?;
            let size = header.size();
            let coded = fax::Coded::new(job, read, &header.parameters, size)?;
            let [_, height] = size;
            let mut layout = Layout::new(job, [coded.columns(), height], 1, 1)?;
            let missized = header.sized(&mut layout);
            Origin::Fax(coded, layout, missized)
        }
        Coding::Fax | Coding::Jbig2 | Coding::Jpx => {
            let held = header.held(job, header.size(), (&mut *first, &open))?;
            if let Some(codec::Implied::Profile(ref bytes)) = held.implied {
                profile = Some(bytes.clone());
            }
            let made = Rc::new(header.made(job, held)?);
            lent = cursor::held_size(Some(&made));
            job.lend(&made, lent)?;
            let rows = Cursor::decoded(&made);
            decoded = Some(made);
            Origin::Cursor(rows)
        }
    };
    let layout = match origin {
        Origin::Cursor(ref cursor) => cursor.layout(),
        Origin::Fax(_, layout, _) => layout,
    };
    let size = [layout.columns, layout.height];
    let read = Layout::new(job, size, layout.components, layout.bits)?;
    let jpx = header.coding == Coding::Jpx;
    let mut found = Unpacked {
        alpha: None,
        bits: read.bits,
        columns: read.columns,
        components: read.components,
        device: role == Role::Colour && header.space.is_none(),
        height: read.height,
        held: lent,
        jpx,
        matte: Vec::new(),
        opacity: false,
        profile: None,
        rows: Rows {
            origin,
            stride: read.stride,
            ycc: None,
        },
        stride: read.stride,
    };
    if let Some(made) = decoded
        .as_deref()
        .filter(|_made| jpx && role == Role::Colour)
    {
        found.coloured(job, owner, (&header, made), profile)?;
        let kept = found.profile.as_ref().map_or(0, Vec::len);
        found.held = found
            .held
            .saturating_add(u64::try_from(kept).unwrap_or(u64::MAX));
    }
    Ok(found)
}

/// The samples of the image `image`, a soft mask when `soft`, as unfiltered data holds them, held
/// whole only where its decoder gives them so; YCC that JPX data implies becomes RGB.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged image, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter or coding feature, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
pub(crate) fn unpacked<'doc>(
    run: &mut Run<'_, 'doc>,
    image: &Resolved,
    soft: bool,
) -> Result<Unpacked<'doc>, PdfError> {
    opened(run, image, soft, false)
}

/// As [`opened`], `by_rows`.
///
/// # Errors
///
/// As [`unpacked`].
pub(crate) fn unpacked_by_rows<'doc>(
    run: &mut Run<'_, 'doc>,
    image: &Resolved,
    soft: bool,
) -> Result<Unpacked<'doc>, PdfError> {
    opened(run, image, soft, true)
}
