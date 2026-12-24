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
use crate::writer::size;
use crate::{ErrorCode, PdfError};

/// The most operators that close content, which bounds what is written.
const CLOSING: usize = 4096;

/// Work of each earlier place a match is sought at.
const TRY: u64 = 3;

/// By their place, copies in `FlateDecode` of the content streams with a `Q` without its `q`, that
/// `Q` blank; and the operators that close what the content leaves open.
pub(super) type Closed = (BTreeMap<usize, Arc<[u8]>>, String);

/// The copies made of a page's content streams.
struct Copies<'run> {
    /// The memory they and `strays` take.
    charge: Charge<'run>,
    /// By number and generation of its stream and its `strays`, each once.
    known: BTreeMap<(u32, u16, Vec<u8>), Arc<[u8]>>,
    /// The offset of the last stray `Q`.
    last: usize,
    /// By their place.
    made: BTreeMap<usize, Arc<[u8]>>,
    /// The place of the stream being read.
    place: usize,
    /// The stray `Q`s of that stream, each as far past the one before as its bytes add up to, all
    /// 255 but the last.
    strays: Vec<u8>,
}

impl Copies<'_> {
    /// Copies the stream read, one of `items`, where it has stray `Q`s, unless copied alike.
    ///
    /// # Errors
    ///
    /// As [`blanked`].
    fn finish(
        &mut self,
        (objects, overlay): (Objects<'_>, &Overlay),
        items: &[Object],
    ) -> Result<(), PdfError> {
        self.last = 0;
        let strays = mem::take(&mut self.strays);
        let Some(item @ &Object::Reference(id)) =
            items.get(self.place).filter(|_| !strays.is_empty())
        else {
            return Ok(());
        };
        let key = (id.number, id.generation, strays);
        let copy = if let Some(known) = self.known.get(&key) {
            // Used again, as charged.
            self.strays = key.2;
            self.strays.clear();
            Arc::clone(known)
        } else {
            let made = blanked(objects, overlay, item, &key.2, &mut self.charge)?;
            let _none = self.known.insert(key, Arc::clone(&made));
            made
        };
        let _none = self.made.insert(self.place, copy);
        Ok(())
    }

    /// Notes a stray `Q` at `offset` of the stream being read.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] out of memory.
    fn note(&mut self, offset: usize, operation: &'static str) -> Result<(), PdfError> {
        let gap = offset.saturating_sub(self.last);
        self.last = offset;
        let full = gap.checked_div(255).unwrap_or_default();
        let rest = gap.checked_rem(255).unwrap_or_default();
        let strays = &mut self.strays;
        self.charge
            .reserve(strays, full.saturating_add(1), operation)?;
        strays.resize(strays.len().saturating_add(full), u8::MAX);
        strays.push(u8::try_from(rest).unwrap_or_default());
        Ok(())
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

/// A copy in `FlateDecode` of the content stream `item` blank where `strays` says, its memory
/// taken by `charge`.
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`] out of memory, else as reading it: [`ErrorCode::Malformed`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Io`], [`ErrorCode::Unsupported`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
fn blanked(
    objects: Objects<'_>,
    overlay: &Overlay,
    item: &Object,
    strays: &[u8],
    charge: &mut Charge<'_>,
) -> Result<Arc<[u8]>, PdfError> {
    let starts = RefCell::default();
    let mut data = joined(objects, overlay, slice::from_ref(item), &starts);
    let (mut packed, mut out) = (Vec::new(), Vec::new());
    let mut flate = Deflate::new(&mut out);
    let mut keep = |more: &mut Vec<u8>| {
        charge.reserve(&mut packed, more.len(), objects.operation())?;
        packed.append(more);
        Ok::<(), PdfError>(())
    };
    let mut places = strays
        .iter()
        .scan(0_usize, |at, &step| {
            *at = at.saturating_add(usize::from(step));
            Some((*at, step))
        })
        .filter(|place| place.1 < u8::MAX)
        .map(|place| place.0)
        .peekable();
    let (mut buffer, mut start) = ([0; 4096], 0_usize);
    loop {
        let count = data.pull(&mut buffer)?;
        let part = buffer.get_mut(..count).unwrap_or_default();
        if part.is_empty() {
            break;
        }
        let end = start.saturating_add(count);
        while let Some(at) = places.next_if(|at| *at < end) {
            if let Some(byte) = part.get_mut(at.saturating_sub(start)) {
                *byte = b' ';
            }
        }
        start = end;
        let before = flate.tries();
        flate.write(part, &mut out);
        let tries = flate.tries().saturating_sub(before);
        spend(
            objects,
            size(count).saturating_add(tries.saturating_mul(TRY)),
        )?;
        keep(&mut out)?;
    }
    flate.finish(&mut out);
    keep(&mut out)?;
    Ok(packed.into())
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
    let mut copies = Copies {
        charge: objects.memory(),
        known: BTreeMap::new(),
        last: 0,
        made: BTreeMap::new(),
        place: 0,
        strays: Vec::new(),
    };
    let left = scan(objects, overlay, items, &mut |place, offset| {
        if place != copies.place {
            copies.finish((objects, overlay), items)?;
            copies.place = place;
        }
        copies.note(offset, objects.operation())
    })?;
    if left.marked.saturating_add(left.saved) > CLOSING {
        return Err(PdfError::new(ErrorCode::LimitExceeded, objects.operation()));
    }
    copies.finish((objects, overlay), items)?;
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
    Ok((copies.made, closing))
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
