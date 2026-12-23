//! Streams stored with `FlateDecode` where that is smaller (ISO 32000-2:2020, 7.4.4; RFC 1951).

use crate::deflate::Deflate;
use crate::overlay::{Data, Dictionary, Object, Overlay};
use crate::progress::Progress;
use crate::store::Objects;
use crate::stream::{self, as_stored, staged};
use crate::writer::{
    Body, CHUNK, FLATE, Make, OPERATION, Rewrite, asking, digits, doubtful, external, report, size,
};
use crate::{ErrorCode, PdfError};

/// Decoded bytes between progress reports: a small stream may decode to much.
const PACE: u64 = 0x10_0000;

/// The most bytes deflate packs into one: 258 in a match of two bits at least (RFC 1951, 3.2.5,
/// 3.2.7).
pub(crate) const RATIO: u64 = 1032;

/// The filters undone before compressing: those that only expand or pack worse (7.4.2 to 7.4.5).
const UNDONE: [&[u8]; 4] = [
    b"ASCII85Decode",
    b"ASCIIHexDecode",
    b"LZWDecode",
    b"RunLengthDecode",
];

/// A stream's data decoded, then deflated.
struct Flated<'run> {
    /// The data as stored.
    data: Data,
    /// The filters undone and their parameters.
    filters: Vec<(Vec<u8>, Object)>,
    /// The source's objects.
    objects: Objects<'run>,
    /// The changes.
    overlay: &'run Overlay,
    /// Told of progress, and may cancel.
    progress: Option<&'run dyn Progress>,
}

impl Flated<'_> {
    /// Writes the data deflated in pieces to `out`, with the bytes decoded so far.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged object, data or filter parameter, [`ErrorCode::Unsupported`] for a filter it cannot undo, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed, and what `out` fails with.
    fn deflated<F>(&self, mut out: F) -> Result<(), PdfError>
    where
        F: FnMut(&[u8], u64) -> Result<(), PdfError>,
    {
        let stored = as_stored(self.objects, &self.data)?;
        let (mut decoded, _) = staged(
            self.objects,
            self.overlay,
            stored,
            self.filters.clone(),
            None,
        )?;
        let (mut packed, mut buffer) = (Vec::new(), vec![0; CHUNK]);
        let mut deflate = Deflate::new(&mut packed);
        let (mut total, mut unreported) = (0_u64, 0_u64);
        loop {
            let pulled = decoded.pull(&mut buffer)?;
            let Some(bytes) = buffer.get(..pulled).filter(|bytes| !bytes.is_empty()) else {
                break;
            };
            total = total.saturating_add(size(pulled));
            unreported = unreported.saturating_add(size(pulled));
            if unreported >= PACE {
                unreported = unreported.saturating_sub(PACE);
                // Not yet known: what was told is told again.
                report(self.progress, 0, 0)?;
            }
            deflate.write(bytes, &mut packed);
            out(&packed, total)?;
            packed.clear();
        }
        deflate.finish(&mut packed);
        out(&packed, total)
    }
}

impl Make for Flated<'_> {
    fn write(&self, out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>) -> Result<(), PdfError> {
        self.deflated(|bytes, _decoded| out(bytes))
    }
}

/// The stream `entries` and `data` with its filters, when none or only those in [`UNDONE`],
/// replaced by `FlateDecode` where the stream is then smaller; else as given.
///
/// A stream whose data cannot be decoded or decodes past a limit keeps its bytes.
///
/// # Errors
///
/// [`ErrorCode::Malformed`], [`ErrorCode::LimitExceeded`] or [`ErrorCode::Unsupported`] reading the stream's length, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
pub(super) fn compress<'run>(
    run: &Rewrite<'run>,
    mut entries: Dictionary,
    data: Data,
) -> Result<(Dictionary, Body<'run>), PdfError> {
    let objects = run.objects;
    let kept = |unchanged, stored| Ok((unchanged, Body::Kept(stored)));
    // XMP stays readable without PDF (14.3.2).
    let typed = match entries.iter().find(|entry| entry.0 == b"Type") {
        Some(entry) => match run.overlay.direct(objects, entry.1.clone()) {
            Err(error) if doubtful(&error) => None,
            found => Some(found?),
        },
        None => Some(Object::Null),
    };
    if external(objects, run.overlay, &entries)?
        || typed
            .is_none_or(|found| matches!(found, Object::Name(ref bytes) if bytes == b"Metadata"))
    {
        return kept(entries, data);
    }
    let filters = match stream::filters(objects, run.overlay, &entries) {
        Err(error) if doubtful(&error) => return kept(entries, data),
        other => other?,
    };
    if !filters
        .iter()
        .all(|filter| UNDONE.contains(&filter.0.as_slice()))
    {
        return kept(entries, data);
    }
    let listed = listed(entries.iter().find(|entry| entry.0 == b"Filter"));
    let reads = match data {
        Data::Produced(ref producer) => asking(run, &**producer)?,
        Data::Bytes(_) | Data::Stored(_) => objects,
    };
    let stored = stream::length(reads, data.clone())?;
    let flated = Flated {
        data,
        filters,
        objects: reads,
        overlay: run.overlay,
        progress: run.progress,
    };
    let before = stored.saturating_add(listed).saturating_add(digits(stored));
    // Counting stops once the stream cannot be smaller, so data decoded meanwhile is bounded
    // by the bytes stored.
    let mut length = 0_u64;
    let counted = flated.deflated(|bytes, decoded| {
        length = length.saturating_add(size(bytes.len()));
        let least = length.max(decoded.checked_div(RATIO).unwrap_or_default());
        if least.saturating_add(FLATE).saturating_add(digits(least)) >= before {
            return Err(PdfError::new(ErrorCode::LimitExceeded, OPERATION));
        }
        Ok(())
    });
    match counted {
        Err(error) if doubtful(&error) => return kept(entries, flated.data),
        other => other?,
    }
    entries.retain(|entry| entry.0 != b"Filter" && entry.0 != b"DecodeParms");
    entries.push((b"Filter".to_vec(), Object::Name(b"FlateDecode".to_vec())));
    Ok((entries, Body::Made(length, Box::new(flated))))
}

/// The fewest bytes the `Filter` entry `entry` takes as written.
fn listed(entry: Option<&(Vec<u8>, Object)>) -> u64 {
    // `/Filter ` and `/` before a name, or `1 0 R`.
    let name = |item: &Object| match *item {
        Object::Name(ref bytes) => size(bytes.len()).saturating_add(1),
        Object::Array(_)
        | Object::Boolean(_)
        | Object::Dictionary(_)
        | Object::Integer(_)
        | Object::Null
        | Object::Real(_)
        | Object::Reference(_)
        | Object::Stream(..)
        | Object::String(_) => 5,
    };
    entry.map_or(0, |found| {
        let value = &found.1;
        let items = match *value {
            Object::Array(ref items) => {
                let count = size(items.len());
                // Brackets and spaces.
                items
                    .iter()
                    .map(name)
                    .fold(count.saturating_add(1), u64::saturating_add)
            }
            Object::Boolean(_)
            | Object::Dictionary(_)
            | Object::Integer(_)
            | Object::Name(_)
            | Object::Null
            | Object::Real(_)
            | Object::Reference(_)
            | Object::Stream(..)
            | Object::String(_) => name(value),
        };
        items.saturating_add(8)
    })
}
