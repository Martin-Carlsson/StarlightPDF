//! Drawing an image file on a page (ISO 32000-2:2020, 8.9).
//!
//! Numbers are fixed point, [`SCALE`] units per point, so placement is exact to that unit.

use alloc::sync::Arc;
use core::iter;

use super::Page;
use super::append::{Resource, Stamp, append, opacity};
use super::display::{Affine, SCALE, decimal, fixed};
use crate::drawing::{BlendMode, DrawImageOptions};
use crate::input::Source;
use crate::objects::ObjectId;
use crate::overlay::{Data, Dictionary, Object, Overlay, Produce};
use crate::pull::Pull;
use crate::raster::{self, Filter, Image, Profile};
use crate::store::Objects;
use crate::{ErrorCode, PdfError};

/// The operation errors name.
const DRAW: &str = "Page::draw_image";

/// A stream of an image file.
#[derive(Clone, Copy, Debug)]
enum Kind {
    /// The samples.
    Data,
    /// The soft mask's samples.
    Mask,
    /// The ICC profile.
    Profile,
}

/// One stream of an image file, read from the file as it is written.
#[derive(Debug)]
struct Part {
    /// The image.
    image: Arc<Image>,
    /// Which stream.
    kind: Kind,
}

impl Produce for Part {
    fn charged(&self) -> bool {
        false
    }

    #[cfg(feature = "rendering")]
    fn held(&self) -> u64 {
        match self.kind {
            Kind::Data | Kind::Mask => self.image.held(),
            Kind::Profile => 0,
        }
    }

    fn length(&self, _asking: Objects<'_>) -> Result<u64, PdfError> {
        Ok(match self.kind {
            Kind::Data => self.image.length(),
            Kind::Mask => self.image.mask().map_or(0, |mask| mask.1),
            Kind::Profile => self.image.profile().map_or(0, Profile::length),
        })
    }

    fn reader<'asking>(
        &self,
        _asking: Objects<'asking>,
    ) -> Result<Box<dyn Pull + 'asking>, PdfError> {
        Ok(match self.kind {
            Kind::Data => self.image.data(),
            Kind::Mask => self.image.mask_data(),
            Kind::Profile => self.image.profile_data(),
        })
    }

    fn write(
        &self,
        asking: Objects<'_>,
        out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>,
    ) -> Result<(), PdfError> {
        raster::copy(&mut self.reader(asking)?, out)
    }
}

/// An image file read, and how it is drawn, checked.
pub(super) struct Picture {
    /// The image.
    image: Arc<Image>,
    /// Its opacity.
    opacity: f64,
    /// The operation errors name.
    operation: &'static str,
    /// The Exif orientation it is shown in.
    orientation: u8,
    /// Its displayed width and height.
    sides: [i128; 2],
}

impl Picture {
    /// Draws it on `page` with its top-left corner at `corner`, as `stamp` says where given
    /// (ISO 32000-2:2020, 8.8, 8.9.5): an image `XObject` painted as [`append`] does.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] for a placement past the fixed-point range, else as [`xobject`] and [`append`].
    pub(super) fn append(
        &self,
        page: &Page,
        corner: [i128; 2],
        stamp: Option<Stamp<'_, '_>>,
    ) -> Result<(), PdfError> {
        let placed = place(self.orientation, self.sides, corner)
            .ok_or_else(|| PdfError::new(ErrorCode::LimitExceeded, self.operation))?;
        append(
            page,
            self.operation,
            (self.opacity, BlendMode::Normal),
            (
                &format!("{} cm /", placed.map(decimal).join(" ")),
                &[(0, " Do".into())],
            ),
            (
                &[Resource {
                    category: b"XObject",
                    count: 3,
                    make: &|| {
                        xobject(&page.overlay, &self.image, self.operation).map(Object::Reference)
                    },
                    prefix: "Im",
                    same: None,
                }],
                &|_edits| Ok(()),
            ),
            stamp,
        )
    }

    /// Reads the image file in `source`, to draw as `options` say, their corner apart, for the
    /// operation of `objects`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::InvalidArgument`] for a size not positive, not finite or out of range, an opacity outside 0 to 1, or a `frame` other than 0, [`ErrorCode::NotSeekable`] for a forward-only source, [`ErrorCode::Unsupported`] for an image format or feature not read, [`ErrorCode::Malformed`] for a damaged image file or, under strict, an ICC profile not of its colour space, [`ErrorCode::LimitExceeded`] past a limit or the fixed-point range, [`ErrorCode::Io`] if a source fails, [`ErrorCode::BudgetExceeded`] out of memory.
    pub(super) fn read(
        objects: Objects<'_>,
        source: &Source,
        options: &DrawImageOptions,
    ) -> Result<Self, PdfError> {
        let operation = objects.operation();
        let invalid = || PdfError::new(ErrorCode::InvalidArgument, operation);
        let length = |given: Option<f64>| {
            given
                .map(|value| fixed(value).filter(|units| *units > 0).ok_or_else(invalid))
                .transpose()
        };
        let size = (length(options.width)?, length(options.height)?);
        if options.frame != 0 {
            return Err(invalid());
        }
        let shown = opacity(options.opacity, operation)?;
        let image = raster::read(source, options.format, objects.decoded_limit())?;
        if image.dropped_profile() {
            objects.deviation(
                "8.6.5.5",
                "an image's ICC profile is not of its colour space; the device space applies",
                None,
                None,
            )?;
        }
        let orientation = if options.ignore_orientation {
            1
        } else {
            image.orientation()
        };
        let sides = sides(&image, orientation, size)
            .ok_or_else(|| PdfError::new(ErrorCode::LimitExceeded, operation))?;
        Ok(Self {
            image: Arc::new(image),
            opacity: shown,
            operation,
            orientation,
            sides,
        })
    }

    /// Its displayed width and height.
    pub(super) const fn sides(&self) -> [i128; 2] {
        self.sides
    }
}

/// Draws the image file in `source` on `page` as `options` say.
///
/// # Errors
///
/// [`ErrorCode::InvalidArgument`] for a corner not finite or out of range, else as [`Picture::read`] and [`Picture::append`].
pub(super) fn draw(
    page: &Page,
    source: &Source,
    options: &DrawImageOptions,
) -> Result<(), PdfError> {
    let [Some(left), Some(top)] = [options.x, options.y].map(fixed) else {
        return Err(PdfError::new(ErrorCode::InvalidArgument, DRAW));
    };
    Picture::read(page.store.objects(DRAW), source, options)?.append(page, [left, top], None)
}

/// The `cm` operands that paint the unit square as an image shown in Exif `orientation`
/// (CIPA DC-008-2019, 4.6.4 A).
///
/// Its top-left corner at `corner` and of the `sides` across and down on the page as displayed;
/// `None` past the fixed-point range.
fn place(orientation: u8, [width, height]: [i128; 2], [left, top]: [i128; 2]) -> Option<Affine> {
    // The displayed fraction across and down, constant, u and v terms, of unit square u, v,
    // whose top row v = 1 holds the stored first row (8.9.4).
    let (across, down): ([i128; 3], [i128; 3]) = match orientation {
        2 => ([1, -1, 0], [1, 0, -1]),
        3 => ([1, -1, 0], [0, 0, 1]),
        4 => ([0, 1, 0], [0, 0, 1]),
        5 => ([1, 0, -1], [0, 1, 0]),
        6 => ([0, 0, 1], [0, 1, 0]),
        7 => ([0, 0, 1], [1, -1, 0]),
        8 => ([1, 0, -1], [1, -1, 0]),
        _ => ([0, 1, 0], [1, 0, -1]),
    };
    let terms = |start: i128, side: i128, fractions: [i128; 3]| -> Option<[i128; 3]> {
        let [constant, along_u, along_v] = fractions;
        Some([
            start.checked_add(side.checked_mul(constant)?)?,
            side.checked_mul(along_u)?,
            side.checked_mul(along_v)?,
        ])
    };
    let [x0, xu, xv] = terms(left, width, across)?;
    let [y0, yu, yv] = terms(top, height, down)?;
    Some([xu, yu, xv, yv, x0, y0])
}

/// The width and height of `image` shown in Exif `orientation`: those of `size`, one given keeping
/// the ratio, none at 72 DPI; `None` past the fixed-point range.
fn sides(image: &Image, orientation: u8, size: (Option<i128>, Option<i128>)) -> Option<[i128; 2]> {
    let (columns, rows) = (i128::from(image.width()), i128::from(image.height()));
    let (wide, high) = if orientation >= 5 {
        (rows, columns)
    } else {
        (columns, rows)
    };
    let ratio = |given: i128, by: i128, over: i128| given.checked_mul(by)?.checked_div(over);
    Some(match size {
        (Some(width), Some(height)) => [width, height],
        (Some(width), None) => [width, ratio(width, high, wide)?],
        (None, Some(height)) => [ratio(height, wide, high)?, height],
        (None, None) => [wide.checked_mul(SCALE)?, high.checked_mul(SCALE)?],
    })
}

/// Adds `shared` as an image `XObject`, with its soft mask and ICC profile, its data read from the
/// file at save (ISO 32000-2:2020, 7.4.4.4, 7.4.8, 8.6.5.5, 8.6.6.3, 8.9.5, 11.6.5.3).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a palette of fewer than three bytes, [`ErrorCode::LimitExceeded`] out of object numbers.
fn xobject(
    overlay: &Overlay,
    shared: &Arc<Image>,
    operation: &'static str,
) -> Result<ObjectId, PdfError> {
    let part = |kind| {
        Box::new(Data::Produced(Arc::new(Part {
            image: Arc::clone(shared),
            kind,
        })))
    };
    let name = |bytes: &[u8]| Object::Name(bytes.to_vec());
    let entry = |key: &[u8], value| (key.to_vec(), value);
    let components = shared.components();
    let base = match shared.profile() {
        Some(profile) => {
            let mut entries = vec![entry(b"N", Object::Integer(i64::from(components)))];
            if profile.compressed() {
                entries.push(entry(b"Filter", name(b"FlateDecode")));
            }
            let stream = overlay.add(Object::Stream(entries, part(Kind::Profile)), operation)?;
            Object::Array(vec![name(b"ICCBased"), Object::Reference(stream)])
        }
        None => name(match components {
            1 => b"DeviceGray",
            3 => b"DeviceRGB",
            _ => b"DeviceCMYK",
        }),
    };
    let space = match shared.palette() {
        Some(table) => {
            let high = table
                .len()
                .checked_div(3)
                .and_then(|entries| entries.checked_sub(1))
                .and_then(|high| i64::try_from(high).ok())
                .ok_or_else(|| PdfError::new(ErrorCode::Malformed, operation))?;
            Object::Array(vec![
                name(b"Indexed"),
                base,
                Object::Integer(high),
                Object::String(table.to_vec()),
            ])
        }
        None => base,
    };
    let (width, height) = (
        Object::Integer(i64::from(shared.width())),
        Object::Integer(i64::from(shared.height())),
    );
    let bits = Object::Integer(i64::from(shared.bits()));
    let head = |family: Object, depth: Object| {
        vec![
            entry(b"Subtype", name(b"Image")),
            entry(b"Width", width.clone()),
            entry(b"Height", height.clone()),
            entry(b"ColorSpace", family),
            entry(b"BitsPerComponent", depth),
        ]
    };
    let mut entries: Dictionary = head(space, bits.clone());
    if shared.decode_inverted() {
        let pairs = iter::repeat([Object::Integer(1), Object::Integer(0)]);
        entries.push(entry(
            b"Decode",
            Object::Array(pairs.take(usize::from(components)).flatten().collect()),
        ));
    }
    if let Some((mask_bits, _)) = shared.mask() {
        let mask = head(name(b"DeviceGray"), Object::Integer(i64::from(mask_bits)));
        let stream = overlay.add(Object::Stream(mask, part(Kind::Mask)), operation)?;
        entries.push(entry(b"SMask", Object::Reference(stream)));
    }
    match shared.filter() {
        Some(Filter::Dct) => entries.push(entry(b"Filter", name(b"DCTDecode"))),
        Some(Filter::Png { colors }) => {
            entries.push(entry(b"Filter", name(b"FlateDecode")));
            entries.push(entry(
                b"DecodeParms",
                Object::Dictionary(vec![
                    entry(b"Predictor", Object::Integer(15)),
                    entry(b"Colors", Object::Integer(i64::from(colors))),
                    entry(b"BitsPerComponent", bits),
                    entry(b"Columns", width),
                ]),
            ));
        }
        None => {}
    }
    overlay.add(Object::Stream(entries, part(Kind::Data)), operation)
}
