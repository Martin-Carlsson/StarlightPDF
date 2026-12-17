//! Inline images (ISO 32000-2:2020, 8.9.7).

use alloc::sync::Arc;

use crate::inline::{Data, End, WINDOW, begin, ending, expanded};
use crate::overlay::Object;
use crate::pull::Pull;
use crate::render::data::{self, Category};
use crate::render::interpret::{Run, content};
use crate::render::job::Job;
use crate::render::{allocate, colour, image};
use crate::{ErrorCode, PdfError};

/// Work of an inline image besides its entries and samples.
const INLINE_WORK: u64 = 256;

/// What [`read`] gives an inline image.
type Take<'take> = dyn FnMut(&mut Run<'_, '_>, &Object, &mut dyn Pull, bool, Option<&[u8]>) -> Result<(), PdfError>
    + 'take;

/// What [`taken`] gives.
type Taken = (Object, Arc<[u8]>, Option<Vec<u8>>);

/// Draws the image after `BI` and leaves the content after its `EI`.
///
/// # Errors
///
/// As [`read`] and [`image::draw_inline`]: [`ErrorCode::Malformed`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Unsupported`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
pub(crate) fn draw(
    run: &mut Run<'_, '_>,
    operations: &mut content::Operations<'_>,
) -> Result<(), PdfError> {
    read(
        run,
        operations,
        &mut |drawn, dictionary, data, known, _named| {
            if known && drawn.hidden == 0 {
                image::draw_inline(drawn, dictionary, data)
            } else {
                Ok(())
            }
        },
    )
}

/// Where the data of `dictionary` ends: as declared, else as counted when unfiltered.
///
/// # Errors
///
/// As [`data::entry`] and [`colour::resolve`]: [`ErrorCode::Malformed`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Unsupported`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
fn length(run: &mut Run<'_, '_>, dictionary: &Object) -> Result<End, PdfError> {
    let job = run.job;
    let value = |key: &[u8]| Ok(data::entry(job, dictionary, key)?.value().clone());
    ending(
        &value,
        &|found| Ok(image::floored(found).map(u64::from)),
        &mut || {
            let family = data::entry(job, dictionary, b"ColorSpace")?;
            if matches!(*family.value(), Object::Null) {
                return Ok(None);
            }
            let space = colour::resolve(job, &mut run.caches.spaces, &run.scope, &family)?;
            Ok(Some(u64::try_from(space.components()).unwrap_or(u64::MAX)))
        },
    )
}

/// Passes over an inline image's data, after `ID`, up to its `EI` found by scanning (8.9.7).
///
/// # Errors
///
/// Those of reading the content: [`ErrorCode::Malformed`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Unsupported`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
pub(crate) fn over(
    job: &Job<'_>,
    operations: &mut content::Operations<'_>,
) -> Result<(), PdfError> {
    let spend = |units: u64| job.spend(units);
    let warn = |message: &'static str| job.warn("8.9.7", message);
    Data::new(End::Scan, operations.input(), &spend, &warn).close()
}

/// Passes over the image after `BI`, drawing nothing, and leaves the content after its `EI`: the
/// name of the colour space resource it is in, where one.
///
/// # Errors
///
/// As [`read`]: [`ErrorCode::Malformed`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Unsupported`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
pub(crate) fn pass(
    run: &mut Run<'_, '_>,
    operations: &mut content::Operations<'_>,
) -> Result<Option<Vec<u8>>, PdfError> {
    let mut found = None;
    read(
        run,
        operations,
        &mut |_run, _dictionary, _data, _known, named| {
            found = named.map(<[u8]>::to_vec);
            Ok(())
        },
    )?;
    Ok(found)
}

/// `error`, of an inline image's entries, after its data where lenient and `error` is malformed:
/// so that content, not the data, follows (8.9.7).
///
/// # Errors
///
/// Those of reading on, as [`content::Operations::data`] and [`over`]: [`ErrorCode::Malformed`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Unsupported`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
fn passed(
    job: &Job<'_>,
    operations: &mut content::Operations<'_>,
    error: PdfError,
) -> Result<PdfError, PdfError> {
    if error.code() == ErrorCode::Malformed && !job.objects.strict() && operations.data(job)? {
        over(job, operations)?;
    }
    Ok(error)
}

/// Reads the image after `BI`, giving `with` its dictionary, its data as stored, whether its
/// colour space is known and the name of the resource it is, where one, and leaves the content
/// after its `EI`.
///
/// # Errors
///
/// Those `with` gives, else those of reading the image: [`ErrorCode::Malformed`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Unsupported`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
fn read(
    run: &mut Run<'_, '_>,
    operations: &mut content::Operations<'_>,
    with: &mut Take<'_>,
) -> Result<(), PdfError> {
    let job = run.job;
    // Setting up an image allocates as no operator does.
    job.spend(INLINE_WORK)?;
    let read = operations.image_entries(job);
    let entries = match read {
        Ok(found) => expanded(found),
        Err(error) => return Err(passed(job, operations, error)?),
    };
    let reader = operations.input();
    begin(reader)?;
    let mut dictionary = Object::Dictionary(entries);
    let (mut known, mut resource) = (true, None);
    if let Some(Object::Name(name)) = dictionary.get(b"ColorSpace")
        && !matches!(
            name.as_slice(),
            b"DeviceCMYK" | b"DeviceGray" | b"DeviceRGB"
        )
    {
        let found = data::named(job, &run.scope, Category::ColorSpace, &name)
            .and_then(|named| named.map(|space| space.small(job)).transpose());
        let message = "an inline image's colour space cannot be read";
        match job.tolerate(found, "8.9.7", message)? {
            Some(Some(space)) => {
                dictionary.set(b"ColorSpace", Some(space));
                resource = Some(name);
            }
            Some(None) => {
                job.warn("7.8.3", "a colour space is missing")?;
                known = false;
            }
            None => known = false,
        }
    }
    if !known {
        dictionary.set(b"ColorSpace", None);
    }
    let declared = job.tolerate(
        length(run, &dictionary),
        "8.9.7",
        "an inline image's length cannot be told",
    )?;
    let spend = |units: u64| job.spend(units);
    let warn = |message: &'static str| job.warn("8.9.7", message);
    let mut data = Data::new(declared.unwrap_or(End::Scan), reader, &spend, &warn);
    let drawn = with(run, &dictionary, &mut data, known, resource.as_deref());
    // Whatever became of the image, content starts after it.
    if let Err(error) = drawn.as_ref()
        && error.code() != ErrorCode::Malformed
    {
        return drawn;
    }
    data.close()?;
    drawn
}

/// Takes the image after `BI` as [`read`] does, its data whole, without a colour space that
/// cannot be read: held, as it grows and once copied, beside all else held.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] where no image is read, [`ErrorCode::LimitExceeded`] if its data does not fit, else as [`read`]: [`ErrorCode::Malformed`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Unsupported`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
pub(crate) fn taken(
    run: &mut Run<'_, '_>,
    operations: &mut content::Operations<'_>,
) -> Result<Taken, PdfError> {
    let mut found = None;
    read(
        run,
        operations,
        &mut |reading, dictionary, data, _known, named| {
            let job = reading.job;
            let (mut held, mut buffer) = (Vec::new(), [0; WINDOW]);
            let wide = |count: usize| u64::try_from(count).unwrap_or(u64::MAX);
            loop {
                let count = data.pull(&mut buffer)?;
                if count == 0 {
                    break;
                }
                let length = held.len().saturating_add(count);
                if length > held.capacity() {
                    let grown = held.capacity().saturating_mul(2).max(length);
                    job.fits(wide(grown))?;
                    let extra = grown.saturating_sub(held.len());
                    allocate::reserve(&mut held, extra, job.objects.operation())?;
                }
                held.extend_from_slice(buffer.get(..count).unwrap_or_default());
            }
            // The copy beside it.
            job.fits(wide(held.len().saturating_add(held.capacity())))?;
            let whole = Arc::from(held);
            found = Some((dictionary.clone(), whole, named.map(<[u8]>::to_vec)));
            Ok(())
        },
    )?;
    found.ok_or_else(|| run.job.objects.malformed())
}
