//! Images, their masks and their samples as paint (ISO 32000-2:2020, 8.9, 11.6.4.3, 11.6.5.3).
//!
//! Each band takes the samples it needs, in the order of the image's rows, into two planes: the
//! shape, and the colour with the opacity.

mod cursor;
mod sampler;
mod samples;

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
use crate::render::job::{BAND_ROWS, Job};
use crate::render::plane::Plane;
use crate::render::surface::{Paint, Sample, Shape};
use crate::render::{codec, function};
use crate::{PdfError, stream};
use cursor::{Cursor, Cursors, Decoded, Decodings, Key, swath_bytes};
use sampler::{Placed, Texels, Walks, Written};
use samples::{Cell, Colouring, Decode, Layout, Samples, WHOLE};

/// What the predictors before a JPEG may hold, in windows: each of its scans has its own.
const SCAN_ROWS: u64 = 1;

/// Work of a pixel of an image.
const PIXEL_WORK: u64 = 3;

/// Work of a stage of decoding opened.
const STAGE_WORK: u64 = 4096;

/// What the predictors of one image may hold, in windows: two of the widest rows, and half again.
const STREAM_ROWS: u64 = 192;

/// The bytes of a window.
const WINDOW: u64 = 0x1_0000;

/// The message for an image that cannot be drawn.
const UNUSABLE: &str = "an image cannot be drawn";

/// Work of joining a texel and its mask's, to average.
const VEIL_WORK: u64 = 2;

/// The message for a mask that cannot be used.
const UNUSABLE_MASK: &str = "an image's mask cannot be used";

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

/// An image's colour and opacity as paint.
struct Picture {
    /// The pixels.
    pixels: Plane<[u8; 4]>,
}

/// What a band wants of the rows of an image's parts.
struct Reach<'walks> {
    /// The place in the band.
    view: &'walks View,
    /// The walks.
    walks: &'walks Walks,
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

/// Where rows come from.
struct Source<'data> {
    /// What is held decoded.
    decoded: Option<Rc<Decoded>>,
    /// A decoder at the start, unless one is known to be open.
    fresh: Option<Cursor<'data>>,
    /// The layout.
    layout: Layout,
    /// The stream, which a decoder may open again, and the parameters.
    stream: Option<(Resolved, Object)>,
}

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

/// An image's rows, as unfiltered data holds them.
pub(crate) struct Rows<'data> {
    /// Where they come from.
    cursor: Cursor<'data>,
    /// Bytes per row.
    stride: usize,
    /// Its colours are YCC, which become RGB: samples per pixel, and the channel that is no colour.
    ycc: Option<(usize, Option<usize>)>,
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

    fn work(&self) -> u64 {
        // A veiled texel is read twice, then joined.
        let veiled = self
            .veil
            .as_ref()
            .map_or(0, |veil| veil.1.work().saturating_add(VEIL_WORK));
        self.main.1.work().saturating_add(veiled)
    }
}

impl Header {
    /// Decodes `encoded`, which `again` opens anew, held whole, toward what `view` shows.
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
                let mut read = data::all(job, encoded, again, (most, codec::jpx::ROOM))?;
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
    fn made(&self, job: &Job<'_>, held: codec::Held) -> Result<Decoded, PdfError> {
        let size = self.size();
        let colored = self.role == Role::Colour && self.space.is_none();
        let mut image = Decoded::new(job, held, colored)?;
        let layout = &mut image.layout;
        if self.coding != Coding::Jpx && [layout.columns, layout.height] != size {
            job.warn("8.9.5", "an image's data is not of its Width and Height")?;
            let [width, height] = size;
            layout.columns = layout.columns.min(width);
            layout.height = layout.height.min(height);
        }
        Ok(image)
    }

    /// Reads the dictionary `owner` of an image of `role` whose last filter is `filter`.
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

    /// The source of the image `XObject` `stream` whose data opened as `samples`; `None` where
    /// nothing can be decoded, or not in the pass that measures.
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
                    toward: self.toward(view),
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

impl Part<'_> {
    /// Its columns and rows.
    const fn size(&self) -> [u32; 2] {
        let layout = self.samples.layout();
        [layout.columns, layout.height]
    }
}

impl Raster {
    /// Paints it: a stencil with the fill colour, the rest as it is.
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

impl Reach<'_> {
    /// The texels of the most bands from this one that fit `spare` bytes, and the page row after
    /// them; none where no later band would gain.
    fn ahead(&self, job: &Job<'_>, layout: &Layout, spare: u64) -> Option<(Area, i32)> {
        let (view, walks) = (self.view, self.walks);
        let last = view.placed.bounds().bottom;
        let band = i32::try_from(job.area.height()).ok()?.max(1_i32);
        let mut found = None;
        let (mut few, mut many) = (1_i32, i32::try_from(BAND_ROWS).ok()?);
        while few <= many {
            let count = few.saturating_add(many) >> 1_u32;
            let until = job
                .area
                .top
                .saturating_add(band.saturating_mul(count))
                .min(last);
            let area = Area {
                bottom: until.max(view.area.bottom),
                ..view.area
            };
            let window = walks.window(&view.placed, area);
            if swath_bytes(layout, window) <= spare {
                if until > job.area.bottom {
                    found = Some((window, until));
                }
                few = count.saturating_add(1);
            } else {
                many = count.saturating_sub(1);
            }
        }
        found
    }

    /// The decoder to read the band's rows from. A turned image's decoding would start again at
    /// each band, so it fills a swath for as many bands as may be held.
    fn cursor<'doc, 'data>(
        &self,
        job: &Job<'doc>,
        source: Source<'data>,
        cache: Option<&mut Cursors<'data>>,
    ) -> Result<Cursor<'data>, PdfError>
    where
        'doc: 'data,
    {
        let (view, walks) = (self.view, self.walks);
        let first = walks.first();
        let streamed = source.id().filter(|_id| !view.placed.rising());
        let Some(id) = streamed else {
            return source.opened(job, cache, first);
        };
        let Some(cursors) = cache else {
            return source.opened(job, None, first);
        };
        let layout = source.layout;
        let wanted = walks.window(&view.placed, view.area);
        if let Some(swath) = cursors.swath(id, layout, wanted) {
            return Ok(Cursor::swathed(&swath));
        }
        let spare = cursors.spare(job, &layout);
        let Some((window, until)) = self.ahead(job, &layout, spare) else {
            return source.opened(job, Some(cursors), first);
        };
        let from = u32::try_from(window.top).unwrap_or(0);
        let mut decoder = source.opened(job, Some(&mut *cursors), from)?;
        let swath = cursors.hold(job, (id, &mut decoder), (window, until))?;
        Ok(Cursor::swathed(&swath))
    }
}

impl<'data> Source<'data> {
    /// The source of what is held decoded.
    fn held(image: Rc<Decoded>) -> Self {
        let fresh = Some(Cursor::decoded(&image));
        let layout = image.layout;
        Self {
            decoded: Some(image),
            fresh,
            layout,
            stream: None,
        }
    }

    /// The stream's object.
    fn id(&self) -> Option<ObjectId> {
        self.stream.as_ref()?.0.id()
    }

    /// The decoder to read from row `first` on: one kept, else one at the start.
    fn opened<'doc>(
        self,
        job: &Job<'doc>,
        cache: Option<&mut Cursors<'data>>,
        first: u32,
    ) -> Result<Cursor<'data>, PdfError>
    where
        'doc: 'data,
    {
        if let Some((id, cursors)) = self.id().zip(cache)
            && let Some(kept) = cursors.take(id, self.layout, first)
        {
            return Ok(kept);
        }
        if let Some(fresh) = self.fresh {
            return Ok(fresh);
        }
        let Some((stored, parameters)) = self.stream else {
            return Err(job.objects.malformed());
        };
        let open = || data::coded(job, &stored).map(|found| found.data);
        let count = stages(job, stored.value(), SCAN_ROWS)?;
        Cursor::jpeg(job, &open, &parameters, Some(count))
    }
}

impl Unpacked<'_> {
    /// Takes how the colours of JPX data `made`, which `header` reads, are named, its channel
    /// beside them, and whether YCC becomes RGB (7.4.9, 8.9.5), as `coloured` reads them.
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

impl Rows<'_> {
    /// Reads row `index` into `out`, of its bytes per row, 0 past its data; rows come in order.
    /// The pixels its data holds whole.
    pub(crate) fn row(
        &mut self,
        job: &Job<'_>,
        index: u32,
        out: &mut Vec<u8>,
    ) -> Result<u32, PdfError> {
        self.cursor.seek(job, index)?;
        let got = self.cursor.row();
        let present = self.cursor.layout().present(got.len());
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
/// the colours: of JPX data where its file names none, the last where the space `given`, else the
/// data, names fewer colours, or where `count` and `inside` (`SMaskInData`) suggest (7.4.9).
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
        let extra = known.map_or_else(
            || count == 2 || count == 5 || (inside > 0 && count == 4),
            |wanted| wanted < count,
        );
        alpha = extra.then(|| count.saturating_sub(1));
    }
    (alpha, count.saturating_sub(usize::from(alpha.is_some())))
}

/// How a colour image's samples become paint, and whether its own opacity counts; `None` where
/// its space marks nothing.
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

/// The map `Decode` of `owner` gives, else `usual`; JPX data ignores it but as a mask (7.4.9).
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

/// What `Decode` of `owner` maps each component to, else `usual`, one pair a component: of
/// fewer pairs, none counts (8.9.5.2).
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

/// The bits per sample of `owner`, which are its own.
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
pub(crate) fn draw(run: &mut Run<'_, '_>, image: &Resolved) -> Result<(), PdfError> {
    let job = run.job;
    let Some(view) = View::new(run) else {
        return Ok(());
    };
    let made = stored(run, &view, image);
    job.tolerate(made, "8.9.5", UNUSABLE)?
        .flatten()
        .map_or(Ok(()), |raster| raster.paint(run))
}

/// Paints the inline image of `dictionary` whose data as stored `data` gives.
pub(crate) fn draw_inline(
    run: &mut Run<'_, '_>,
    dictionary: &Object,
    data: &mut dyn Pull,
) -> Result<(), PdfError> {
    let job = run.job;
    let Some(view) = View::new(run) else {
        return Ok(());
    };
    let made = inline(run, &view, dictionary, &mut *data);
    job.tolerate(made, "8.9.5", UNUSABLE)?
        .flatten()
        .map_or(Ok(()), |raster| raster.paint(run))
}

/// Inline data, read once in parts, counted while alive; each band reads it again, as it reads its
/// content again.
fn inline_data(job: &Job<'_>, data: &mut dyn Pull) -> Result<Rc<Chunks>, PdfError> {
    let chunks = Rc::new(data::chunked(job, data, codec::readable(job))?);
    job.lend(&chunks, chunks.bytes())?;
    Ok(chunks)
}

/// Whether the key `key` of `owner` is true.
fn flagged(job: &Job<'_>, owner: &Object, key: &[u8]) -> Result<bool, PdfError> {
    data::entry(job, owner, key).map(|found| matches!(*found.value(), Object::Boolean(true)))
}

/// An inline image on the band's pixels (8.9.7); it keeps no decoder.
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
    let mut opened = stream::undone(job.objects, &job.overlay, entries, Box::new(stored_data))?;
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
            let cursor = Cursor::jpeg(job, &open, &header.parameters, None)?;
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

/// The rendering intent `value` names, else `current` (8.6.5.8).
pub(crate) fn intended(value: &Object, current: Intent) -> Intent {
    data::name(value).map_or(current, state::intent)
}

/// The ranges of a colour key in `Mask` (8.9.6.4).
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

/// The masks beside the image `owner`: a soft one, else the opacity in its data, else an
/// explicit one or a colour key (11.6.4.3).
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

/// The space `given` an image's dictionary names where it has its data's `colours`, which they
/// are drawn in; none: they are drawn in their own (7.4.9, 8.9.5).
pub(crate) fn fitted(given: Option<&Rc<Space>>, colours: usize) -> Option<&Rc<Space>> {
    given.filter(|space| space.components() == colours)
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
fn side(job: &Job<'_>, owner: &Object, key: &[u8]) -> Result<u32, PdfError> {
    floored(data::entry(job, owner, key)?.value()).ok_or_else(|| job.objects.malformed())
}

/// A side or count `value`, floored; none for one that is no number or below 0 (8.9.5).
pub(crate) fn floored(value: &Object) -> Option<u32> {
    u32::try_from(Fixed::from_object(value)?.floor()).ok()
}

/// The windows the stages that decode `owner`'s data hold, at least one; their predictors' rows
/// (7.4.4.4) may be `most` of them.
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

/// An image `XObject` on the band's pixels.
// Its frame is gone before a stencil's pattern nests content.
#[inline(never)]
fn stored(
    run: &mut Run<'_, '_>,
    view: &View,
    image: &Resolved,
) -> Result<Option<Raster>, PdfError> {
    let job = run.job;
    let owner = image.value();
    let Some(role) = role(run, owner)? else {
        return Ok(None);
    };
    // What the caches keep gives way to what this image needs.
    run.caches.images.cursors.offer(job);
    run.caches.images.decoded.offer(job);
    let opened = data::coded(job, image)?;
    let header = Header::read(run, owner, opened.image, role)?;
    let from = header.source(job, &run.caches.images, view, (image, opened.data))?;
    if from.is_none() && !job.planes.measuring() {
        return Ok(None);
    }
    let masks = masking(run, view, owner, &header)?;
    let Some(drawn) = prepared(run, (owner, &header), from, masks)? else {
        return Ok(None);
    };
    rastered(job, view, drawn, Some(&mut run.caches.images.cursors)).map(Some)
}

/// The mask image `mask` of `role`; `None` as [`Header::source`] gives it.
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
        return Ok(None);
    };
    let samples = shared(job, owner, &header, source.layout)?;
    Ok(Some(Part { samples, source }))
}

/// The samples of the image `image`, a soft mask when `soft`, as unfiltered data holds them, held
/// whole only where its decoder gives them so; YCC that JPX data implies becomes RGB.
pub(crate) fn unpacked<'doc>(
    run: &mut Run<'_, 'doc>,
    image: &Resolved,
    soft: bool,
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
    let (mut profile, mut decoded) = (None, None);
    let cursor = match header.coding {
        Coding::Plain => {
            let layout = header.declared.ok_or_else(|| job.objects.malformed())?;
            Cursor::plain(layout, first, None)
        }
        Coding::Dct => {
            // Its own, as the rows outlive `open`'s borrow.
            let again = || data::coded(job, image).map(|found| found.data);
            Cursor::jpeg(job, &again, &header.parameters, None)?
        }
        Coding::Fax | Coding::Jbig2 | Coding::Jpx => {
            let held = header.held(job, header.size(), (&mut *first, &open))?;
            if let Some(codec::Implied::Profile(ref bytes)) = held.implied {
                profile = Some(bytes.clone());
            }
            let made = Rc::new(header.made(job, held)?);
            job.lend(&made, cursor::held_size(Some(&made)))?;
            let rows = Cursor::decoded(&made);
            decoded = Some(made);
            rows
        }
    };
    let layout = cursor.layout();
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
        jpx,
        matte: Vec::new(),
        opacity: false,
        profile: None,
        rows: Rows {
            cursor,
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
    }
    Ok(found)
}
