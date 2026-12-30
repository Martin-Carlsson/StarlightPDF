//! Images written smaller: downsampled where drawn above a resolution, coded as JPEG at a quality
//! (ISO 32000-2:2020, 7.4.8, 8.9.5).

use alloc::sync::Arc;

use crate::overlay::{Data, Dictionary, Object, Overlay};
use crate::progress::Progress;
use crate::render::data;
use crate::render::fixed::Fixed;
use crate::render::image::{floored, unpacked};
use crate::render::optimize::gray::run_on;
use crate::render::optimize::resample::{
    Coding, JPEG_SIDE, Resampled, Sampled, Whole, deflated, jpeg_quality, opaque, soft,
};
use crate::render::optimize::survey::{self, Survey, Use};
use crate::render::optimize::walk::within;
use crate::render::optimize::{kept, readable};
use crate::store::{Bounds, Objects, Store};
use crate::stream;
use crate::writer::{Body, OBJECT, Rewrite, digits, external, since, size};
use crate::{ErrorCode, PdfError};

/// `[/ICCBased ` and `]` around a profile's reference.
const ICC: u64 = 12;

/// `/BitsPerComponent 16/ColorSpace /DeviceCMYK`: the most bytes the entries written for JPX data
/// take (7.4.9).
const JPX_ENTRIES: u64 = 43;

/// Points an inch.
const POINTS: i128 = 72;

/// `/SMask ` before a soft mask's reference.
const SMASK: u64 = 7;

/// Added before a side's pixels are rounded down: a whole less 2 to the -16, so that what fixed
/// point misses by a little is not a pixel more.
const UP: i128 = 0xFFFF_0000;

/// An image as its JPX, CCITT or JBIG2 data decodes.
struct Decoded<'run> {
    /// The most bytes its `space` adds written beside a device space's name.
    beside: u64,
    /// What it holds.
    found: Image,
    /// The soft mask its opacity is, where its data holds it, read where resized (7.4.9).
    mask: Mask,
    /// Its data holds its opacity (7.4.9).
    opacity: bool,
    /// The space of JPX data's colours where the dictionary's does not stand.
    space: Option<Object>,
    /// Its data, read whole.
    whole: Whole<'run>,
}

/// What an image's dictionary says.
#[derive(Clone, Copy)]
struct Image {
    /// Bits a sample; 0: as JPX data has it.
    bits: u8,
    /// Samples a pixel; 0: as JPX data has it.
    components: u8,
    /// It or its soft mask has a matte, which needs both of a size (11.6.5.3).
    matte: bool,
    /// Its samples must stay those there are: indexed or masked by colour keys (8.6.6.3,
    /// 8.9.6.4).
    nearest: bool,
    /// Its columns and rows.
    size: [u32; 2],
}

/// The images of a document and how they are made smaller.
pub(crate) struct Images {
    /// The changes.
    overlay: Arc<Overlay>,
    /// The JPEG quality.
    quality: Option<u8>,
    /// The most pixels an inch.
    resolution: Option<u32>,
    /// Where each is drawn.
    survey: Survey,
}

impl Images {
    /// The image `entries` and `data`, of objects `olds`, planned as the source's entries `from`
    /// say, downsampled, coded as JPEG or both, as is shortest, where that is shorter; none where
    /// it stays.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] or [`ErrorCode::Unsupported`] for its entries or stored data that cannot be read, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] when the source fails, [`ErrorCode::Cancelled`] when progress cancels, [`ErrorCode::StaleHandle`] once the document changed; samples it cannot decode leave it as it is.
    pub(crate) fn change<'run>(
        &self,
        run: &Rewrite<'run>,
        olds: &[u32],
        (from, entries): (&Dictionary, &Dictionary),
        data: &Data,
    ) -> Result<Option<(Dictionary, Body<'run>)>, PdfError> {
        let Some((used, mut found, size)) = self.planned(run, olds, from)? else {
            return Ok(None);
        };
        let resized = size != found.size;
        if !resized && self.quality.is_none() {
            return Ok(None);
        }
        let (objects, overlay) = (run.objects, run.overlay);
        // Gray kept these 1-bit samples as indices of an Indexed table: averaged to 8 bits they
        // would pass it (8.6.6.3).
        if found.bits == 1
            && !found.nearest
            && image(objects, overlay, entries)?.is_some_and(|greyed| greyed.nearest)
        {
            return Ok(None);
        }
        let filters = match stream::filters(objects, overlay, entries) {
            Err(error) if error.code() == ErrorCode::Malformed => return Ok(None),
            other => other?,
        };
        let last = filters.last().map(|filter| filter.0.as_slice());
        let jpx = last == Some(b"JPXDecode".as_slice());
        let own = if jpx || matches!(last, Some(b"CCITTFaxDecode" | b"JBIG2Decode")) {
            let to = resized.then_some(size);
            let Some(made) = self.decoded(run, (entries, data), (found, jpx, to))? else {
                return Ok(None);
            };
            found = made.found;
            Some(made)
        } else if self.refused(run, (entries, data), used.drawn)? {
            return Ok(None);
        } else {
            None
        };
        let quality = self.level(run, (&used, &found, size), (data, &filters))?;
        if !resized && quality.is_none() {
            return Ok(None);
        }
        let stored = stream::length(objects, data.clone())?;
        let (space, mut beside, whole, (opacity, held)) =
            own.map_or((None, 0, None, (false, None)), |made| {
                (
                    made.space,
                    made.beside,
                    Some(made.whole),
                    (made.opacity, made.mask),
                )
            });
        // Opacity in JPX data becomes a soft mask of the image's size (11.6.5.2).
        let mask = if opacity {
            let Some((stream, cost)) = self.masked(run, (entries, data), held)? else {
                return Ok(None);
            };
            beside = beside.saturating_add(SMASK).saturating_add(cost);
            Some(stream)
        } else {
            None
        };
        // 1-bit samples averaged are kept as 8-bit, so that thin lines stay (8.9.5).
        let depth = if resized && found.bits == 1 && !found.nearest {
            8
        } else {
            found.bits
        };
        let source = Sampled {
            bits: found.bits,
            components: found.components,
            data: data.clone(),
            depth,
            filters,
            from: found.size,
            nearest: found.nearest,
            objects,
            overlay: Arc::clone(&self.overlay),
            progress: run.progress,
            to: size,
            whole,
        };
        let given = (objects, run.progress);
        let mut made = Resampled::new(source, (found.components, depth, None), size, given);
        // An image resized may also be coded again losslessly, with Flate from PDF 1.2 (7.4.4).
        let lossless = if resized {
            Coding::lossless(since(run.version, 2), u64::from(size[0]))
        } else {
            &[]
        };
        let shape = (found.components, depth);
        let columns = u64::from(size[0]);
        let codings: Vec<(Coding, u64)> = quality
            .map(Coding::Jpeg)
            .into_iter()
            .chain(lossless.iter().copied())
            .map(|coding| (coding, coding.beside(columns, shape)))
            .collect();
        let most = stored.saturating_add(digits(stored)).saturating_sub(beside);
        let Some(length) = kept(made.shortest(&codings, most))?.flatten() else {
            return Ok(None);
        };
        let coding = made.coding;
        let parts = (space.as_ref(), mask.as_ref());
        let depths = (jpx, depth != found.bits);
        let changed = written(entries, size, coding, (depths, shape), parts);
        Ok(Some((changed, Body::Made(length, Box::new(made)))))
    }

    /// The image `found`, of `entries` and `data`, as its data decodes, JPX when `jpx`, else CCITT
    /// or JBIG2, its opacity a soft mask resized `to` where given. None for one that stays: of
    /// another size than its dictionary's, or one whose data holds an ICC profile before PDF 1.3
    /// or opacity before 1.4 (7.4.6, 7.4.7, 7.4.9, 8.6.5.5, 11.6.5.2).
    ///
    /// # Errors
    ///
    /// As [`Whole::read`], but for data it cannot decode or past a limit, which leaves it as it is: [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] when the source fails, [`ErrorCode::Cancelled`] when progress cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn decoded<'run>(
        &self,
        run: &Rewrite<'run>,
        (entries, data): (&Dictionary, &Data),
        (found, jpx, to): (Image, bool, Option<[u32; 2]>),
    ) -> Result<Option<Decoded<'run>>, PdfError> {
        let mut whole = Whole {
            alpha: None,
            image: Object::Stream(entries.clone(), Box::new(data.clone())),
            opacity: false,
            overlay: Arc::clone(&self.overlay),
            premultiplied: false,
            progress: run.progress,
        };
        // Resized, it changes: its soft mask is read as it decodes, not decoded again (11.6.5.2).
        let read = whole.read(run.objects, |job, mut unpacked| {
            let mask = if unpacked.opacity && to.is_some() {
                opaque(job, &mut unpacked, to)?
            } else {
                None
            };
            Ok((
                (unpacked.alpha, unpacked.bits, unpacked.components),
                (
                    unpacked.device,
                    unpacked.opacity,
                    !unpacked.matte.is_empty(),
                ),
                (unpacked.profile, [unpacked.columns, unpacked.height], mask),
            ))
        });
        let Some(((alpha, depth, count), (device, opacity, premultiplied), (profile, size, mask))) =
            kept(read)?
        else {
            return Ok(None);
        };
        let colours = count.saturating_sub(usize::from(alpha.is_some()));
        let (Ok(bits @ (1 | 2 | 4 | 8 | 16)), Ok(components)) =
            (u8::try_from(depth), u8::try_from(colours))
        else {
            return Ok(None);
        };
        let named = if jpx && device {
            let Some(name) = device_name(usize::from(components)) else {
                return Ok(None);
            };
            Some(name)
        } else {
            None
        };
        let fits = if jpx {
            named.is_some() || profile.is_some() || components == found.components
        } else {
            (bits, components) == (found.bits, found.components)
        };
        // ICCBased is PDF 1.3, a soft mask 1.4.
        let late =
            (profile.is_some() && !since(run.version, 3)) || (opacity && !since(run.version, 4));
        if !fits || late || size != found.size || (opacity && to.is_some() && mask.is_none()) {
            return Ok(None);
        }
        // A profile's components are its colours', which the renderer checked against it.
        let (space, mut beside) = profile.map_or_else(
            || (named.map(|name| Object::Name(name.to_vec())), 0),
            |bytes| {
                let counted = vec![(b"N".to_vec(), Object::Integer(i64::from(components)))];
                let (stream, cost) = added(counted, bytes);
                let based = vec![Object::Name(b"ICCBased".to_vec()), stream];
                (Some(Object::Array(based)), ICC.saturating_add(cost))
            },
        );
        if jpx {
            beside = beside.saturating_add(JPX_ENTRIES);
        }
        whole.alpha = alpha;
        whole.opacity = opacity;
        whole.premultiplied = premultiplied;
        Ok(Some(Decoded {
            beside,
            found: Image {
                bits,
                components,
                ..found
            },
            mask,
            opacity,
            space,
            whole,
        }))
    }

    /// The JPEG quality `found`, drawn as `used`, its data and filters `read`, is coded at
    /// resized to `size`, as [`jpeg_quality`] gives it; none where it stays lossless.
    ///
    /// # Errors
    ///
    /// As [`jpeg_quality`]: [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] when the source fails.
    fn level(
        &self,
        run: &Rewrite<'_>,
        (used, found, size): (&Use, &Image, [u32; 2]),
        read: (&Data, &[(Vec<u8>, Object)]),
    ) -> Result<Option<u8>, PdfError> {
        let codable = found.bits == 8
            && matches!(found.components, 1 | 3 | 4)
            && !found.nearest
            && used.drawn
            && !used.mask
            && size.iter().all(|side| *side <= JPEG_SIDE);
        if !codable {
            return Ok(None);
        }
        let asked = (self.quality, true, size != found.size);
        jpeg_quality((run.objects, run.overlay), read, asked)
    }

    /// The soft mask the opacity in the JPX data of the image `entries` and `data` is: `held`, else
    /// read at its size; and the most bytes it takes written. None where it cannot be read
    /// (11.6.5.2).
    ///
    /// # Errors
    ///
    /// Reading it as [`soft`]: [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] when the source fails, [`ErrorCode::Cancelled`] when progress cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn masked(
        &self,
        run: &Rewrite<'_>,
        (entries, data): (&Dictionary, &Data),
        held: Mask,
    ) -> Result<Option<(Object, u64)>, PdfError> {
        let read = if held.is_some() {
            held
        } else {
            let image = Object::Stream(entries.clone(), Box::new(data.clone()));
            let given = (run.objects, run.progress);
            kept(soft(given, &self.overlay, &image, None))?.flatten()
        };
        Ok(read.map(|(levels, samples)| added(levels, samples)))
    }

    /// How the images of the document of `store` and `overlay`, walked in `bounds`, are made
    /// smaller at `quality` and `resolution`; none when neither is asked. `progress` may cancel.
    ///
    /// # Errors
    ///
    /// As [`survey::survey`]: [`ErrorCode::Cancelled`] when `progress` cancels, [`ErrorCode::StaleHandle`] once the document changed, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] when the source fails.
    pub(crate) fn new(
        (store, bounds): (&Arc<Store>, &Bounds),
        overlay: &Arc<Overlay>,
        progress: Option<&dyn Progress>,
        (quality, resolution): (Option<u8>, Option<u32>),
    ) -> Result<Option<Self>, PdfError> {
        if quality.is_none() && resolution.is_none() {
            return Ok(None);
        }
        Ok(Some(Self {
            overlay: Arc::clone(overlay),
            quality,
            resolution,
            survey: survey::survey((store, bounds), overlay, progress, quality.is_some())?,
        }))
    }

    /// The largest use of the image `entries`, of objects `olds`, what its dictionary says and
    /// the columns and rows it becomes; none for a stream that is no image drawn.
    ///
    /// # Errors
    ///
    /// Reading its entries as [`image`]: [`ErrorCode::LimitExceeded`] past a limit, but for a reference that does not end, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] when the source fails.
    fn planned(
        &self,
        run: &Rewrite<'_>,
        olds: &[u32],
        entries: &Dictionary,
    ) -> Result<Option<(Use, Image, [u32; 2])>, PdfError> {
        // Merged copies are one image: its largest use is theirs.
        let Some(used) =
            olds.iter()
                .filter_map(|&old| self.survey.get(old))
                .reduce(|one, other| Use {
                    across: one.across.max(other.across),
                    down: one.down.max(other.down),
                    drawn: one.drawn || other.drawn,
                    mask: one.mask || other.mask,
                })
        else {
            return Ok(None);
        };
        // One whose entries cannot be read stays as it is.
        let Some(found) = readable(image(run.objects, run.overlay, entries))?.flatten() else {
            return Ok(None);
        };
        let size = match self.resolution {
            Some(resolution) if !self.survey.doubted() && !found.matte => [
                pixels(used.across, resolution).min(found.size[0]),
                pixels(used.down, resolution).min(found.size[1]),
            ],
            Some(_) | None => found.size,
        };
        Ok(Some((used, found, size)))
    }

    /// Whether the renderer refuses the samples of the image `entries` and `data` of `run`, read
    /// as an image where `drawn`, else as a soft mask: one it does not draw stays, drawn no more
    /// (8.9.5, 11.6.5.2).
    ///
    /// # Errors
    ///
    /// Reading its samples: [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] when the source fails, [`ErrorCode::Cancelled`] when progress cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn refused(
        &self,
        run: &Rewrite<'_>,
        (entries, data): (&Dictionary, &Data),
        drawn: bool,
    ) -> Result<bool, PdfError> {
        let image = Object::Stream(entries.clone(), Box::new(data.clone()));
        let read = within(run.objects, &self.overlay, run.progress, |job| {
            run_on(job, &Object::Null, |inside| {
                let made = data::made(job, image, None)?;
                unpacked(inside, &made, !drawn).map(drop)
            })
        });
        Ok(kept(read)?.is_none())
    }

    /// The columns and rows the image `entries`, of objects `olds`, is downsampled to; none for
    /// one that keeps its size.
    ///
    /// # Errors
    ///
    /// As [`Self::planned`]: [`ErrorCode::LimitExceeded`] past a limit, but for a reference that does not end, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] when the source fails.
    pub(crate) fn size(
        &self,
        run: &Rewrite<'_>,
        olds: &[u32],
        entries: &Dictionary,
    ) -> Result<Option<[u32; 2]>, PdfError> {
        Ok(self
            .planned(run, olds, entries)?
            .and_then(|(_, found, size)| (size != found.size).then_some(size)))
    }
}

/// A soft mask's entries and samples.
type Mask = Option<(Dictionary, Vec<u8>)>;

/// The stream of `entries` and `bytes` an image adds, deflated where smaller, and the most bytes
/// it takes written (7.3.8, 7.4.4).
fn added(mut entries: Dictionary, bytes: Vec<u8>) -> (Object, u64) {
    let data = deflated(&bytes).map_or(bytes, |packed| {
        entries.push((b"Filter".to_vec(), Object::Name(b"FlateDecode".to_vec())));
        packed
    });
    let length = size(data.len());
    let mut listed = entries.clone();
    listed.push((
        b"Length".to_vec(),
        Object::Integer(i64::try_from(length).unwrap_or(i64::MAX)),
    ));
    // Spaced wider than the writer spaces it.
    let mut text = String::new();
    Object::Dictionary(listed).syntax(&mut text);
    let cost = OBJECT
        .saturating_add(size(text.len()))
        .saturating_add(length);
    (
        Object::Stream(entries, Box::new(Data::Bytes(Arc::from(data)))),
        cost,
    )
}

/// The device space of `count` colours (8.6.4).
pub(super) const fn device_name(count: usize) -> Option<&'static [u8]> {
    match count {
        1 => Some(b"DeviceGray"),
        3 => Some(b"DeviceRGB"),
        4 => Some(b"DeviceCMYK"),
        _ => None,
    }
}

/// What the dictionary `entries` says of its image; none for a stream that is no image this
/// changes, or a stencil mask, whose thin lines fewer 1-bit samples would lose (8.9.5, 8.9.6.2).
///
/// # Errors
///
/// Reading its entries, as [`space`]: [`ErrorCode::Malformed`] or [`ErrorCode::Unsupported`] for an object it cannot read, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] when the source fails.
fn image(
    objects: Objects<'_>,
    overlay: &Overlay,
    entries: &Dictionary,
) -> Result<Option<Image>, PdfError> {
    let dictionary = Object::Dictionary(entries.clone());
    let entry = |key: &[u8]| overlay.entry(objects, &dictionary, key);
    // External data is not this stream's to change (7.3.8.2).
    if !matches!(entry(b"Subtype")?, Object::Name(ref name) if name == b"Image")
        || external(objects, overlay, entries)?
    {
        return Ok(None);
    }
    let side = |key: &[u8]| -> Result<Option<u32>, PdfError> {
        Ok(floored(&entry(key)?).filter(|found| *found > 0))
    };
    let (Some(width), Some(height)) = (side(b"Width")?, side(b"Height")?) else {
        return Ok(None);
    };
    if matches!(entry(b"ImageMask")?, Object::Boolean(true)) {
        return Ok(None);
    }
    let given = entry(b"Filter")?;
    let filter = if let Object::Array(items) = given {
        overlay.direct(objects, items.last().cloned().unwrap_or(Object::Null))?
    } else {
        given
    };
    // JPX data's own depth stands, and its own colours where the dictionary names none (7.4.9).
    let jpx = matches!(filter, Object::Name(ref name) if name == b"JPXDecode");
    let family = entry(b"ColorSpace")?;
    let read = if jpx && matches!(family, Object::Null) {
        Some((0, false))
    } else {
        space(objects, overlay, family)?
    };
    let depth = if jpx {
        Some(0)
    } else if let Object::Integer(found @ (1 | 2 | 4 | 8 | 16)) = entry(b"BitsPerComponent")? {
        u8::try_from(found).ok()
    } else {
        None
    };
    let (Some(bits), Some((components, indexed))) = (depth, read) else {
        return Ok(None);
    };
    let matte = matches!(entry(b"Matte")?, Object::Array(_))
        || matches!(
            overlay.entry(objects, &entry(b"SMask")?, b"Matte")?,
            Object::Array(_)
        );
    Ok(Some(Image {
        bits,
        components,
        matte,
        nearest: indexed || matches!(entry(b"Mask")?, Object::Array(_)),
        size: [width, height],
    }))
}

/// The pixels a side drawn `length` points long takes at `resolution` an inch, rounded up; at
/// least 1.
fn pixels(length: Fixed, resolution: u32) -> u32 {
    let scaled = i128::from(length.bits())
        .saturating_mul(i128::from(resolution))
        .checked_div(POINTS)
        .unwrap_or_default();
    u32::try_from(scaled.saturating_add(UP) >> 32_u32)
        .unwrap_or(u32::MAX)
        .max(1)
}

/// The components of an image's colour space `value` and whether it is `Indexed`; none for one
/// not known (8.6).
///
/// # Errors
///
/// As [`Overlay::direct`]: [`ErrorCode::Malformed`] or [`ErrorCode::Unsupported`] for an object it cannot read, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] when the source fails.
fn space(
    objects: Objects<'_>,
    overlay: &Overlay,
    value: Object,
) -> Result<Option<(u8, bool)>, PdfError> {
    let (family, parameter) = if let Object::Array(items) = value {
        let first = items.first().cloned().unwrap_or(Object::Null);
        (
            overlay.direct(objects, first)?,
            items.get(1).cloned().unwrap_or(Object::Null),
        )
    } else {
        (value, Object::Null)
    };
    let Object::Name(name) = family else {
        return Ok(None);
    };
    Ok(match name.as_slice() {
        b"CalGray" | b"DeviceGray" | b"Separation" => Some((1, false)),
        b"CalRGB" | b"DeviceRGB" | b"Lab" => Some((3, false)),
        b"DeviceCMYK" => Some((4, false)),
        b"Indexed" => Some((1, true)),
        b"ICCBased" => {
            let profile = overlay.direct(objects, parameter)?;
            if let Object::Integer(count @ (1 | 3 | 4)) = overlay.entry(objects, &profile, b"N")? {
                u8::try_from(count).ok().map(|found| (found, false))
            } else {
                None
            }
        }
        b"DeviceN" => {
            if let Object::Array(names) = overlay.direct(objects, parameter)? {
                u8::try_from(names.len())
                    .ok()
                    .filter(|count| (1..=32).contains(count))
                    .map(|count| (count, false))
            } else {
                None
            }
        }
        _ => None,
    })
}

/// `entries` of an image of `components` samples of `bits` a pixel become `size` with its data
/// coded as `coding` alone, with that depth where `deepened`.
///
/// Of JPX data, with that depth, a `space` and a soft `mask` where given, and without the
/// `Decode` and `SMaskInData` it overrides (7.4.9).
fn written(
    entries: &Dictionary,
    [wide, high]: [u32; 2],
    coding: Coding,
    ((jpx, deepened), (components, bits)): ((bool, bool), (u8, u8)),
    (space, mask): (Option<&Object>, Option<&Object>),
) -> Dictionary {
    let mut replaced = vec![
        b"DL".as_slice(),
        b"DecodeParms",
        b"Filter",
        b"Height",
        b"Width",
    ];
    if jpx {
        replaced.extend([b"Decode".as_slice(), b"SMaskInData"]);
    }
    if jpx || deepened {
        replaced.push(b"BitsPerComponent");
    }
    if space.is_some() {
        replaced.push(b"ColorSpace");
    }
    if mask.is_some() {
        replaced.push(b"SMask");
    }
    let mut changed: Dictionary = entries
        .iter()
        .filter(|pair| !replaced.contains(&pair.0.as_slice()))
        .cloned()
        .collect();
    changed.extend([
        (b"Width".to_vec(), Object::Integer(i64::from(wide))),
        (b"Height".to_vec(), Object::Integer(i64::from(high))),
    ]);
    if let Some(name) = coding.filter() {
        changed.push((b"Filter".to_vec(), Object::Name(name.to_vec())));
    }
    if let Some(parameters) = coding.parameters(u64::from(wide), (components, bits)) {
        changed.push((b"DecodeParms".to_vec(), parameters));
    }
    if jpx || deepened {
        changed.push((
            b"BitsPerComponent".to_vec(),
            Object::Integer(i64::from(bits)),
        ));
    }
    if let Some(found) = space {
        changed.push((b"ColorSpace".to_vec(), found.clone()));
    }
    if let Some(found) = mask {
        changed.push((b"SMask".to_vec(), found.clone()));
    }
    changed
}
