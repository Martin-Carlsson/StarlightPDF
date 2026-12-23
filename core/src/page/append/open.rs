//! What a page's content leaves open (ISO 32000-2:2020, 7.8.2, 8.2, 8.4.2).

use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use core::cell::{Cell, RefCell};
use core::{mem, slice};

use crate::deflate::Deflate;
use crate::inline::{Data, End, UNCLOSED, begin, ending, expanded};
use crate::joined::{DAMAGED, Joined, Streams};
use crate::limits::Charge;
use crate::overlay::{Object, Overlay};
use crate::pull::Pull;
use crate::store::Objects;
use crate::stream::Feeder;
use crate::syntax::{Keyword, Reader, Token};
use crate::used::{ENTRY_TOKENS, entries, opened, spend};
use crate::{ErrorCode, PdfError};

/// The most operators that close content, which bounds what is written.
const CLOSING: usize = 4096;

/// By their place, copies in `FlateDecode` of the content streams with a `Q` without its `q`, that
/// `Q` blank; and the operators that close what the content leaves open.
pub(super) type Closed = (BTreeMap<usize, Arc<[u8]>>, String);

/// A content stream being copied, deflated as it is read.
struct Copying<'run> {
    /// Its data not yet copied.
    data: Joined<'run, Listed<'run, 'run>>,
    /// The bytes copied.
    done: usize,
    /// The deflater.
    flate: Deflate,
    /// The operation errors name.
    operation: &'static str,
    /// The copy so far.
    packed: Vec<u8>,
    /// Its place.
    place: usize,
}

impl Copying<'_> {
    /// Copies the data up to `offset`, and a space for the byte there.
    ///
    /// # Errors
    ///
    /// As [`Self::through`].
    fn blank(&mut self, offset: usize, charge: &mut Charge<'_>) -> Result<(), PdfError> {
        self.through(offset, charge)?;
        self.done = self.done.saturating_add(self.data.pull(&mut [0])?);
        let mut out = Vec::new();
        self.flate.write(b" ", &mut out);
        self.keep(&out, charge)
    }

    /// Its place and copy, the data left copied as it is.
    ///
    /// # Errors
    ///
    /// As [`Self::through`].
    fn finish(mut self, charge: &mut Charge<'_>) -> Result<(usize, Arc<[u8]>), PdfError> {
        self.through(usize::MAX, charge)?;
        let mut out = Vec::new();
        self.flate.finish(&mut out);
        self.keep(&out, charge)?;
        Ok((self.place, self.packed.into()))
    }

    /// Adds `out` to the copy, its memory taken by `charge`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] out of memory.
    fn keep(&mut self, out: &[u8], charge: &mut Charge<'_>) -> Result<(), PdfError> {
        charge.reserve(&mut self.packed, out.len(), self.operation)?;
        self.packed.extend_from_slice(out);
        Ok(())
    }

    /// Copies the data up to `offset`.
    ///
    /// # Errors
    ///
    /// Reading, [`ErrorCode::Malformed`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Unsupported`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
    fn through(&mut self, offset: usize, charge: &mut Charge<'_>) -> Result<(), PdfError> {
        let (mut buffer, mut out) = ([0; 4096], Vec::new());
        loop {
            let wanted = offset.saturating_sub(self.done).min(buffer.len());
            let part = buffer.get_mut(..wanted).unwrap_or_default();
            let count = self.data.pull(part)?;
            if count == 0 {
                return Ok(());
            }
            self.done = self.done.saturating_add(count);
            self.flate
                .write(part.get(..count).unwrap_or_default(), &mut out);
            self.keep(&out, charge)?;
            out.clear();
        }
    }
}

/// The page's content streams, damage ending each as in a render.
struct Listed<'doc, 'run> {
    /// The streams.
    items: &'run [Object],
    /// The objects.
    objects: Objects<'doc>,
    /// The changes.
    overlay: &'run Overlay,
    /// The number of the stream being read, where known.
    reading: Cell<Option<u32>>,
    /// Where each stream starts in what they give.
    starts: &'run RefCell<Vec<u64>>,
}

impl Listed<'_, '_> {
    /// The value of `result`; damage is a deviation and `None`.
    ///
    /// # Errors
    ///
    /// `result`'s, [`ErrorCode::Malformed`] only under strict.
    fn tolerate<T>(&self, result: Result<T, PdfError>) -> Result<Option<T>, PdfError> {
        match result {
            Err(error) if error.code() == ErrorCode::Malformed => self
                .objects
                .deviation("7.8.2", DAMAGED, self.reading.get(), None)
                .map(|()| None),
            other => other.map(Some),
        }
    }
}

impl<'doc> Streams<'doc> for Listed<'doc, '_> {
    fn begun(&self, at: u64, _opened: bool) {
        self.starts.borrow_mut().push(at);
    }

    fn ended(&self, _at: u64) {}

    fn listed(&self) -> &[Object] {
        self.items
    }

    fn open(&self, item: Object) -> Result<Option<Box<dyn Pull + 'doc>>, PdfError> {
        self.reading.set(if let Object::Reference(id) = item {
            Some(id.number)
        } else {
            None
        });
        let found = self
            .overlay
            .direct(self.objects, item)
            .and_then(|stream| opened((self.objects, self.overlay), &stream));
        Ok(self.tolerate(found)?.flatten())
    }

    fn read(&self, read: Result<usize, PdfError>) -> Result<Option<usize>, PdfError> {
        self.tolerate(read)
    }
}

/// What content leaves open.
#[derive(Default)]
struct Open {
    /// An operation damaged, which a render skips to the end of its operator.
    damaged: bool,
    /// Marked-content sequences.
    marked: usize,
    /// A path not painted.
    path: bool,
    /// Graphics states saved.
    saved: usize,
    /// A text object.
    text: bool,
}

impl Open {
    /// Takes the operator `name`; whether it is a `Q` without its `q`.
    const fn step(&mut self, name: &[u8]) -> bool {
        match name {
            b"b" | b"B" | b"b*" | b"B*" | b"f" | b"F" | b"f*" | b"n" | b"s" | b"S" => {
                self.path = false;
            }
            b"BDC" | b"BMC" => self.marked = self.marked.saturating_add(1),
            b"BT" => self.text = true,
            b"EMC" => self.marked = self.marked.saturating_sub(1),
            b"ET" => self.text = false,
            b"m" | b"re" => self.path = true,
            b"q" => self.saved = self.saved.saturating_add(1),
            b"Q" => {
                let stray = self.saved == 0;
                self.saved = self.saved.saturating_sub(1);
                return stray;
            }
            _ => {}
        }
        false
    }
}

/// [`Closed`] of a page's content streams `items`.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] for more than [`CLOSING`] of them, else as [`scan`].
pub(super) fn closed(
    objects: Objects<'_>,
    overlay: &Overlay,
    items: &[Object],
) -> Result<Closed, PdfError> {
    let (mut copies, starts) = (BTreeMap::new(), RefCell::default());
    let mut charge = objects.memory();
    let mut copying: Option<Copying<'_>> = None;
    let left = scan(objects, overlay, items, &mut |place, offset| {
        if copying.as_ref().is_none_or(|copy| copy.place != place) {
            let item = items.get(place).map_or_default(slice::from_ref);
            let mut packed = Vec::new();
            let next = Copying {
                data: joined(objects, overlay, item, &starts),
                done: 0,
                flate: Deflate::new(&mut packed),
                operation: objects.operation(),
                packed,
                place,
            };
            if let Some(copy) = copying.replace(next) {
                copies.extend([copy.finish(&mut charge)?]);
            }
        }
        copying
            .as_mut()
            .map_or(Ok(()), |copy| copy.blank(offset, &mut charge))
    })?;
    if left.marked.saturating_add(left.saved) > CLOSING {
        return Err(PdfError::new(ErrorCode::LimitExceeded, objects.operation()));
    }
    if let Some(copy) = copying {
        copies.extend([copy.finish(&mut charge)?]);
    }
    let mut closing = String::new();
    if left.damaged {
        // One the damaged token takes, one the operation.
        closing.push_str("n\nn\n");
    }
    if left.path {
        closing.push_str("n\n");
    }
    if left.text {
        closing.push_str("ET\n");
    }
    closing.push_str(&"EMC\n".repeat(left.marked));
    closing.push_str(&"Q\n".repeat(left.saved));
    Ok((copies, closing))
}

/// Passes over the inline image after `BI` in `reader`, `skipped` where its operation is damaged
/// (ISO 32000-2:2020, 8.9.7).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] where the content ends in it; reading, [`ErrorCode::Malformed`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Unsupported`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
fn image(
    objects: Objects<'_>,
    reader: &mut Reader<Feeder<'_>>,
    skipped: bool,
) -> Result<(), PdfError> {
    let read = if skipped {
        Err(objects.malformed())
    } else {
        entries(objects, reader, ENTRY_TOKENS, &mut |_name| {})
    };
    let end = match read {
        Ok((found, _tally)) => {
            begin(reader)?;
            let dictionary = Object::Dictionary(expanded(found));
            let value = |key: &[u8]| Ok(dictionary.get(key).unwrap_or(Object::Null));
            let count = |number: &Object| {
                Ok(if let Object::Integer(given) = *number {
                    u64::try_from(given).ok()
                } else {
                    None
                })
            };
            ending(&value, &count, &mut || {
                Ok(match dictionary.get(b"ColorSpace") {
                    Some(Object::Name(name)) => match name.as_slice() {
                        b"DeviceGray" => Some(1),
                        b"DeviceRGB" => Some(3),
                        b"DeviceCMYK" => Some(4),
                        _ => None,
                    },
                    Some(Object::Array(items)) => matches!(
                        items.first(),
                        Some(Object::Name(name)) if name == b"Indexed"
                    )
                    .then_some(1),
                    Some(_) | None => None,
                })
            })?
        }
        // As a render passes over it.
        Err(error)
            if matches!(
                error.code(),
                ErrorCode::LimitExceeded | ErrorCode::Malformed
            ) =>
        {
            loop {
                let next = reader.next_token();
                objects.charge(reader)?;
                match next {
                    Ok(None) => return Err(objects.malformed()),
                    Ok(Some(Token::Keyword(Keyword::Other))) => match reader.word() {
                        b"EI" => return Ok(()),
                        b"ID" => break,
                        _ => {}
                    },
                    Ok(Some(_)) => {}
                    Err(damage) if damage.code() == ErrorCode::Malformed => {}
                    Err(failure) => return Err(failure),
                }
            }
            begin(reader)?;
            End::Scan
        }
        Err(error) => return Err(error),
    };
    let spend = |units: u64| spend(objects, units);
    let warn = |message: &'static str| {
        if message == UNCLOSED {
            Err(objects.malformed())
        } else {
            Ok(())
        }
    };
    Data::new(end, reader, &spend, &warn).close()
}

/// The data of the content streams `items` as one, noting in `starts` where each starts.
const fn joined<'run>(
    objects: Objects<'run>,
    overlay: &'run Overlay,
    items: &'run [Object],
    starts: &'run RefCell<Vec<u64>>,
) -> Joined<'run, Listed<'run, 'run>> {
    let listed = Listed {
        items,
        objects,
        overlay,
        reading: Cell::new(None),
        starts,
    };
    Joined::starting(listed, 0)
}

/// What the content streams `items` leave open, `stray` given each `Q` without its `q`: the place
/// of its stream and its offset there.
///
/// # Errors
///
/// `stray`'s; [`ErrorCode::Malformed`] for content that ends in an array, dictionary, string or inline image, which would take in what follows, or for damage under strict, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Unsupported`] for an image or unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::StaleHandle`] for a part of a document since changed.
fn scan(
    objects: Objects<'_>,
    overlay: &Overlay,
    items: &[Object],
    stray: &mut dyn FnMut(usize, usize) -> Result<(), PdfError>,
) -> Result<Open, PdfError> {
    let starts = RefCell::default();
    let data = joined(objects, overlay, items, &starts);
    let mut reader = Reader::new(Feeder::new(Box::new(data)), 0, objects.operation());
    reader.set_content();
    let (mut open, mut nested) = (Open::default(), 0_usize);
    loop {
        reader.skip_space()?;
        let string = matches!(reader.lookahead(1)?.first(), Some(b'(' | b'<'));
        let read = reader.next_token();
        objects.charge(&mut reader)?;
        let token = match read {
            Ok(Some(token)) => token,
            Ok(None) if nested > 0 => return Err(objects.malformed()),
            Ok(None) => return Ok(open),
            // Each takes a byte at least.
            Err(error) if error.code() == ErrorCode::Malformed && !objects.strict() => {
                if string && reader.lookahead(1)?.is_empty() {
                    return Err(error);
                }
                open.damaged = true;
                continue;
            }
            Err(error) => return Err(error),
        };
        match token {
            Token::ArrayStart | Token::DictionaryStart => nested = nested.saturating_add(1),
            Token::ArrayEnd | Token::DictionaryEnd => nested = nested.saturating_sub(1),
            Token::Integer(_)
            | Token::Keyword(Keyword::False | Keyword::Null | Keyword::True)
            | Token::Name(_)
            | Token::Real(_)
            | Token::Reference(_)
            | Token::String(_) => {}
            Token::Keyword(_) if nested > 0 => open.damaged = true,
            Token::Keyword(_) => {
                let skipped = mem::take(&mut open.damaged);
                if reader.word() == b"BI" {
                    image(objects, &mut reader, skipped)?;
                } else if !skipped && open.step(reader.word()) {
                    let at = reader.position().saturating_sub(1);
                    let held = starts.borrow();
                    let next = held.partition_point(|start| *start <= at);
                    let place = next.saturating_sub(1);
                    let start = held.get(place).copied().unwrap_or_default();
                    let offset = at.saturating_sub(start);
                    stray(place, usize::try_from(offset).unwrap_or(usize::MAX))?;
                } else {
                    // Skipped, or without effect here.
                }
            }
        }
    }
}
