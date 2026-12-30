//! The objects turning grey adds, each written once, packed in memory until written: the functions
//! shadings take and the spaces references stood for (ISO 32000-2:2020, 7.3.10, 7.10.1).

use alloc::collections::BTreeMap;
use core::cell::RefCell;
use core::mem::take;
use core::slice::Iter;

use crate::objects::ObjectId;
use crate::overlay::{Data, Dictionary, Object};
use crate::render::data;
use crate::render::optimize::gray::shade::{flated, streamed};
use crate::store::CACHES;
use crate::writer::{ADDED, Rewrite, digest, highest_first, since, size, unmade};
use crate::{ErrorCode, PdfError};

/// The bytes the data of a stream in an object written once is charged beside its bytes: its slot
/// (the 64-bit size).
const DATA: u64 = 24;

/// The bytes an object written once is charged in the table of places: its digest and place, in
/// tree nodes half full (the 64-bit size).
const ENTRY: u64 = 84;

/// The bytes a slot of the list of objects written once takes: the boxes of its bytes and of its
/// streams' data (the 64-bit size).
const SLOT: u64 = 32;

/// What [`Written`] holds.
#[derive(Default)]
struct Made {
    /// The bytes the save holds beside them that give no way: the walk's.
    beside: u64,
    /// The bytes they take.
    held: u64,
    /// The bytes greys left in the object being made take, until the next is.
    left: u64,
    /// Each one's place, by its digest.
    places: BTreeMap<[u8; 32], u32>,
    /// Each one as written, packed: its bytes, and its streams' data in order.
    written: Vec<Packed>,
}

/// An object packed: its bytes, and its streams' data in order.
type Packed = (Box<[u8]>, Box<[Data]>);

/// The objects turning grey adds, each written once: the functions shadings take and the spaces
/// references stood for (7.3.10, 7.10.1).
#[derive(Default)]
pub(super) struct Written(RefCell<Made>);

impl Written {
    /// None yet, beside `beside` bytes the save holds that give no way.
    pub(super) fn beside(beside: u64) -> Self {
        Self(RefCell::new(Made {
            beside,
            ..Made::default()
        }))
    }

    /// How many it holds.
    pub(super) fn count(&self) -> usize {
        self.0.borrow().written.len()
    }

    /// Lets go of the greys left in the object made before: written by now.
    pub(super) fn free(&self, run: &Rewrite<'_>) {
        let left = take(&mut self.0.borrow_mut().left);
        if left > 0 {
            run.bounds
                .set_holding(run.bounds.holding.get().saturating_sub(left));
        }
    }

    /// Puts in the shading `made`, grey, for its function a reference to the one written by `run`
    /// for those alike, numbered from `first` by place (7.3.10, 7.10.1).
    pub(super) fn function(&self, run: &Rewrite<'_>, first: u32, made: &mut Dictionary) {
        for pair in made.iter_mut().filter(|pair| pair.0 == b"Function") {
            if let Some(found) = self.refer(run, (first, false), &pair.1) {
                pair.1 = found;
            }
        }
    }

    /// The object at `place`, as written.
    pub(super) fn get(&self, place: u32) -> Option<Object> {
        let at = usize::try_from(place).ok()?;
        let held = self.0.borrow();
        let found = held.written.get(at)?;
        let mut rest: &[u8] = &found.0;
        unpacked(&mut rest, &mut found.1.iter())
    }

    /// Counts the grey shading `entries`, written by `run`, as held where it is until the next object
    /// is made: within the decoded limit beside what gives no way, and with those written once within
    /// the caches too, else [`ErrorCode::LimitExceeded`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past either limit.
    pub(super) fn left(&self, run: &Rewrite<'_>, entries: &Dictionary) -> Result<(), PdfError> {
        let streams = entries
            .iter()
            .filter(|pair| pair.0 == b"Function")
            .fold(0_u64, |total, pair| total.saturating_add(streamed(&pair.1)));
        self.made(run, data::sized(entries).saturating_add(streams))
    }

    /// Counts `cost` more bytes, written by `run`, as [`Self::left`] does.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past the decoded limit beside what gives no way, or with those
    /// written once past it and the caches.
    pub(super) fn made(&self, run: &Rewrite<'_>, cost: u64) -> Result<(), PdfError> {
        let mut held = self.0.borrow_mut();
        held.left = held.left.saturating_add(cost);
        run.bounds
            .set_holding(run.bounds.holding.get().saturating_add(cost));
        let room = run.objects.decoded_limit().saturating_sub(held.beside);
        // Alone within the limit, with those written once within the caches too.
        if held.left > room || held.held.saturating_add(held.left) > room.saturating_add(CACHES) {
            return Err(PdfError::new(
                ErrorCode::LimitExceeded,
                run.objects.operation(),
            ));
        }
        Ok(())
    }

    /// The place of `given`, written by `run`, noted where new: a sampled function, or an array,
    /// dictionary, name or string; none for another or past the decoded limit, where it stays. Its
    /// references of generation [`ADDED`] past the source's are nulled, but where `vouched` for as
    /// only to those written. What it holds counts with all the save holds (7.3.10).
    fn place(&self, run: &Rewrite<'_>, given: &Object, vouched: bool) -> Option<u32> {
        let bytes = match *given {
            Object::Stream(_, ref data) => match **data {
                Data::Bytes(ref bytes) => Some(bytes),
                Data::Produced(_) | Data::Stored(_) => return None,
            },
            Object::Array(_) | Object::Dictionary(_) | Object::Name(_) | Object::String(_) => None,
            Object::Boolean(_)
            | Object::Integer(_)
            | Object::Null
            | Object::Real(_)
            | Object::Reference(_) => return None,
        };
        let cleaned;
        let made = if vouched {
            given
        } else {
            let mut found = given.clone();
            unmade(run, &mut found, run.past());
            cleaned = found;
            &cleaned
        };
        let digest = digest(made);
        let mut held = self.0.borrow_mut();
        if let Some(&found) = held.places.get(&digest) {
            return Some(found);
        }
        let place = u32::try_from(held.written.len()).ok()?;
        let most = run.objects.decoded_limit().saturating_sub(held.beside);
        let used = held.held.saturating_add(held.left);
        // Full: not packed only to be refused.
        if used.saturating_add(ENTRY) > most {
            return None;
        }
        // One coded already stays so.
        let written = if let Object::Stream(ref entries, _) = *made
            && let Some(found) = bytes
            && !entries.iter().any(|pair| pair.0 == b"Filter")
        {
            flated(since(run.version, 2), entries.clone(), found)
        } else {
            made.clone()
        };
        let (mut packed, mut data) = (Vec::new(), Vec::new());
        pack(&written, &mut packed, &mut data);
        let streamed = data.iter().fold(0_u64, |total, found| match *found {
            Data::Bytes(ref shared) => total.saturating_add(size(shared.len())),
            Data::Produced(_) | Data::Stored(_) => total,
        });
        // The list grows twice as long where full.
        let count = held.written.len();
        let more = if count == held.written.capacity() {
            count.max(1)
        } else {
            0
        };
        let cost = size(packed.len())
            .saturating_add(DATA.saturating_mul(size(data.len())))
            .saturating_add(streamed)
            .saturating_add(ENTRY)
            .saturating_add(SLOT.saturating_mul(size(more)));
        // Within the decoded limit beside what gives no way, so that jobs keep their caches' room.
        if used.saturating_add(cost) > most || held.written.try_reserve_exact(more).is_err() {
            return None;
        }
        held.written
            .push((packed.into_boxed_slice(), data.into_boxed_slice()));
        let _new: Option<u32> = held.places.insert(digest, place);
        held.held = held.held.saturating_add(cost);
        run.bounds
            .set_holding(run.bounds.holding.get().saturating_add(cost));
        Some(place)
    }

    /// A reference to `made`, written by `run` once for those alike, numbered from `first` by
    /// place, where `vouched` for its references as [`Self::place`] tells; none where it has no
    /// place.
    pub(super) fn refer(
        &self,
        run: &Rewrite<'_>,
        (first, vouched): (u32, bool),
        made: &Object,
    ) -> Option<Object> {
        let number = first.checked_add(self.place(run, made, vouched)?)?;
        Some(Object::Reference(ObjectId {
            generation: ADDED,
            number,
        }))
    }

    /// Puts in `object`, written by `run`, for each sampled function a shading in it takes, a
    /// reference to the one written for those alike, numbered from `first` by place.
    pub(super) fn share(&self, run: &Rewrite<'_>, first: u32, object: &mut Object) {
        match *object {
            Object::Array(ref mut items) => {
                for item in items {
                    self.share(run, first, item);
                }
            }
            Object::Dictionary(ref mut entries) | Object::Stream(ref mut entries, _) => {
                self.shared(run, first, entries);
            }
            Object::Boolean(_)
            | Object::Integer(_)
            | Object::Name(_)
            | Object::Null
            | Object::Real(_)
            | Object::Reference(_)
            | Object::String(_) => {}
        }
    }

    /// [`Written::share`] for the dictionary `entries`.
    pub(super) fn shared(&self, run: &Rewrite<'_>, first: u32, entries: &mut Dictionary) {
        for pair in entries {
            let sampled = pair.0 == b"Function" && matches!(pair.1, Object::Stream(..));
            let referred = sampled
                .then(|| self.refer(run, (first, false), &pair.1))
                .flatten();
            if let Some(found) = referred {
                pair.1 = found;
            } else {
                self.share(run, first, &mut pair.1);
            }
        }
    }
}

/// Appends `value` in groups of 7 bits, the lowest first, each but the last with its high bit set.
fn grouped(bytes: &mut Vec<u8>, value: u64) {
    let mut rest = value;
    while rest >= 0x80 {
        bytes.push(u8::try_from(rest & 0x7F).unwrap_or_default() | 0x80);
        rest >>= 7_u32;
    }
    bytes.push(u8::try_from(rest).unwrap_or_default());
}

/// Appends `object` packed to `bytes`, a tag and its parts, and its streams' data to `data` (7.3).
fn pack(object: &Object, bytes: &mut Vec<u8>, data: &mut Vec<Data>) {
    match *object {
        Object::Array(ref items) => {
            bytes.push(b'[');
            grouped(bytes, size(items.len()));
            for item in items {
                pack(item, bytes, data);
            }
        }
        Object::Boolean(flag) => bytes.push(if flag { b't' } else { b'f' }),
        Object::Dictionary(ref entries) => {
            bytes.push(b'<');
            pack_pairs(entries, bytes, data);
        }
        Object::Integer(number) => {
            bytes.push(if number < 0 { b'-' } else { b'i' });
            grouped(bytes, number.unsigned_abs());
        }
        Object::Name(ref name) => {
            bytes.push(b'/');
            grouped(bytes, size(name.len()));
            bytes.extend_from_slice(name);
        }
        Object::Null => bytes.push(b'n'),
        Object::Real(number) => {
            bytes.push(b'r');
            highest_first(bytes, number.to_bits(), 8);
        }
        Object::Reference(id) => {
            bytes.push(b'R');
            grouped(bytes, u64::from(id.generation));
            grouped(bytes, u64::from(id.number));
        }
        Object::Stream(ref entries, ref found) => {
            bytes.push(b's');
            data.push(Data::clone(found));
            pack_pairs(entries, bytes, data);
        }
        Object::String(ref text) => {
            bytes.push(b'(');
            grouped(bytes, size(text.len()));
            bytes.extend_from_slice(text);
        }
    }
}

/// Appends the dictionary `entries` packed to `bytes`, as [`pack`] packs.
fn pack_pairs(entries: &Dictionary, bytes: &mut Vec<u8>, data: &mut Vec<Data>) {
    grouped(bytes, size(entries.len()));
    for pair in entries {
        grouped(bytes, size(pair.0.len()));
        bytes.extend_from_slice(&pair.0);
        pack(&pair.1, bytes, data);
    }
}

/// The run of bytes, its length first, at the start of `bytes`, which it moves past; none where
/// cut short.
fn taken(bytes: &mut &[u8]) -> Option<Vec<u8>> {
    let length = usize::try_from(ungrouped(bytes)?).ok()?;
    let (found, rest) = bytes.split_at_checked(length)?;
    *bytes = rest;
    Some(found.to_vec())
}

/// The value [`grouped`] appended at the start of `bytes`, which it moves past; none where cut
/// short.
fn ungrouped(bytes: &mut &[u8]) -> Option<u64> {
    let mut value = 0_u64;
    let mut shift = 0_u32;
    loop {
        let (&head, rest) = bytes.split_first()?;
        *bytes = rest;
        value |= u64::from(head & 0x7F).checked_shl(shift)?;
        if head & 0x80 == 0 {
            return Some(value);
        }
        shift = shift.saturating_add(7);
    }
}

/// The object [`pack`] packed at the start of `bytes`, which it moves past, each stream's data
/// the next of `data`; none where cut short.
fn unpacked(bytes: &mut &[u8], data: &mut Iter<'_, Data>) -> Option<Object> {
    let (&tag, rest) = bytes.split_first()?;
    *bytes = rest;
    Some(match tag {
        b'[' => {
            let mut items = Vec::new();
            for _ in 0..ungrouped(bytes)? {
                items.push(unpacked(bytes, data)?);
            }
            Object::Array(items)
        }
        b't' | b'f' => Object::Boolean(tag == b't'),
        b'<' => Object::Dictionary(unpacked_pairs(bytes, data)?),
        b'i' => Object::Integer(i64::try_from(ungrouped(bytes)?).ok()?),
        b'-' => Object::Integer(0_i64.checked_sub_unsigned(ungrouped(bytes)?)?),
        b'/' => Object::Name(taken(bytes)?),
        b'n' => Object::Null,
        b'r' => {
            let (bits, after) = bytes.split_first_chunk::<8>()?;
            *bytes = after;
            let value = bits
                .iter()
                .fold(0_u64, |sum, &part| sum.wrapping_shl(8) | u64::from(part));
            Object::Real(f64::from_bits(value))
        }
        b'R' => Object::Reference(ObjectId {
            generation: u16::try_from(ungrouped(bytes)?).ok()?,
            number: u32::try_from(ungrouped(bytes)?).ok()?,
        }),
        b's' => {
            let found = Box::new(data.next()?.clone());
            Object::Stream(unpacked_pairs(bytes, data)?, found)
        }
        b'(' => Object::String(taken(bytes)?),
        _ => return None,
    })
}

/// The dictionary [`pack_pairs`] packed at the start of `bytes`, as [`unpacked`] reads.
fn unpacked_pairs(bytes: &mut &[u8], data: &mut Iter<'_, Data>) -> Option<Dictionary> {
    let mut entries = Vec::new();
    for _ in 0..ungrouped(bytes)? {
        let key = taken(bytes)?;
        entries.push((key, unpacked(bytes, data)?));
    }
    Some(entries)
}
