//! Images, their masks and their samples as paint (ISO 32000-2:2020, 8.9, 11.6.4.3, 11.6.5.3).
//!
//! Each band takes the samples it needs, in the order of the image's rows, into two planes: the
//! shape, and the colour with the opacity.

mod cursor;
pub(super) mod packing;
mod sampler;
mod samples;
mod unpacked;

pub(crate) use unpacked::{Unpacked, unpacked, unpacked_by_rows};

use alloc::rc::Rc;
use core::slice;

use crate::objects::ObjectId;
use crate::overlay::Object;
use crate::pull::Pull;
use crate::render::colour::{self, Intent, Space};
use crate::render::data::{self, Chunked, Chunks, Reopen, Resolved};
use crate::render::fixed::Fixed;
use crate::render::geometry::Area;
use crate::render::interpret::{Run, paint, state};
use crate::render::job::Job;
use crate::render::plane::Plane;
use crate::render::surface::{Paint, Sample, Shape};
use crate::render::{codec, function};
use crate::{PdfError, stream};
use cursor::{Cursor, Cursors, Decoded, Decodings, Key, Reach, Source};
use sampler::{Placed, Texels, Walks, Written};
use samples::{Cell, Colouring, Decode, Layout, Rgb, Samples, WHOLE};

/// The message for an image's data not of its size.
const MISSIZED: &str = "an image's data is not of its Width and Height";

/// Work of a pixel of an image.
const PIXEL_WORK: u64 = 3;

/// The most work of a row's reads beside its bytes.
const ROW_WORK: u64 = 128;

/// What the predictors before a JPEG may hold, in windows: each of its scans has its own.
const SCAN_ROWS: u64 = 1;

/// Work of a stage of decoding opened.
const STAGE_WORK: u64 = 4096;

/// What the predictors of one image may hold, in windows: two of the widest rows, and half again.
const STREAM_ROWS: u64 = 192;

/// The message for an image left out.
const UNREAD: &str = "an image or its mask is in a coding that is not read";

/// The message for an image that cannot be drawn.
const UNUSABLE: &str = "an image cannot be drawn";

/// The message for a mask that cannot be used.
const UNUSABLE_MASK: &str = "an image's mask cannot be used";

/// Work of joining a texel and its mask's, to average.
const VEIL_WORK: u64 = 2;

/// The bytes of a window.
const WINDOW: u64 = 0x1_0000;

/// How the data of an image is coded.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Coding {
    /// `DCTDecode`.
    Dct,
    /// `CCITTFaxDecode`.
    Fax,
    /// `JBIG2Decode`.
    Jbig2,
    /// `JPXDecode`.
    Jpx,
    /// The samples themselves.
    Plain,
}

/// An image ready to be sampled.
struct Drawn<'data> {
    /// The image; none while there is only its size to count.
    main: Option<Part<'data>>,
    /// Its soft mask outranks the soft mask of the state (11.6.5.3).
    masked: bool,
    /// What it is.
    role: Role,
    /// Its mask.
    veil: Option<Part<'data>>,
}

/// What an image's dictionary declares.
struct Header {
    /// How it is coded.
    coding: Coding,
    /// The layout it declares; a JPEG's frame declares its own.
    declared: Option<Layout>,
    /// JPX samples index its colour space.
    indices: bool,
    /// The coding's parameters.
    parameters: Object,
    /// What it is.
    role: Role,
    /// Its colour space, where it gives one.
    space: Option<Rc<Space>>,
    /// JPX data is decoded whole: it holds indices, whose means would be other colours, or is
    /// taken texel by texel with a mask or keyed by its samples (8.9.6.4).
    whole: bool,
}

impl Header {
    /// Decodes `encoded`, which `again` opens anew, held whole, toward what `view` shows.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for damaged data or, under strict, data not of its `Width` and `Height`, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter or coding feature, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
    fn decode(
        &self,
        job: &Job<'_>,
        view: &View,
        (encoded, again): (&mut dyn Pull, &Reopen<'_>),
    ) -> Result<Decoded, PdfError> {
        let held = self.held(job, self.toward(view), (encoded, again))?;
        self.made(job, held)
    }

    /// Decodes `encoded`, which `again` opens anew, whole, JPX data toward `toward`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for damaged data or data not JPX, fax or JBIG2, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter or coding feature, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
    fn held(
        &self,
        job: &Job<'_>,
        toward: [u32; 2],
        (encoded, again): (&mut dyn Pull, &Reopen<'_>),
    ) -> Result<codec::Held, PdfError> {
        let (size, most) = (self.size(), codec::readable(job));
        Ok(match self.coding {
            Coding::Jpx => {
                // The decoder counts it.
                let mut read = data::all(job, encoded, again, most)?;
                codec::jpx::decode(job, &mut read, toward, self.indices)?
            }
            Coding::Fax => {
                let read = data::shared(job, encoded, again, most)?;
                codec::fax::decode(job, &read, &self.parameters, size)?
            }
            Coding::Jbig2 => {
                let read = data::shared(job, encoded, again, most)?;
                let shared = data::entry(job, &self.parameters, b"JBIG2Globals")?;
                let globals = if matches!(*shared.value(), Object::Null) {
                    None
                } else {
                    let open = || data::coded(job, &shared).map(|found| found.data);
                    Some(data::shared(job, &mut open()?, &open, most)?)
                };
                codec::jbig2::decode(job, &read, globals.as_deref().map(AsRef::as_ref))?
            }
            Coding::Dct | Coding::Plain => return Err(job.objects.malformed()),
        })
    }

    /// The image `held` decodes to.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for an unusable size or, under strict, data not of its `Width` and `Height` or an unusable profile, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
    fn made(&self, job: &Job<'_>, held: codec::Held) -> Result<Decoded, PdfError> {
        let colored = self.role == Role::Colour && self.space.is_none();
        let mut image = Decoded::new(job, held, colored)?;
        if self.coding != Coding::Jpx && self.sized(&mut image.layout) {
            job.warn("8.9.5", MISSIZED)?;
        }
        Ok(image)
    }

    /// Reads the dictionary `owner` of an image of `role` whose last filter is `filter`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged dictionary or colour space, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter or coding feature, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
    fn read(
        run: &mut Run<'_, '_>,
        owner: &Object,
        filter: Option<(Vec<u8>, Object)>,
        role: Role,
    ) -> Result<Self, PdfError> {
        let job = run.job;
        let (name, parameters) = filter.unwrap_or((Vec::new(), Object::Null));
        let coding = match name.as_slice() {
            b"CCITTFaxDecode" => Coding::Fax,
            b"DCTDecode" => Coding::Dct,
            b"JBIG2Decode" => Coding::Jbig2,
            b"JPXDecode" => Coding::Jpx,
            _ => Coding::Plain,
        };
        let mut space = None;
        if role == Role::Colour {
            let family = data::entry(job, owner, b"ColorSpace")?;
            if matches!(*family.value(), Object::Null) {
                if coding == Coding::Plain {
                    return Err(job.objects.malformed());
                }
                // JPX data brings its own.
                if coding != Coding::Jpx {
                    job.warn("8.9.5", "an image has no colour space")?;
                }
            } else {
                let found = colour::resolve(job, &mut run.caches.spaces, &run.scope, &family)?;
                space = Some(found);
            }
        }
        let mut whole = role != Role::Colour;
        let mut indices = false;
        if coding == Coding::Jpx && !whole {
            // Only an Indexed space's default Decode follows the bits (8.9.5.2).
            indices = space.as_ref().is_some_and(|found: &Rc<Space>| {
                found.default_decode(0, 1) != found.default_decode(0, 3)
            });
            whole = indices
                || !matches!(*data::entry(job, owner, b"SMask")?.value(), Object::Null)
                || matches!(*data::entry(job, owner, b"Mask")?.value(), Object::Array(_));
        }
        let declared = if coding == Coding::Dct {
            None
        } else {
            let size = [side(job, owner, b"Width")?, side(job, owner, b"Height")?];
            let (components, bits) = match coding {
                Coding::Fax | Coding::Jbig2 => (1, 1),
                Coding::Jpx | Coding::Dct => (1, 8),
                Coding::Plain => (
                    space.as_ref().map_or(1, |found| found.components()),
                    depth(job, owner, role)?,
                ),
            };
            Some(Layout::new(job, size, components, bits)?)
        };
        Ok(Self {
            coding,
            declared,
            indices,
            parameters,
            role,
            space,
            whole,
        })
    }

    /// The size it declares.
    fn size(&self) -> [u32; 2] {
        self.declared
            .map_or([1; 2], |layout| [layout.columns, layout.height])
    }

    /// Cuts `layout`, of its data, to the size it declares: whether they differed.
    fn sized(&self, layout: &mut Layout) -> bool {
        let size = self.size();
        let differed = [layout.columns, layout.height] != size;
        let [width, height] = size;
        layout.columns = layout.columns.min(width);
        layout.height = layout.height.min(height);
        differed
    }

    /// The source of the image `XObject` `stream` whose data opened as `samples`; `None` where
    /// nothing can be decoded, or not in the pass that measures.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged image, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter or coding feature, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
    fn source<'doc>(
        &self,
        job: &Job<'doc>,
        images: &Images<'doc>,
        view: &View,
        (stream, samples): (&Resolved, Box<dyn Pull + 'doc>),
    ) -> Result<Option<Source<'doc>>, PdfError> {
        let open = || data::coded(job, stream).map(|found| found.data);
        let cursor = match self.coding {
            Coding::Plain => {
                let layout = self.declared.ok_or_else(|| job.objects.malformed())?;
                Cursor::plain(
                    layout,
                    samples,
                    Some(stages(job, stream.value(), STREAM_ROWS)?),
                )
            }
            Coding::Dct => {
                let reopened = Some((stream.clone(), self.parameters.clone()));
                if let Some(layout) = stream.id().and_then(|id| images.cursors.known(id)) {
                    return Ok(Some(Source {
                        decoded: None,
                        fresh: None,
                        layout,
                        stream: reopened,
                    }));
                }
                let count = stages(job, stream.value(), SCAN_ROWS)?;
                let cursor = Cursor::jpeg(job, &open, &self.parameters, Some(count))?;
                let layout = cursor.layout();
                return Ok(Some(Source {
                    decoded: None,
                    fresh: Some(cursor),
                    layout,
                    stream: reopened,
                }));
            }
            Coding::Fax | Coding::Jbig2 | Coding::Jpx => {
                if job.planes.measuring() {
                    return Ok(None);
                }
                let key = stream.id().map(|id| Key {
                    id,
                    indices: self.indices,
                    mask: self.role != Role::Colour,
                    toward: Some(self.toward(view)),
                });
                let found = if let Some(entry) = key.and_then(|known| images.decoded.get(known)) {
                    entry.result
                } else {
                    // What it decodes to at most: a bit a pixel, or for JPX five components of 16.
                    let [width, height] = self.size().map(u64::from);
                    let most = if self.coding == Coding::Jpx {
                        width.saturating_mul(height).saturating_mul(10)
                    } else {
                        width.div_ceil(8).saturating_mul(height)
                    };
                    images.decoded.trim(most);
                    let again = || data::coded(job, stream).map(|found| found.data);
                    let made =
                        again().and_then(|mut first| self.decode(job, view, (&mut first, &again)));
                    let held = job.tolerate(made, "8.9.5", UNUSABLE)?.map(Rc::new);
                    if let Some(image) = held.as_ref() {
                        job.lend(image, cursor::held_size(Some(image)))?;
                    }
                    if let Some(known) = key {
                        images.decoded.put(known, held.clone());
                    }
                    held
                };
                return Ok(found.map(Source::held));
            }
        };
        let layout = cursor.layout();
        Ok(Some(Source {
            decoded: None,
            fresh: Some(cursor),
            layout,
            stream: Some((stream.clone(), self.parameters.clone())),
        }))
    }

    /// The size worth decoding JPX data toward.
    fn toward(&self, view: &View) -> [u32; 2] {
        let size = self.size();
        if self.coding == Coding::Jpx && !self.whole {
            view.placed.target(size)
        } else {
            size
        }
    }
}

/// The decoders kept open and the images held.
#[derive(Default)]
pub(crate) struct Images<'doc> {
    /// The decoders.
    cursors: Cursors<'doc>,
    /// The images.
    decoded: Decodings,
}

/// The masks beside an image.
struct Masks<'data> {
    /// `SMaskInData`.
    inside: i64,
    /// The colour key.
    key: Vec<[i64; 2]>,
    /// The `Matte` of the soft one.
    matte: Vec<Fixed>,
    /// The mask image.
    part: Option<Part<'data>>,
    /// That image is `SMask`.
    soft: bool,
}

/// One image to sample: an image or the mask of one.
struct Part<'data> {
    /// What the rows mean.
    samples: Samples,
    /// Where they come from.
    source: Source<'data>,
}

impl Part<'_> {
    /// Its columns and rows.
    const fn size(&self) -> [u32; 2] {
        let layout = self.samples.layout();
        [layout.columns, layout.height]
    }
}

/// An image's colour and opacity as paint.
struct Picture {
    /// The pixels.
    pixels: Plane<[u8; 4]>,
}

impl Paint for Picture {
    fn row(
        &mut self,
        _job: &Job<'_>,
        row: i32,
        left: i32,
        out: &mut [Sample],
    ) -> Result<(), PdfError> {
        let from = usize::try_from(left.saturating_sub(self.pixels.area.left));
        let values = from
            .ok()
            .and_then(|start| self.pixels.row(row).get(start..))
            .unwrap_or_default();
        for (sample, value) in out.iter_mut().zip(values) {
            let [red, green, blue, opacity] =
                value.map(|part| u16::from(part).wrapping_mul(0x0101));
            *sample = Sample {
                color: [red, green, blue],
                opacity,
                shape: u16::MAX,
            };
        }
        Ok(())
    }
}

/// An image on the band's pixels.
struct Raster {
    /// The shape.
    cover: Plane<u8>,
    /// Its soft mask outranks the soft mask of the state (11.6.5.3).
    masked: bool,
    /// The colour and the opacity; none for a stencil.
    pixels: Option<Plane<[u8; 4]>>,
}

impl Raster {
    /// Paints it: a stencil with the fill colour, the rest as it is.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a pattern that cannot be used, under strict, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter or coding feature, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
    fn paint(self, run: &mut Run<'_, '_>) -> Result<(), PdfError> {
        let shape = Shape {
            area: self.cover.area,
            cover: Some(&self.cover),
        };
        let Some(pixels) = self.pixels else {
            return paint::fill(run, shape, paint::Which::Fill);
        };
        let mut how = paint::composite(run, paint::Which::Fill);
        if self.masked {
            how.soft = None;
        }
        run.surface
            .draw(run.job, shape, &mut Picture { pixels }, &how)
    }
}

/// What an image is.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Role {
    /// Colour.
    Colour,
    /// An image mask, which paints where its value is 0 (8.9.6.2).
    Cutout,
    /// A soft-mask image.
    Soft,
}

/// An image's parts opened to be read.
struct Scanned<'data> {
    /// The image.
    main: (Cursor<'data>, Samples),
    /// The mask of its size, read beside it.
    veil: Option<(Cursor<'data>, Samples)>,
}

impl Texels for Scanned<'_> {
    fn bits(
        &mut self,
        job: &Job<'_>,
        span: (u32, u32),
    ) -> Result<Option<[(Cell, u64); 2]>, PdfError> {
        if self.veil.is_some() {
            return Ok(None);
        }
        self.main.1.bits(job, self.main.0.row(), span)
    }

    fn cell(&mut self, job: &Job<'_>, column: u32) -> Result<Option<Cell>, PdfError> {
        let Some(veil) = self.veil.as_mut() else {
            return self.main.1.unveiled(job, (self.main.0.row(), column));
        };
        let found = veil.1.unveiled(job, (veil.0.row(), column))?;
        let under = found.unwrap_or(Cell { shape: 0, ..WHOLE });
        self.main.1.cell(job, (self.main.0.row(), column), under)
    }

    fn read(&mut self, job: &Job<'_>, row: u32) -> Result<(), PdfError> {
        if let Some(veil) = self.veil.as_mut() {
            veil.0.seek(job, row)?;
        }
        self.main.0.seek(job, row)
    }

    fn rgb(&mut self) -> Option<Rgb<'_>> {
        if self.veil.is_some() {
            return None;
        }
        self.main.1.rgb(self.main.0.row())
    }

    fn work(&self) -> u64 {
        // A veiled texel is read twice, then joined.
        let veiled = self
            .veil
            .as_ref()
            .map_or(0, |veil| veil.1.work().saturating_add(VEIL_WORK));
        self.main.1.work().saturating_add(veiled)
    }
}

/// An image's place in this band.
struct View {
    /// Alpha is shape.
    alpha_is_shape: bool,
    /// The pixels.
    area: Area,
    /// The map.
    placed: Placed,
}

impl View {
    /// The image of the current matrix; `None` where it paints nothing.
    fn new(run: &Run<'_, '_>) -> Option<Self> {
        let placed = Placed::new(&run.state.matrix)?;
        let area = placed
            .bounds()
            .intersect(run.surface.area())
            .intersect(run.state.clip.area);
        (run.job.planes.measuring() || !area.is_empty()).then_some(Self {
            alpha_is_shape: run.state.alpha_is_shape,
            area,
            placed,
        })
    }
}

/// The planes of an image, nothing in them.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) if a plane's size overflows or work runs out, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as [`Job::spend`].
fn blank(job: &Job<'_>, view: &View, role: Role) -> Result<Raster, PdfError> {
    if !job.planes.measuring() {
        // Clearing and sampling each pixel.
        let (width, height) = (view.area.width(), view.area.height());
        let pixels = u64::try_from(width.saturating_mul(height)).unwrap_or(u64::MAX);
        job.spend(pixels.saturating_mul(PIXEL_WORK))?;
    }
    let pixels = if role == Role::Colour {
        Some(Plane::new(&job.planes, view.area, [0_u8; 4])?)
    } else {
        None
    };
    Ok(Raster {
        cover: Plane::new(&job.planes, view.area, 0)?,
        masked: false,
        pixels,
    })
}

/// Of an image's `count` components, which `made` decodes to, the channel that is no colour and
/// the colours.
///
/// That channel, of JPX data where its file names none: the last where the space `given`, else
/// the data, names fewer colours, or where `count` and `inside` (`SMaskInData`) suggest (7.4.9).
fn channels(
    given: Option<&Rc<Space>>,
    made: Option<&Decoded>,
    (count, inside): (usize, i64),
    jpx: bool,
) -> (Option<usize>, usize) {
    let mut alpha = made.and_then(|image| image.alpha);
    if jpx && alpha.is_none() {
        let known = given
            .map(|space| space.components())
            .or_else(|| made?.colours);
        let extra = known.map_or(
            count == 2 || count == 5 || (inside > 0 && count == 4),
            |wanted| wanted < count,
        );
        alpha = extra.then(|| count.saturating_sub(1));
    }
    (alpha, count.saturating_sub(usize::from(alpha.is_some())))
}

/// How a colour image's samples become paint, and whether its own opacity counts; `None` where
/// its space marks nothing.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged colour space or entry, or under strict a colour space not of its data, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter or coding feature, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
fn coloured(
    run: &mut Run<'_, '_>,
    owner: &Object,
    header: &Header,
    source: &Source<'_>,
    inside: i64,
) -> Result<Option<Colouring>, PdfError> {
    let job = run.job;
    let count = source.layout.components;
    let jpx = header.coding == Coding::Jpx;
    let decoded = source.decoded.as_deref();
    let given = header.space.clone();
    let (alpha, colours) = channels(given.as_ref(), decoded, (count, inside), jpx);
    let fitting = fitted(given.as_ref(), colours);
    let implied = fitting.is_none();
    if implied && given.is_some() {
        job.warn("8.9.5", "an image's colour space is not of its data")?;
    }
    let space = if let Some(found) = fitting {
        Rc::clone(found)
    } else if let Some(found) = decoded
        .and_then(|image| image.space.as_ref())
        .filter(|space| space.components() == colours)
    {
        Rc::clone(found)
    } else {
        // A space the data names is no guess, and a profile that failed was warned.
        if jpx && decoded.and_then(|image| image.colours) != Some(colours) {
            job.warn(
                "7.4.9",
                "JPX data names no colour space that can be used; its components decide",
            )?;
        }
        colour::device(job, &mut run.caches.spaces, &run.scope, colours)?
    };
    if !space.marks() {
        return Ok(None);
    }
    let named = data::entry(job, owner, b"Intent")?;
    Ok(Some(Colouring {
        alpha,
        intent: intended(named.value(), run.state.intent),
        key: Vec::new(),
        matte: Vec::new(),
        opacity: alpha.is_some() && inside > 0,
        space,
        ycc: implied && colours == 3 && decoded.is_some_and(|image| image.ycc),
    }))
}

/// What `Decode` of `owner` maps each component to, else `usual`, one pair a component: of
/// fewer pairs, none counts (8.9.5.2).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) under strict for an unusable `Decode`, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an object stream in an unknown filter, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
pub(crate) fn decode_pairs(
    job: &Job<'_>,
    owner: &Object,
    usual: Vec<[Fixed; 2]>,
) -> Result<Vec<[Fixed; 2]>, PdfError> {
    let read = function::numbers(job, owner, b"Decode");
    let given = job
        .tolerate(read, "8.9.5.2", "an image's Decode cannot be used")?
        .unwrap_or_default();
    if given.is_empty() {
        return Ok(usual);
    }
    let (pairs, odd) = given.as_chunks::<2>();
    let count = usual.len();
    if pairs.len() != count || !odd.is_empty() {
        job.warn("8.9.5.2", "an image's Decode is not of its components")?;
    }
    Ok(pairs.get(..count).map_or(usual, <[[Fixed; 2]]>::to_vec))
}

/// The map `Decode` of `owner` gives, else `usual`; JPX data ignores it but as a mask (7.4.9).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) under strict for an unusable `Decode`, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an object stream in an unknown filter, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
fn decoding(
    job: &Job<'_>,
    owner: &Object,
    header: &Header,
    bits: u32,
    usual: Vec<[Fixed; 2]>,
) -> Result<Decode, PdfError> {
    if header.coding == Coding::Jpx && header.role != Role::Cutout {
        return Decode::new(bits, usual);
    }
    Decode::new(bits, decode_pairs(job, owner, usual)?)
}

/// The bits per sample of `owner`, which are its own.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object or `BitsPerComponent`, under strict also a mask's other than 1, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an object stream in an unknown filter, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
fn depth(job: &Job<'_>, owner: &Object, role: Role) -> Result<u32, PdfError> {
    let value = data::entry(job, owner, b"BitsPerComponent")?;
    let found = Fixed::from_object(value.value()).map(Fixed::floor);
    if role == Role::Cutout {
        if found.is_some_and(|bits| bits != 1) {
            job.warn("8.9.6.2", "an image mask is not of one bit")?;
        }
        return Ok(1);
    }
    found
        .and_then(|bits| u32::try_from(bits).ok())
        .ok_or_else(|| job.objects.malformed())
}

/// Paints the image `image`.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for an image that cannot be drawn or a pattern that cannot be used, under strict, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter or, under strict, coding feature, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
pub(crate) fn draw(run: &mut Run<'_, '_>, image: &Resolved) -> Result<(), PdfError> {
    let job = run.job;
    let Some(view) = View::new(run) else {
        return Ok(());
    };
    let mut counted = false;
    let made = stored(run, &view, image, &mut counted);
    // However it ended, the bands may decode it again.
    if !counted {
        job.planes.uncounted();
    }
    job.tolerate(made, "8.9.5", UNUSABLE)?
        .flatten()
        .map_or(Ok(()), |raster| raster.paint(run))
}

/// Paints the inline image of `dictionary` whose data as stored `data` gives.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for an image that cannot be drawn or a pattern that cannot be used, under strict, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter or, under strict, coding feature, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
pub(crate) fn draw_inline(
    run: &mut Run<'_, '_>,
    dictionary: &Object,
    data: &mut dyn Pull,
) -> Result<(), PdfError> {
    let job = run.job;
    let Some(view) = View::new(run) else {
        return Ok(());
    };
    job.planes.uncounted();
    let made = inline(run, &view, dictionary, &mut *data);
    job.tolerate(made, "8.9.5", UNUSABLE)?
        .flatten()
        .map_or(Ok(()), |raster| raster.paint(run))
}

/// Counts, in the pass that measures, the most `drawn` takes in the bands, of the image `XObject`
/// `stream` with `header`, reading its stored data once at most `stored_work`; `None` where not
/// known.
fn expected(
    job: &Job<'_>,
    view: &View,
    (stream, header, drawn): (&Resolved, &Header, &Drawn<'_>),
    stored_work: Option<u64>,
    images: &mut Images<'_>,
) -> Option<()> {
    let Some(part) = drawn.main.as_ref() else {
        return expected_held(job, view, (stream, header, drawn), stored_work, images);
    };
    if view.area.is_empty() {
        return Some(());
    }
    if drawn.veil.is_some() || !view.placed.rising() {
        return None;
    }
    let work = part.samples.known_work()?;
    let decoded = part.source.most(stored_work?)?;
    if !images.cursors.keeps(part.source.id()?, part.source.kept()?) {
        return None;
    }
    expected_samples(job, view, (part.size(), decoded), work);
    Some(())
}

/// [`expected`] of an image that the bands decode once and hold: one of `CCITTFaxDecode`, as the
/// others tell only in their data what they decode to.
fn expected_held(
    job: &Job<'_>,
    view: &View,
    (stream, header, drawn): (&Resolved, &Header, &Drawn<'_>),
    stored_work: Option<u64>,
    images: &mut Images<'_>,
) -> Option<()> {
    let owner = stream.value();
    let space = header.space.as_deref();
    // Measuring does not read these, which the bands then resolve.
    let decode = data::stored(owner, b"Decode");
    let mut read = [data::stored(owner, b"Intent"), decode]
        .into_iter()
        .chain(data::items(decode).unwrap_or_default());
    if header.coding != Coding::Fax
        || stream.id().is_none()
        || drawn.veil.is_some()
        || !view.placed.rising()
        || read.any(|value| matches!(*value, Object::Reference(_)))
        || (header.role == Role::Colour && space?.components() != 1)
    {
        return None;
    }
    let [width, height] = header.size();
    let fax = codec::fax::most(&header.parameters, [width, height], stored_work?)?;
    // Room is made for its declared size too.
    let declared = u64::from(width.div_ceil(8)).saturating_mul(u64::from(height));
    if !images.decoded.keeps(fax.bytes.max(declared)) {
        return None;
    }
    job.planes.holds(fax.bytes);
    job.planes.once(fax.work);
    if view.area.is_empty() {
        return Some(());
    }
    let [each, band] = samples::known_work(space, 1)?;
    // Each band reads the entries above, warns and has a row's room and a table of two.
    let begun = data::size(owner)
        .saturating_mul(4)
        .saturating_add(ROW_WORK)
        .saturating_add(u64::from(fax.columns.div_ceil(8)))
        .saturating_add(band);
    let size = [width.min(fax.columns), height];
    // Rows held are read for nothing.
    expected_samples(job, view, (size, 0), [each, begun]);
    Some(())
}

/// Counts the most that the bands take to sample an image of `size`, whose every row `decoded`
/// reads: `each` a texel and `band` a band.
fn expected_samples(
    job: &Job<'_>,
    view: &View,
    (size, decoded): ([u32; 2], u64),
    [each, band]: [u64; 2],
) {
    let [once, again, cut] = view.placed.most(view.area, size, each);
    job.planes.once(view.area.work(PIXEL_WORK, 0));
    job.planes.once(once);
    job.planes
        .again(again.saturating_add(band), view.area.work(0, 1));
    // A band that begins within rows read at once decodes from the start.
    job.planes
        .once(decoded.saturating_mul(cut.saturating_add(1)));
}

/// The space `given` an image's dictionary names where it has its data's `colours`, which they
/// are drawn in; none: they are drawn in their own (7.4.9, 8.9.5).
pub(crate) fn fitted(given: Option<&Rc<Space>>, colours: usize) -> Option<&Rc<Space>> {
    given.filter(|space| space.components() == colours)
}

/// Whether the key `key` of `owner` is true.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an object stream in an unknown filter, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
fn flagged(job: &Job<'_>, owner: &Object, key: &[u8]) -> Result<bool, PdfError> {
    data::entry(job, owner, key).map(|found| matches!(*found.value(), Object::Boolean(true)))
}

/// A side or count `value`, floored; none for one that is no number or below 0 (8.9.5).
pub(crate) fn floored(value: &Object) -> Option<u32> {
    u32::try_from(Fixed::from_object(value)?.floor()).ok()
}

/// An inline image on the band's pixels (8.9.7); it keeps no decoder.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged image or a JBIG2 or JPX one, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter or, under strict, coding feature, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
// Its frame is gone before a stencil's pattern nests content.
#[inline(never)]
fn inline<'data, 'doc>(
    run: &mut Run<'_, 'doc>,
    view: &View,
    owner: &Object,
    stored_data: &'data mut dyn Pull,
) -> Result<Option<Raster>, PdfError>
where
    'doc: 'data,
{
    let job = run.job;
    let Some(role) = role(run, owner)? else {
        return Ok(None);
    };
    // The dictionary counts as a copy would, though only its filters are copied.
    job.fits(data::size(owner))?;
    let Object::Dictionary(ref entries) = *owner else {
        return Err(job.objects.malformed());
    };
    let undone = stream::undone(
        job.objects,
        &job.overlay,
        entries,
        (Box::new(stored_data), None),
    );
    let Some(mut opened) = legible(run, None, undone)? else {
        return Ok(None);
    };
    // What its predictors' rows hold counts while it is read.
    let rows = Rc::new(());
    job.lend(&rows, opened.held)?;
    let header = Header::read(run, owner, opened.image.take(), role)?;
    let source = match header.coding {
        Coding::Plain => header.declared.map(|layout| Source {
            decoded: None,
            fresh: Some(Cursor::plain(layout, opened.data, None)),
            layout,
            stream: None,
        }),
        Coding::Dct => {
            let chunks = inline_data(job, &mut opened.data)?;
            let open = || {
                let reader: Box<dyn Pull + 'data> = Box::new(Chunked::new(Rc::clone(&chunks)));
                Ok(reader)
            };
            let begun = Cursor::jpeg(job, &open, &header.parameters, None);
            let Some(cursor) = legible(run, None, begun)? else {
                return Ok(None);
            };
            let layout = cursor.layout();
            Some(Source {
                decoded: None,
                fresh: Some(cursor),
                layout,
                stream: None,
            })
        }
        Coding::Fax => {
            if job.planes.measuring() {
                None
            } else {
                let chunks = inline_data(job, &mut opened.data)?;
                let joined = chunks.joined(job)?;
                drop(chunks);
                let size = header.size();
                let held = codec::fax::decode(job, &joined, &header.parameters, size)?;
                drop(joined);
                let image = Rc::new(header.made(job, held)?);
                job.lend(&image, cursor::held_size(Some(&image)))?;
                Some(Source::held(image))
            }
        }
        // Neither may be inline.
        Coding::Jbig2 | Coding::Jpx => return Err(job.objects.malformed()),
    };
    let masks = Masks {
        inside: 0,
        key: if role == Role::Colour {
            keyed(job, owner)?
        } else {
            Vec::new()
        },
        matte: Vec::new(),
        part: None,
        soft: false,
    };
    let Some(drawn) = prepared(run, (owner, &header), source, masks)? else {
        return Ok(None);
    };
    rastered(job, view, drawn, None).map(Some)
}

/// Inline data, read once in parts, counted while alive; each band reads it again, as it reads its
/// content again.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past [`codec::readable`] bytes ([`ErrorCode::Malformed`](crate::ErrorCode::Malformed) outside strict where that is below the decoded limit), past the decoded limit or out of work, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, and the errors of reading `data`: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed), [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported), [`ErrorCode::Io`](crate::ErrorCode::Io), [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
fn inline_data(job: &Job<'_>, data: &mut dyn Pull) -> Result<Rc<Chunks>, PdfError> {
    let chunks = Rc::new(data::chunked(job, data, codec::readable(job))?);
    job.lend(&chunks, chunks.bytes())?;
    Ok(chunks)
}

/// The rendering intent `value` names, else `current` (8.6.5.8).
pub(crate) fn intended(value: &Object, current: Intent) -> Intent {
    data::name(value).map_or(current, state::intent)
}

/// The ranges of a colour key in `Mask` (8.9.6.4).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object or, under strict, an unusable `Mask`, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an object stream in an unknown filter, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
fn keyed(job: &Job<'_>, owner: &Object) -> Result<Vec<[i64; 2]>, PdfError> {
    let value = data::entry(job, owner, b"Mask")?;
    if !matches!(*value.value(), Object::Array(_)) {
        return Ok(Vec::new());
    }
    let read = function::numbers(job, owner, b"Mask");
    let given = job
        .tolerate(read, "8.9.6.4", UNUSABLE_MASK)?
        .unwrap_or_default();
    let (pairs, odd) = given.as_chunks::<2>();
    if !odd.is_empty() {
        job.warn("8.9.6.4", UNUSABLE_MASK)?;
        return Ok(Vec::new());
    }
    Ok(pairs.iter().map(|pair| pair.map(Fixed::floor)).collect())
}

/// What `read` gives of the coded data of the image `id` or its mask; `None`, warned, where that is
/// in a coding not read, so that the image is left out, in the passes after without reading it.
///
/// # Errors
///
/// `read`'s error, except outside strict [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) that no object stream gave; when it warns, as [`Job::warn`]: [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) once work runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
fn legible<T>(
    run: &Run<'_, '_>,
    id: Option<ObjectId>,
    read: Result<T, PdfError>,
) -> Result<Option<T>, PdfError> {
    let job = run.job;
    match read {
        Err(error)
            if error.code() == crate::ErrorCode::Unsupported
                && !error.is_packed()
                && !job.objects.strict() =>
        {
            job.warn("7.4", UNREAD)?;
            if let Some(known) = id {
                run.caches.images.decoded.put(Key::unread(known), None);
            }
            Ok(None)
        }
        other => other.map(Some),
    }
}

/// The masks beside the image `owner`: a soft one, else the opacity in its data, else an
/// explicit one or a colour key (11.6.4.3).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged entry or, under strict, a mask or `Matte` that cannot be used, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter or coding feature, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
fn masking<'doc>(
    run: &mut Run<'_, 'doc>,
    view: &View,
    owner: &Object,
    header: &Header,
) -> Result<Masks<'doc>, PdfError> {
    let job = run.job;
    let mut found = Masks {
        inside: 0,
        key: Vec::new(),
        matte: Vec::new(),
        part: None,
        soft: false,
    };
    let soft = data::entry(job, owner, b"SMask")?;
    let hard = data::entry(job, owner, b"Mask")?;
    let absent = |value: &Resolved| matches!(*value.value(), Object::Null);
    if header.role != Role::Colour {
        if !absent(&soft) || !absent(&hard) {
            job.warn("8.9.6.2", "an image mask has a mask of its own")?;
        }
        return Ok(found);
    }
    if !absent(&soft) {
        let read = subsidiary(run, view, &soft, Role::Soft);
        if let Some(part) = job.tolerate(read, "11.6.5.3", UNUSABLE_MASK)? {
            found.part = part;
            if found.part.is_some() {
                found.soft = true;
                let matte = function::numbers(job, soft.value(), b"Matte");
                found.matte = job
                    .tolerate(matte, "11.6.5.3", "a soft mask's Matte cannot be used")?
                    .unwrap_or_default();
                return Ok(found);
            }
            // One held is decoded only in the bands, and still outranks Mask.
            if job.planes.measuring() {
                return Ok(found);
            }
        }
    }
    if header.coding == Coding::Jpx {
        let kind = data::entry(job, owner, b"SMaskInData")?;
        found.inside = Fixed::from_object(kind.value()).map_or(0, Fixed::floor);
    }
    if matches!(*hard.value(), Object::Array(_)) {
        found.key = keyed(job, owner)?;
        return Ok(found);
    }
    if !absent(&hard) {
        let read = subsidiary(run, view, &hard, Role::Cutout);
        found.part = job.tolerate(read, "8.9.6.3", UNUSABLE_MASK)?.flatten();
    }
    Ok(found)
}

/// Whether a soft mask's `Matte` of `values` counts for an image of `components`, the mask
/// `beside` it, of its size (11.6.5.3).
pub(crate) const fn matte_used(values: usize, components: usize, beside: bool) -> bool {
    beside && values == components
}

/// Closes what the bands from row `top` on do not need.
pub(crate) fn next_band(images: &mut Images<'_>, top: i32) {
    images.cursors.close(top);
}

/// What the rows of `source` mean and the masks that count with them; `None` where nothing is
/// painted.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged colour space or entry, or under strict a colour key, `Matte` or `SMaskInData` that cannot be used, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter or coding feature, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
fn prepared<'data>(
    run: &mut Run<'_, '_>,
    (owner, header): (&Object, &Header),
    source: Option<Source<'data>>,
    masks: Masks<'data>,
) -> Result<Option<Drawn<'data>>, PdfError> {
    let job = run.job;
    let mut drawn = Drawn {
        main: None,
        masked: false,
        role: header.role,
        veil: masks.part,
    };
    let Some(from) = source else {
        return Ok(job.planes.measuring().then_some(drawn));
    };
    let layout = from.layout;
    if header.role != Role::Colour {
        let samples = shared(job, owner, header, layout)?;
        drawn.main = Some(Part {
            samples,
            source: from,
        });
        return Ok(Some(drawn));
    }
    let Some(mut how) = coloured(run, owner, header, &from, masks.inside)? else {
        return Ok(None);
    };
    let count = how.space.components();
    let most = u32::from(samples::largest(layout.bits));
    let usual = (0..count)
        .map(|component| how.space.default_decode(component, most))
        .collect();
    let decode = decoding(job, owner, header, layout.bits, usual)?;
    if how.opacity {
        drawn.veil = None;
        let preblended = from
            .decoded
            .as_ref()
            .is_some_and(|image| image.premultiplied);
        if masks.inside == 2 || preblended {
            how.matte = decode.lows();
        }
    } else {
        if masks.inside > 0 {
            job.warn("7.4.9", "SMaskInData without opacity in the data")?;
        }
        if !masks.key.is_empty() {
            if masks.key.len() == count {
                how.key = masks.key;
            } else {
                job.warn("8.9.6.4", UNUSABLE_MASK)?;
            }
        }
        if !masks.matte.is_empty() {
            let size = [layout.columns, layout.height];
            let beside = drawn.veil.as_ref().map(Part::size) == Some(size);
            if matte_used(masks.matte.len(), count, beside) {
                how.matte = masks.matte;
            } else {
                job.warn(
                    "11.6.5.3",
                    "a Matte is not of its image's size and components",
                )?;
            }
        }
    }
    // Only these, not a colour key or `Mask`, replace it (8.9.5, Table 87).
    drawn.masked = masks.soft || how.opacity;
    drawn.main = Some(Part {
        samples: Samples::colour(job, layout, decode, how)?,
        source: from,
    });
    Ok(Some(drawn))
}

/// `drawn` on the band's pixels; decoders are taken from `cache` and kept there.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for damaged data or a failing tint transform, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter or coding feature, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
fn rastered<'doc, 'data>(
    job: &Job<'doc>,
    view: &View,
    drawn: Drawn<'data>,
    mut cache: Option<&mut Cursors<'data>>,
) -> Result<Raster, PdfError>
where
    'doc: 'data,
{
    let mut raster = blank(job, view, drawn.role)?;
    raster.masked = drawn.masked;
    if job.planes.measuring() {
        if let Some(cursors) = cache.filter(|_cursors| !view.placed.rising()) {
            for part in [drawn.main, drawn.veil].into_iter().flatten() {
                if part.source.stream.is_some() {
                    cursors.expect(&part.source.layout);
                }
            }
        }
        return Ok(raster);
    }
    let Some(main) = drawn.main else {
        return Ok(raster);
    };
    // A mask of the same size is read beside it, so colour is averaged by what shows.
    let (beside, after) = match drawn.veil {
        Some(veil) if veil.size() == main.size() => (Some(veil), None),
        other => (None, other),
    };
    let mut target = Written {
        alpha_is_shape: view.alpha_is_shape,
        cover: &mut raster.cover,
        first: true,
        pixels: raster.pixels.as_mut(),
    };
    sampled(job, view, (main, beside), &mut target, cache.as_deref_mut())?;
    if let Some(veil) = after {
        target.first = false;
        sampled(job, view, (veil, None), &mut target, cache)?;
    }
    Ok(raster)
}

/// What the image `owner` is; `None` where colour may not be given (8.7.3.3, 9.6.4).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object or, under strict, colour where colour may not be given, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an object stream in an unknown filter, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
fn role(run: &Run<'_, '_>, owner: &Object) -> Result<Option<Role>, PdfError> {
    if flagged(run.job, owner, b"ImageMask")? {
        return Ok(Some(Role::Cutout));
    }
    if run.locked_color {
        run.job.warn(
            "8.7.3.3",
            "an image in colour where colour may not be given",
        )?;
        return Ok(None);
    }
    Ok(Some(Role::Colour))
}

/// Takes `main` and the mask of its size beside it to `target`.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for damaged data or a failing tint transform, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter or coding feature, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
fn sampled<'doc, 'data>(
    job: &Job<'doc>,
    view: &View,
    (main, beside): (Part<'data>, Option<Part<'data>>),
    target: &mut Written<'_>,
    mut cache: Option<&mut Cursors<'data>>,
) -> Result<(), PdfError>
where
    'doc: 'data,
{
    let Some(walks) = Walks::new(job, &view.placed, view.area, main.size())? else {
        return Ok(());
    };
    let reach = Reach {
        view,
        walks: &walks,
    };
    let id = main.source.id();
    let cursor = reach.cursor(job, main.source, cache.as_deref_mut())?;
    let mut veil = None;
    let mut veil_id = None;
    if let Some(part) = beside {
        veil_id = part.source.id();
        let opened = reach.cursor(job, part.source, cache.as_deref_mut())?;
        veil = Some((opened, part.samples));
    }
    let mut scanned = Scanned {
        main: (cursor, main.samples),
        veil,
    };
    walks.sample(job, &mut scanned, target)?;
    let until = view.placed.bounds().bottom;
    // A decoder is kept only for the bands below this one that its image reaches.
    if let Some(cursors) = cache.filter(|_| view.placed.rising() && until > job.area.bottom) {
        if let Some(stream) = id {
            cursors.put(stream, until, scanned.main.0);
        }
        if let Some((stream, kept)) = veil_id.zip(scanned.veil) {
            cursors.put(stream, until, kept.0);
        }
    }
    Ok(())
}

/// The samples of a mask.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object or, under strict, a mask of several components or an unusable `Decode`, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an object stream in an unknown filter, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
fn shared(
    job: &Job<'_>,
    owner: &Object,
    header: &Header,
    layout: Layout,
) -> Result<Samples, PdfError> {
    if layout.components > 1 {
        job.warn("8.9.6", "a mask has more than one component")?;
    }
    let usual = vec![[Fixed::default(), Fixed::from_i64(1)]];
    let decode = decoding(job, owner, header, layout.bits, usual)?;
    Ok(Samples::share(layout, decode, header.role == Role::Soft))
}

/// The side `key` of `owner`.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object or a side that is no number or below 0, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an object stream in an unknown filter, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
fn side(job: &Job<'_>, owner: &Object, key: &[u8]) -> Result<u32, PdfError> {
    floored(data::entry(job, owner, key)?.value()).ok_or_else(|| job.objects.malformed())
}

/// The windows the stages that decode `owner`'s data hold, at least one; their predictors' rows
/// (7.4.4.4) may be `most` of them.
///
/// # Errors
///
/// As [`Job::capped`] past `most` windows, else [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an object stream in an unknown filter, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
fn stages(job: &Job<'_>, owner: &Object, most: u64) -> Result<u64, PdfError> {
    // The filters are at most the 16 that one stream may chain.
    let filters = data::entry(job, owner, b"Filter")?;
    let listed_filters = data::items(filters.value())
        .map_or(1, <[Object]>::len)
        .max(1);
    let count = u64::try_from(listed_filters).unwrap_or(u64::MAX);
    let mut rows = 0_u64;
    let listed = data::entry(job, owner, b"DecodeParms")?;
    let items = data::items(listed.value()).unwrap_or_else(|| slice::from_ref(listed.value()));
    for item in items.iter().take(stream::FILTERS) {
        let parameters = data::resolve(job, item)?;
        let number = |key: &[u8], usual: i64| -> Result<u64, PdfError> {
            let value = data::entry(job, parameters.value(), key)?;
            let found = Fixed::from_object(value.value()).map_or(usual, Fixed::floor);
            Ok(u64::try_from(found).unwrap_or(0))
        };
        if number(b"Predictor", 1)? > 1 {
            let row = number(b"Columns", 1)?
                .saturating_mul(number(b"Colors", 1)?)
                .saturating_mul(number(b"BitsPerComponent", 8)?)
                .div_ceil(8);
            rows = rows.saturating_add(row.saturating_mul(2));
        }
    }
    let windows = rows.div_ceil(WINDOW);
    if windows > most {
        return Err(job.capped());
    }
    // Each has a window to allocate. Their predictors' rows count as their reader reads.
    job.spend(count.saturating_mul(STAGE_WORK))?;
    Ok(count)
}

/// An image `XObject` on the band's pixels; `counted` once the pass that measures has counted the
/// most it takes in the bands.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged image, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter or, under strict, coding feature, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
// Its frame is gone before a stencil's pattern nests content.
#[inline(never)]
fn stored(
    run: &mut Run<'_, '_>,
    view: &View,
    image: &Resolved,
    counted: &mut bool,
) -> Result<Option<Raster>, PdfError> {
    let job = run.job;
    let owner = image.value();
    let Some(role) = role(run, owner)? else {
        return Ok(None);
    };
    // What the caches keep gives way to what this image needs.
    run.caches.images.cursors.offer(job);
    run.caches.images.decoded.offer(job);
    let id = image.id();
    let unread = |known| run.caches.images.decoded.get(Key::unread(known));
    if id.and_then(unread).is_some() {
        return Ok(None);
    }
    let Some(opened) = legible(run, id, data::coded(job, image))? else {
        return Ok(None);
    };
    let header = Header::read(run, owner, opened.image, role)?;
    let stored_work = opened.most;
    let sourced = header.source(job, &run.caches.images, view, (image, opened.data));
    let Some(from) = legible(run, id, sourced)? else {
        return Ok(None);
    };
    if from.is_none() && !job.planes.measuring() {
        return Ok(None);
    }
    let masked = masking(run, view, owner, &header);
    let Some(masks) = legible(run, id, masked)? else {
        return Ok(None);
    };
    let Some(drawn) = prepared(run, (owner, &header), from, masks)? else {
        return Ok(None);
    };
    let images = &mut run.caches.images;
    *counted = job.planes.measuring()
        && expected(job, view, (image, &header, &drawn), stored_work, images).is_some();
    rastered(job, view, drawn, Some(&mut images.cursors)).map(Some)
}

/// The mask image `mask` of `role`; `None` as [`Header::source`] gives it.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged mask, one not a stream, or a `Mask` not an image mask, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter or coding feature, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
fn subsidiary<'doc>(
    run: &mut Run<'_, 'doc>,
    view: &View,
    mask: &Resolved,
    role: Role,
) -> Result<Option<Part<'doc>>, PdfError> {
    let job = run.job;
    let owner = mask.value();
    if !matches!(owner, Object::Stream(..))
        || (role == Role::Cutout && !flagged(job, owner, b"ImageMask")?)
    {
        return Err(job.objects.malformed());
    }
    let opened = data::coded(job, mask)?;
    let header = Header::read(run, owner, opened.image, role)?;
    let from = header.source(job, &run.caches.images, view, (mask, opened.data))?;
    let Some(source) = from else {
        // Measuring does not count its decoding.
        job.planes.uncounted();
        return Ok(None);
    };
    let samples = shared(job, owner, &header, source.layout)?;
    Ok(Some(Part { samples, source }))
}
