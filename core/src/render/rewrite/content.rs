//! Content streams with changes made (ISO 32000-2:2020, 7.8.2).

use alloc::rc::Rc;
use alloc::sync::Arc;
use core::cell::RefCell;

use crate::deflate::Deflate;
use crate::overlay::{Data, Object};
use crate::pull::Pull;
use crate::render::allocate;
use crate::render::data;
use crate::render::interpret::content::{Ending, Joined};
use crate::render::job::Job;
use crate::render::rewrite::stage::Stage;
use crate::syntax::is_white_space;
use crate::{ErrorCode, PdfError};

/// Bytes of changed content gathered before they are compressed.
const GATHERED: usize = 0x1_0000;

/// Bytes of a list of a stream held before they count against the decoded limit.
const LENT: u64 = 0x4000;

/// A change to a stream: the bytes from `from` to `to` become `text`.
#[derive(PartialEq, Eq)]
pub(crate) struct Edit {
    /// The first byte.
    pub from: u64,
    /// What they become.
    pub text: String,
    /// Past the last byte.
    pub to: u64,
}

/// Changes to a stream.
pub(crate) type Edits = Listed<Edit>;

/// A list whose memory counts.
pub(crate) struct Listed<T> {
    /// The bytes counted while alive, and what counts them.
    pub lent: (u64, Option<Rc<()>>),
    /// The items.
    pub list: Vec<T>,
    /// The bytes their texts take.
    pub texts: u64,
}

impl<T> Listed<T> {
    /// Adds `item`, counted `spare` bytes larger, whose text takes `text` bytes; past [`LENT`] bytes
    /// the list counts against the decoded limit beside all else held.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] if they do not fit or the work runs out, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn push(
        &mut self,
        job: &Job<'_>,
        item: T,
        (spare, text): (usize, usize),
    ) -> Result<(), PdfError> {
        let (count, room) = (self.list.len(), self.list.capacity());
        let grown = if count < room {
            room
        } else {
            room.saturating_mul(2).max(4)
        };
        let more = u64::try_from(text).unwrap_or(u64::MAX);
        self.texts = self.texts.saturating_add(more);
        let bytes = u64::try_from(grown.saturating_mul(size_of::<T>().saturating_add(spare)))
            .unwrap_or(u64::MAX)
            .saturating_add(self.texts);
        if bytes > self.lent.0.saturating_add(LENT) {
            let token = Rc::new(());
            job.lend(&token, bytes)?;
            self.lent = (bytes, Some(token));
        }
        if grown > room {
            allocate::reserve(
                &mut self.list,
                grown.saturating_sub(count),
                job.objects.operation(),
            )?;
        }
        self.list.push(item);
        Ok(())
    }
}

impl Listed<Edit> {
    /// Adds `edit`.
    ///
    /// # Errors
    ///
    /// As [`Self::push`].
    pub(crate) fn add(&mut self, job: &Job<'_>, edit: Edit) -> Result<(), PdfError> {
        let text = edit.text.capacity();
        self.push(job, edit, (0, text))
    }
}

impl<T> Default for Listed<T> {
    fn default() -> Self {
        Self {
            lent: (0, None),
            list: Vec::new(),
            texts: 0,
        }
    }
}

/// Content streams read as [`Joined`] reads them, noting where each ends.
pub(crate) struct Parts<'run, 'doc, 'ends> {
    /// The stream being read.
    current: Option<Joined<'run, 'doc>>,
    /// Where each stream read ends.
    ends: &'ends RefCell<Vec<u64>>,
    /// The streams.
    items: &'ends [Object],
    /// The job.
    job: &'run Job<'doc>,
    /// The bytes read.
    read: u64,
}

impl<'run, 'doc, 'ends> Parts<'run, 'doc, 'ends> {
    /// The streams `items`, where each ends added to `ends` as it is read.
    pub(crate) const fn new(
        job: &'run Job<'doc>,
        items: &'ends [Object],
        ends: &'ends RefCell<Vec<u64>>,
    ) -> Self {
        Self {
            current: None,
            ends,
            items,
            job,
            read: 0,
        }
    }
}

impl Pull for Parts<'_, '_, '_> {
    fn pass(&mut self, _count: u64) -> Result<u64, PdfError> {
        Ok(0)
    }

    fn pull(&mut self, buf: &mut [u8]) -> Result<usize, PdfError> {
        if buf.is_empty() {
            return Ok(0);
        }
        loop {
            if let Some(part) = self.current.as_mut() {
                let count = part.pull(buf)?;
                if count > 0 {
                    let more = u64::try_from(count).unwrap_or(u64::MAX);
                    self.read = self.read.saturating_add(more);
                    return Ok(count);
                }
                self.current = None;
                self.ends.borrow_mut().push(self.read);
            }
            let Some(item) = self.items.get(self.ends.borrow().len()) else {
                return Ok(0);
            };
            self.current = Some(part(self.job, item)?);
        }
    }
}

/// `data`, the bytes `from` up to `to` of content, with the edits of `changes` begun there made,
/// Flate-coded within `room` bytes; white space at what is gone does not tell how much that was.
///
/// The edits from `first` on begin at `from` or later; those before, written where they begin,
/// reach `reach`.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for damaged data, [`ErrorCode::LimitExceeded`] past `room` bytes or a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn emit(
    job: &Job<'_>,
    data: Box<dyn Pull + '_>,
    (changes, from, to): (&[Edit], u64, u64),
    (first, reach): (usize, u64),
    room: u64,
) -> Result<Vec<u8>, PdfError> {
    let outer = job.damaged.get();
    let mut reader = Ending::new(job, data);
    let rest = changes.get(first..).unwrap_or_default();
    let mut edits = rest.iter().take_while(|edit| edit.from < to).peekable();
    let (mut out, mut buffer, mut plain) = (Vec::new(), vec![0; 0x4000], Vec::new());
    let mut deflate = Deflate::new(&mut out);
    // What those begun before replace is skipped here.
    let (mut at, mut skipped) = (from, from.max(reach));
    let (mut last, mut gone) = (b'\n', false);
    loop {
        let count = reader.pull(&mut buffer)?;
        if count == 0 {
            break;
        }
        for byte in buffer.get(..count).unwrap_or_default() {
            while let Some(edit) = edits.next_if(|edit| edit.from <= at) {
                gone = edit.text.is_empty();
                if !gone || !is_white_space(last) {
                    plain.push(b'\n');
                }
                plain.extend_from_slice(edit.text.as_bytes());
                last = plain.last().copied().unwrap_or(last);
                skipped = skipped.max(edit.to);
                // Many edits in one read do not gather all their texts.
                if plain.len() >= GATHERED {
                    deflate.write(&plain, &mut out);
                    plain.clear();
                }
            }
            if at >= skipped && !(gone && is_white_space(*byte)) {
                gone = false;
                last = *byte;
                plain.push(*byte);
            }
            at = at.saturating_add(1);
        }
        deflate.write(&plain, &mut out);
        plain.clear();
        if u64::try_from(out.len()).unwrap_or(u64::MAX) > room {
            return Err(job.limit());
        }
    }
    for edit in edits {
        plain.push(b'\n');
        plain.extend_from_slice(edit.text.as_bytes());
        deflate.write(&plain, &mut out);
        plain.clear();
    }
    deflate.write(&plain, &mut out);
    deflate.finish(&mut out);
    job.damaged.set(outer);
    Ok(out)
}

/// A reader of the content stream `item`, as [`Joined`] reads it.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] if the list does not fit or past the work limit, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
fn part<'run, 'doc>(job: &'run Job<'doc>, item: &Object) -> Result<Joined<'run, 'doc>, PdfError> {
    let listing = data::made(job, Object::Array(vec![item.clone()]), None)?;
    Ok(Joined::new(job, listing))
}

/// The content streams `items`, ending at `ends` as walked, with the edits `list` made: each
/// an edit reaches copied, the rest as they are, or one copy of all where `damaged`; and the
/// streams of those replaced.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for damaged content data, [`ErrorCode::LimitExceeded`] past the room the stage has left or a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn rewritten(
    job: &Job<'_>,
    stage: &mut Stage,
    (list, damaged): (&[Edit], bool),
    (items, ends): (&[Object], &[u64]),
) -> Result<(Vec<Object>, Vec<Object>), PdfError> {
    let add = |staged: &mut Stage, bytes: Vec<u8>| -> Result<Object, PdfError> {
        let mut coded = Object::Stream(Vec::new(), Box::new(Data::Bytes(Arc::from(bytes))));
        coded.set(b"Filter", Some(Object::Name(b"FlateDecode".to_vec())));
        Ok(Object::Reference(staged.add(job, coded)?))
    };
    if damaged || ends.len() != items.len() {
        let listing = data::made(job, Object::Array(items.to_vec()), None)?;
        let all = Box::new(Joined::new(job, listing));
        let bytes = emit(job, all, (list, 0, u64::MAX), (0, 0), stage.room(job))?;
        return Ok((vec![add(stage, bytes)?], streams(job, items)?));
    }
    let (mut made, mut replaced) = (Vec::new(), Vec::new());
    let (mut next, mut reach, mut from) = (0, 0, 0);
    for (item, &to) in items.iter().zip(ends) {
        job.spend(1)?;
        let (mut reached, first, before) = (reach > from, next, reach);
        while let Some(edit) = list.get(next).filter(|edit| edit.from < to) {
            (reached, reach, next) = (true, reach.max(edit.to), next.saturating_add(1));
        }
        if reached {
            let data = Box::new(part(job, item)?);
            let bytes = emit(
                job,
                data,
                (list, from, to),
                (first, before),
                stage.room(job),
            )?;
            made.push(add(stage, bytes)?);
            replaced.push(item.clone());
        } else {
            made.push(item.clone());
        }
        from = to;
    }
    Ok((made, replaced))
}

/// The references of `items` but those to an object that reads as no stream, such as a page: no
/// content stream (7.7.3.3, 7.8.2).
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
fn streams(job: &Job<'_>, items: &[Object]) -> Result<Vec<Object>, PdfError> {
    let mut found = Vec::new();
    for item in items {
        let Object::Reference(id) = *item else {
            continue;
        };
        // What cannot be read may be a stream.
        let other = match data::resolved(job, Object::Reference(id)) {
            Ok(read) => !matches!(*read.value(), Object::Stream(..)),
            Err(error) if error.code() == ErrorCode::Malformed => false,
            Err(error) => return Err(error),
        };
        if !other {
            found.push(Object::Reference(id));
        }
    }
    Ok(found)
}
