//! Meshes whose vertices hold colours, turned grey: each colour weighed into one component, the
//! rest copied (ISO 32000-2:2020, 8.7.4.5.5 to 8.7.4.5.8).

use alloc::sync::Arc;

use crate::PdfError;
use crate::deflate::Deflate;
use crate::overlay::{Data, Dictionary, Object, Overlay};
use crate::progress::Progress;
use crate::pull::Pull;
use crate::render::colour::{self, Converter, Intent, Spaces};
use crate::render::data;
use crate::render::fixed::{Fixed, quotient, saturated};
use crate::render::function::VALUES;
use crate::render::job::Job;
use crate::render::optimize::gray::shade::number;
use crate::render::optimize::gray::{
    Behind, GRAY, background, defaulted, grey, readable, scoped, standing,
};
use crate::render::optimize::resample::smaller;
use crate::render::optimize::walk::within;
use crate::render::shading;
use crate::store::Objects;
use crate::stream::{self, as_stored, staged};
use crate::writer::{Body, CHUNK, Make, Rewrite, measure, since};

/// The fewest bits a grey component is written in: those that hold each grey a pixel shows
/// (8.7.4.5.5, 10.4.2.2).
const LEAST: u32 = 8;

/// The numbers a mesh's dictionary gives its data's layout.
#[derive(Clone, Copy)]
struct Layout {
    /// The bits of a component.
    component: u32,
    /// The bits of a coordinate.
    coordinate: u32,
    /// The bits of a flag; none in type 5.
    flag: u32,
    /// The type, 4 to 7.
    kind: i64,
}

/// A mesh turned grey, the same bytes each time.
struct Mesh<'run> {
    /// The data as stored.
    data: Data,
    /// What each colour component decodes to.
    decode: Vec<[Fixed; 2]>,
    /// Its colour space.
    family: Object,
    /// The filters undone.
    filters: Vec<(Vec<u8>, Object)>,
    /// Deflated.
    flate: bool,
    /// The rendering intent it is drawn with.
    intent: Intent,
    /// The layout.
    layout: Layout,
    /// The source's objects.
    objects: Objects<'run>,
    /// The changes.
    overlay: Arc<Overlay>,
    /// Told of progress, and may cancel.
    progress: Option<&'run dyn Progress>,
    /// The resources that draw it.
    resources: Object,
}

/// What a mesh's dictionary says of its data.
struct Read {
    /// Its background, grey.
    behind: Option<Object>,
    /// What each colour component decodes to.
    decode: Vec<[Fixed; 2]>,
    /// Its colour space.
    family: Object,
    /// The layout.
    layout: Layout,
    /// What its coordinates decode to.
    places: Vec<Fixed>,
}

/// Bits read from the data, highest first.
struct Reading<'data> {
    /// How many bits are held.
    count: u32,
    /// The data.
    data: Box<dyn Pull + 'data>,
    /// The bits held.
    held: u64,
}

/// Bits written, highest first, then deflated.
struct Writing {
    /// How many bits are held.
    count: u32,
    /// The coder.
    deflate: Deflate,
    /// Deflated.
    flate: bool,
    /// The bits held.
    held: u64,
    /// The bytes of the item being written.
    item: Vec<u8>,
    /// Bytes deflated and not yet given.
    packed: Vec<u8>,
}

impl Make for Mesh<'_> {
    fn write(&self, out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>) -> Result<(), PdfError> {
        within(self.objects, &self.overlay, self.progress, |job| {
            let mut spaces = Spaces::default();
            let scope = scoped(job, &self.resources)?;
            let family = data::resolve(job, &self.family)?;
            let space = colour::resolve(job, &mut spaces, &scope, &family)?;
            let mut converter = Converter::new(job, &space, self.intent)?;
            let mut packed = Vec::new();
            let deflate = Deflate::new(&mut packed);
            // Its header is the deflated data's alone.
            if !self.flate {
                packed.clear();
            }
            let mut writing = Writing {
                count: 0,
                deflate,
                flate: self.flate,
                held: 0,
                item: Vec::new(),
                packed,
            };
            let mut reading = Reading {
                count: 0,
                data: self.open(job)?,
                held: 0,
            };
            // An item the data ends within is not drawn, nor written (8.7.4.5).
            while readable(self.item(job, &mut converter, &mut reading, &mut writing))?
                .is_some_and(|more| more)
            {
                writing.commit(out)?;
            }
            writing.finish(out)
        })
    }
}

impl Mesh<'_> {
    /// Copies the next colour, grey.
    fn colour(
        &self,
        job: &Job<'_>,
        converter: &mut Converter,
        reading: &mut Reading<'_>,
        writing: &mut Writing,
    ) -> Result<(), PdfError> {
        let width = self.layout.component;
        let most = u32::MAX >> 32_u32.saturating_sub(width);
        let mut values = [Fixed::default(); VALUES];
        for (slot, &[low, high]) in values.iter_mut().zip(&self.decode) {
            let raw = reading
                .field(width)?
                .ok_or_else(|| job.objects.malformed())?;
            let span = i128::from(high.bits()).saturating_sub(i128::from(low.bits()));
            let moved = quotient(span.saturating_mul(i128::from(raw)), i128::from(most));
            *slot = Fixed::from_bits(saturated(
                i128::from(low.bits()).saturating_add(moved.unwrap_or(0)),
            ));
        }
        let given = values.get(..self.decode.len()).unwrap_or_default();
        let tone = u64::from(grey(converter.rgb(job, given)?));
        let wide = width.max(LEAST);
        let top = u32::MAX >> 32_u32.saturating_sub(wide);
        let scaled = tone
            .saturating_mul(u64::from(top))
            .saturating_add(0x7FFF)
            .checked_div(0xFFFF)
            .unwrap_or(0);
        writing.put(u32::try_from(scaled).unwrap_or(top), wide);
        Ok(())
    }

    /// Copies the next vertex, or patch, its colours grey; `false` at the end of the data.
    fn item(
        &self,
        job: &Job<'_>,
        converter: &mut Converter,
        reading: &mut Reading<'_>,
        writing: &mut Writing,
    ) -> Result<bool, PdfError> {
        let malformed = || job.objects.malformed();
        let Some(first) = reading.byte()? else {
            return Ok(false);
        };
        (reading.held, reading.count) = (u64::from(first), 8);
        let layout = self.layout;
        let (points, colours) = if layout.kind < 6 {
            (1_u32, 1_u32)
        } else {
            let flag = reading.field(layout.flag)?.ok_or_else(malformed)?;
            writing.put(flag, layout.flag);
            let shared = if flag > 0 { 4 } else { 0 };
            let all = if layout.kind == 6 { 12_u32 } else { 16 };
            (all.saturating_sub(shared), if flag > 0 { 2 } else { 4 })
        };
        for _ in 0..points {
            if layout.kind == 4 {
                let flag = reading.field(layout.flag)?.ok_or_else(malformed)?;
                writing.put(flag, layout.flag);
            }
            for _ in 0_u8..2 {
                let coordinate = reading.field(layout.coordinate)?.ok_or_else(malformed)?;
                writing.put(coordinate, layout.coordinate);
            }
            if layout.kind < 6 {
                self.colour(job, converter, reading, writing)?;
            }
        }
        if layout.kind >= 6 {
            for _ in 0..colours {
                self.colour(job, converter, reading, writing)?;
            }
        }
        reading.count = 0;
        writing.align();
        Ok(true)
    }

    /// Its data, decoded.
    fn open<'job>(&self, job: &Job<'job>) -> Result<Box<dyn Pull + 'job>, PdfError> {
        let objects = job.objects;
        let stored = as_stored(objects, &self.data)?;
        Ok(staged(objects, &job.overlay, stored, self.filters.clone())?.0)
    }
}

impl Reading<'_> {
    /// The next byte; none at the end.
    fn byte(&mut self) -> Result<Option<u8>, PdfError> {
        let mut one = [0_u8];
        let count = self.data.pull(&mut one)?;
        Ok(one.first().copied().filter(|_byte| count > 0))
    }

    /// The next number of `width` bits, at most 32; none past the end.
    fn field(&mut self, width: u32) -> Result<Option<u32>, PdfError> {
        while self.count < width {
            let Some(next) = self.byte()? else {
                return Ok(None);
            };
            self.held = self.held.wrapping_shl(8) | u64::from(next);
            self.count = self.count.saturating_add(8);
        }
        self.count = self.count.saturating_sub(width);
        let mask = u64::from(u32::MAX >> 32_u32.saturating_sub(width));
        Ok(u32::try_from(self.held.wrapping_shr(self.count) & mask).ok())
    }
}

impl Writing {
    /// Pads the item to a whole byte.
    fn align(&mut self) {
        if self.count > 0 {
            let shift = 8_u32.saturating_sub(self.count);
            self.item
                .push(u8::try_from(self.held.wrapping_shl(shift) & 0xFF).unwrap_or(0));
            (self.held, self.count) = (0, 0);
        }
    }

    /// Deflates the item, or when plain gathers it, giving what is gathered to `out`.
    fn commit(
        &mut self,
        out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>,
    ) -> Result<(), PdfError> {
        if self.flate {
            self.deflate.write(&self.item, &mut self.packed);
        } else {
            self.packed.extend_from_slice(&self.item);
        }
        self.item.clear();
        if self.packed.len() >= CHUNK {
            out(&self.packed)?;
            self.packed.clear();
        }
        Ok(())
    }

    /// Ends the data.
    fn finish(
        mut self,
        out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>,
    ) -> Result<(), PdfError> {
        if self.flate {
            self.deflate.finish(&mut self.packed);
        }
        out(&self.packed)
    }

    /// Writes `value` in `width` bits.
    fn put(&mut self, value: u32, width: u32) {
        self.held = self.held.wrapping_shl(width) | u64::from(value);
        self.count = self.count.saturating_add(width);
        while self.count >= 8 {
            self.count = self.count.saturating_sub(8);
            self.item
                .push(u8::try_from(self.held.wrapping_shr(self.count) & 0xFF).unwrap_or(0));
        }
    }
}

/// The mesh `entries` and `data` of `run`, drawn with `resources` and `intent`, its colours in
/// its vertices, grey, of 8 bits at least, deflated where smaller from PDF 1.2 (7.4.4); none for
/// one grey already or that cannot be read, but in `DeviceGray` in the `DefaultGray` that stands
/// for it there, which grey resources no longer hold (8.6.5.6).
pub(super) fn change<'run>(
    run: &Rewrite<'run>,
    overlay: &Arc<Overlay>,
    (resources, intent, entries): (&Object, Intent, &Dictionary),
    data: &Data,
) -> Result<Option<(Dictionary, Body<'run>)>, PdfError> {
    if entries.iter().any(|pair| pair.0 == b"Function") {
        return Ok(None);
    }
    let made = greyed(run, overlay, (resources, intent, entries), data)?;
    if made.is_some() || matches!(*resources, Object::Null) {
        return Ok(made);
    }
    let owner = Object::Dictionary(entries.clone());
    let stood = within(run.objects, overlay, run.progress, |job| {
        let family = data::entry(job, &owner, b"ColorSpace")?;
        standing(job, resources, entries, data::name(family.value()))
    });
    Ok(readable(stood)?
        .flatten()
        .map(|found| (found, Body::Kept(data.clone()))))
}

/// [`change`], but none for a mesh that stays in colour.
fn greyed<'run>(
    run: &Rewrite<'run>,
    overlay: &Arc<Overlay>,
    (resources, intent, entries): (&Object, Intent, &Dictionary),
    data: &Data,
) -> Result<Option<(Dictionary, Body<'run>)>, PdfError> {
    let objects = run.objects;
    let owner = Object::Dictionary(entries.clone());
    let Some(filters) = readable(stream::filters(objects, run.overlay, entries.clone()))? else {
        return Ok(None);
    };
    let progress = run.progress;
    let Some(found) = within(objects, overlay, progress, |job| {
        read(job, (resources, intent), &owner)
    })?
    else {
        return Ok(None);
    };
    let mut made = Mesh {
        data: data.clone(),
        decode: found.decode,
        family: found.family,
        filters,
        flate: false,
        intent,
        layout: found.layout,
        objects,
        overlay: Arc::clone(overlay),
        progress,
        resources: resources.clone(),
    };
    let Some(plain) = readable(measure(&made))? else {
        return Ok(None);
    };
    made.flate = since(run.version, 2);
    let deflated = if made.flate { measure(&made)? } else { plain };
    made.flate &= smaller(plain, deflated);
    let length = if made.flate { deflated } else { plain };
    let mut changed: Dictionary = entries
        .iter()
        .filter(|pair| {
            !matches!(
                pair.0.as_slice(),
                b"Background"
                    | b"BitsPerComponent"
                    | b"ColorSpace"
                    | b"DL"
                    | b"Decode"
                    | b"DecodeParms"
                    | b"Filter"
            )
        })
        .cloned()
        .collect();
    let mut bounds: Vec<Object> = found.places.into_iter().map(number).collect();
    bounds.extend([Object::Integer(0), Object::Integer(1)]);
    let bits = i64::from(found.layout.component.max(LEAST));
    changed.extend([
        (b"BitsPerComponent".to_vec(), Object::Integer(bits)),
        (b"ColorSpace".to_vec(), Object::Name(b"DeviceGray".to_vec())),
        (b"Decode".to_vec(), Object::Array(bounds)),
    ]);
    if made.flate {
        changed.push((b"Filter".to_vec(), Object::Name(b"FlateDecode".to_vec())));
    }
    if let Some(behind) = found.behind {
        changed.push((b"Background".to_vec(), behind));
    }
    Ok(Some((changed, Body::Made(length, Box::new(made)))))
}

/// Whether the mesh dictionary `owner`, drawn with `resources` and `intent`, stays as it is.
pub(super) fn stays(
    job: &Job<'_>,
    drawing: (&Object, Intent),
    owner: &Object,
) -> Result<bool, PdfError> {
    Ok(read(job, drawing, owner)?.is_none())
}

/// What the mesh dictionary `owner`, drawn with `resources` and `intent`, says of its data; none
/// where it cannot be read, paints nothing or the renderer refuses it, and so stays (8.6.6.4,
/// 8.7.4.3).
fn read(
    job: &Job<'_>,
    (resources, intent): (&Object, Intent),
    owner: &Object,
) -> Result<Option<Read>, PdfError> {
    let whole = |key: &[u8]| -> Result<Option<i64>, PdfError> {
        let found = data::entry(job, owner, key)?;
        Ok(Fixed::from_object(found.value()).map(Fixed::floor))
    };
    let bits = |key: &[u8]| -> Result<Option<u32>, PdfError> {
        Ok(whole(key)?.and_then(|found| u32::try_from(found).ok()))
    };
    let (Some(kind), Some(coordinate), Some(component)) = (
        whole(b"ShadingType")?.filter(|found| (4..=7).contains(found)),
        bits(b"BitsPerCoordinate")?,
        bits(b"BitsPerComponent")?,
    ) else {
        return Ok(None);
    };
    let given = if kind == 5 {
        Some(0)
    } else {
        bits(b"BitsPerFlag")?
    };
    let Some(flag) = given.filter(|found| *found <= 8) else {
        return Ok(None);
    };
    if coordinate == 0 || coordinate > 32 || component == 0 || component > 16 {
        return Ok(None);
    }
    let mut spaces = Spaces::default();
    let scope = scoped(job, resources)?;
    let family = data::entry(job, owner, b"ColorSpace")?;
    if data::name(family.value()) == Some(b"DeviceGray".as_slice())
        && !defaulted(job, &scope, &GRAY)?
    {
        return Ok(None);
    }
    let Some(space) = readable(colour::resolve(job, &mut spaces, &scope, &family))? else {
        return Ok(None);
    };
    if !space.marks() {
        return Ok(None);
    }
    let behind = match background(job, (&space, intent), owner)? {
        Behind::Absent => None,
        Behind::Grey(found) => Some(found),
        Behind::Refused => return Ok(None),
    };
    let wanted = space.components();
    if VALUES < wanted {
        return Ok(None);
    }
    let Some(pairs) = readable(shading::mesh_decode(job, owner, wanted.saturating_add(2)))? else {
        return Ok(None);
    };
    Ok(Some(Read {
        behind,
        decode: pairs.get(2..).unwrap_or_default().to_vec(),
        family: family.value().clone(),
        layout: Layout {
            component,
            coordinate,
            flag,
            kind,
        },
        places: pairs.iter().take(2).flatten().copied().collect(),
    }))
}
