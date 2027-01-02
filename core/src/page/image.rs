//! Drawing an image file on a page (ISO 32000-2:2020, 8.9).
//!
//! Numbers are fixed point, [`SCALE`] units per point, so placement is exact to that unit.

use alloc::sync::Arc;
use core::iter;

use super::Page;
use super::append::{Resource, Stamp, append, opacity};
use super::display::{Affine, SCALE, decimal, fixed};
use crate::drawing::{BlendMode, DrawImageOptions};
use crate::images::ImageFormat;
use crate::input::Source;
use crate::objects::ObjectId;
use crate::overlay::{Data, Dictionary, Object, Overlay, Produce, Reading};
use crate::pull::Pull;
use crate::raster::{self, Fax, Filter, Image, Profile};
use crate::store::Objects;
use crate::{ErrorCode, PdfError};

/// The operation errors name.
const DRAW: &str = "Page::draw_image";

/// A stream of an image file.
#[derive(Clone, Copy, Debug)]
enum Kind {
    /// The samples of a strip, 0 where the image is one.
    Data(usize),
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
            Kind::Data(_) | Kind::Mask => self.image.held(),
            Kind::Profile => 0,
        }
    }

    fn length(&self, _asking: Objects<'_>) -> Result<u64, PdfError> {
        Ok(match self.kind {
            Kind::Data(strip) => self.image.length(strip),
            Kind::Mask => self.image.mask().map_or(0, |mask| mask.1),
            Kind::Profile => self.image.profile().map_or(0, Profile::length),
        })
    }

    fn reader<'asking>(
        &self,
        _asking: Objects<'asking>,
    ) -> Result<Box<dyn Pull + 'asking>, PdfError> {
        Ok(match self.kind {
            Kind::Data(strip) => self.image.data(strip),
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
    /// The Exif or TIFF orientation it is shown in.
    orientation: u8,
    /// Its displayed width and height.
    sides: [i128; 2],
}

impl Picture {
    /// Draws it on `page` with its top-left corner at `corner`, as `stamp` says where given
    /// (ISO 32000-2:2020, 8.8, 8.9.5): an `XObject` painted as [`append`] does.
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
        let strips = self.image.strips();
        let placed = place(self.orientation, self.sides, corner)
            .and_then(|matrix| {
                if strips == 1 {
                    Some(matrix)
                } else {
                    by_samples(&self.image, matrix)
                }
            })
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
                    count: strips.saturating_add(2),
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
    /// [`ErrorCode::InvalidArgument`] for a size not positive, not finite or out of range, an opacity outside 0 to 1, or a `frame` the file has not, [`ErrorCode::NotSeekable`] for a forward-only source, [`ErrorCode::Unsupported`] for an image format or feature not read, [`ErrorCode::Malformed`] for a damaged image file or, under strict, an ICC profile not of its colour space, [`ErrorCode::LimitExceeded`] past a limit or the fixed-point range, [`ErrorCode::Io`] if a source fails, [`ErrorCode::BudgetExceeded`] out of memory.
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
        let other = options
            .format
            .is_some_and(|format| format != ImageFormat::Tiff);
        if options.frame != 0 && (other || !raster::several(source)?) {
            return Err(invalid());
        }
        let shown = opacity(options.opacity, operation)?;
        let image = raster::read(
            source,
            (options.format, options.frame),
            objects.decoded_limit(),
        )?;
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

/// `matrix`, of the unit square, for a square of the samples of `image`.
fn by_samples(image: &Image, [xu, yu, xv, yv, x0, y0]: Affine) -> Option<Affine> {
    let (columns, rows) = (i128::from(image.width()), i128::from(image.height()));
    Some([
        xu.checked_div(columns)?,
        yu.checked_div(columns)?,
        xv.checked_div(rows)?,
        yv.checked_div(rows)?,
        x0,
        y0,
    ])
}

/// Draws the image file in `source` on `page` as `options` say.
///
/// # Errors
///
/// [`ErrorCode::InvalidArgument`] for a corner not finite or out of range, [`ErrorCode::StaleHandle`] for an image of strips once the document changed, else as [`Picture::read`] and [`Picture::append`].
pub(super) fn draw(
    page: &Page,
    source: &Source,
    options: &DrawImageOptions,
) -> Result<(), PdfError> {
    let [Some(left), Some(top)] = [options.x, options.y].map(fixed) else {
        return Err(PdfError::new(ErrorCode::InvalidArgument, DRAW));
    };
    let picture = Picture::read(page.store.objects(DRAW), source, options)?;
    if picture.image.strips() == 1 {
        return picture.append(page, [left, top], None);
    }
    // Strips are paid for one by one: a failure drops the stage, which gives all back.
    let reading = Reading::new(&page.overlay);
    let stage = Arc::new(reading.stage(&page.store, DRAW)?);
    picture.append(&Page::new(page.id, &page.store, &stage), [left, top], None)?;
    reading.merge(&stage, DRAW)
}

/// The entry `key` of a dictionary.
fn entry(key: &[u8], value: Object) -> (Vec<u8>, Object) {
    (key.to_vec(), value)
}

/// The filter of strip `strip` of `image` and its parameters; none for unfiltered samples (ISO
/// 32000-2:2020, 7.4.4.4, 7.4.6, 7.4.8).
fn filtered(image: &Image, strip: usize) -> Dictionary {
    let number = |value: u32| Object::Integer(i64::from(value));
    let (filter, parameters) = match image.filter() {
        None => return Vec::new(),
        Some(Filter::Ccitt { black_is_one, fax }) => {
            let rows = image.rows(strip);
            let coding = match fax {
                Fax::Group3 => number(0),
                // Any number of lines may follow one coded alone.
                Fax::Group3Mixed => number(rows),
                Fax::Group4 => Object::Integer(-1),
            };
            let parameters = vec![
                entry(b"K", coding),
                entry(b"Columns", number(image.width())),
                entry(b"Rows", number(rows)),
                entry(b"EndOfLine", Object::Boolean(!matches!(fax, Fax::Group4))),
                entry(b"EndOfBlock", Object::Boolean(false)),
                entry(b"BlackIs1", Object::Boolean(black_is_one)),
            ];
            (&b"CCITTFaxDecode"[..], parameters)
        }
        Some(Filter::Dct { transform }) => (
            &b"DCTDecode"[..],
            transform
                .map(|applies| entry(b"ColorTransform", number(u32::from(applies))))
                .into_iter()
                .collect(),
        ),
        Some(Filter::Png { colors }) => (
            &b"FlateDecode"[..],
            vec![
                entry(b"Predictor", number(15)),
                entry(b"Colors", number(u32::from(colors))),
                entry(b"BitsPerComponent", number(u32::from(image.bits()))),
                entry(b"Columns", number(image.width())),
            ],
        ),
    };
    let mut entries = vec![entry(b"Filter", name(filter))];
    if !parameters.is_empty() {
        entries.push(entry(b"DecodeParms", Object::Dictionary(parameters)));
    }
    entries
}

/// Adds the strips of `image`, each as `strip` gives it, and a form `XObject` that paints them.
///
/// A sample is a unit, so that strips meet at whole numbers, and the form a transparency group, so
/// that an opacity applies to them as one image (ISO 32000-2:2020, 8.10.1, 11.4.7, 11.6.6).
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::LimitExceeded`] out of object numbers.
fn form(
    overlay: &Overlay,
    image: &Image,
    strip: &dyn Fn(usize) -> Object,
    operation: &'static str,
) -> Result<ObjectId, PdfError> {
    let count = image.strips();
    // All first, so that a failure adds none.
    for index in 0..count {
        overlay.pay(&strip(index), None, operation)?;
    }
    let width = image.width();
    let mut bottom = image.height();
    let mut content = String::new();
    let mut listed = Vec::new();
    for index in 0..count {
        let label = format!("Im{index}");
        let rows = image.rows(index);
        bottom = bottom.saturating_sub(rows);
        let painted = format!("q {width} 0 0 {rows} 0 {bottom} cm /{label} Do Q\n");
        content.push_str(&painted);
        let id = overlay.add(strip(index), operation)?;
        listed.push((label.into_bytes(), Object::Reference(id)));
    }
    let corners = [0, 0, width, image.height()].map(|side| Object::Integer(i64::from(side)));
    let group = vec![entry(b"S", name(b"Transparency"))];
    let resources = vec![entry(b"XObject", Object::Dictionary(listed))];
    let entries = vec![
        entry(b"Subtype", name(b"Form")),
        entry(b"BBox", Object::Array(corners.to_vec())),
        entry(b"Group", Object::Dictionary(group)),
        entry(b"Resources", Object::Dictionary(resources)),
    ];
    let data = Data::Bytes(content.into_bytes().into());
    overlay.add(Object::Stream(entries, Box::new(data)), operation)
}

/// The name `bytes`.
fn name(bytes: &[u8]) -> Object {
    Object::Name(bytes.to_vec())
}

/// The `cm` operands that paint the unit square as an image shown in Exif `orientation`
/// (CIPA DC-008-2019, 4.6.4 A), which a TIFF's is (TIFF 6.0, 8).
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

/// Adds `shared` as an image `XObject`, or a form `XObject` of its strips, with its soft mask and ICC
/// profile, its data read from the file at save (ISO 32000-2:2020, 7.4.8, 8.6.5.5, 8.6.6.3, 8.9.5,
/// 11.6.5.3).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a palette of fewer than three bytes, [`ErrorCode::LimitExceeded`] out of object numbers, [`ErrorCode::BudgetExceeded`] out of memory.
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
    let head = |rows: u32, family: Object, depth: u8| {
        vec![
            entry(b"Subtype", name(b"Image")),
            entry(b"Width", Object::Integer(i64::from(shared.width()))),
            entry(b"Height", Object::Integer(i64::from(rows))),
            entry(b"ColorSpace", family),
            entry(b"BitsPerComponent", Object::Integer(i64::from(depth))),
        ]
    };
    let soft = match shared.mask() {
        Some((mask_bits, _)) => {
            let mask = head(shared.height(), name(b"DeviceGray"), mask_bits);
            Some(overlay.add(Object::Stream(mask, part(Kind::Mask)), operation)?)
        }
        None => None,
    };
    let strip = |index| {
        let mut entries: Dictionary = head(shared.rows(index), space.clone(), shared.bits());
        if shared.decode_inverted() {
            let pairs = iter::repeat([Object::Integer(1), Object::Integer(0)]);
            entries.push(entry(
                b"Decode",
                Object::Array(pairs.take(usize::from(components)).flatten().collect()),
            ));
        }
        entries.extend(soft.map(|mask| entry(b"SMask", Object::Reference(mask))));
        entries.extend(filtered(shared, index));
        Object::Stream(entries, part(Kind::Data(index)))
    };
    if shared.strips() == 1 {
        overlay.add(strip(0), operation)
    } else {
        form(overlay, shared, &strip, operation)
    }
}
