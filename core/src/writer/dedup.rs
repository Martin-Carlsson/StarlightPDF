//! Identical streams and shared resources stored once, each reference to one then referring to
//! the one kept (ISO 32000-2:2020, 7.3.10).

use alloc::collections::BTreeSet;
use core::{array, mem};

use crate::crypto::sha2::sha256;
use crate::limits::{Charge, mapped, reserved};
use crate::objects::ObjectId;
use crate::overlay::{Data, Object};
use crate::pull::fill;
use crate::store::Objects;
use crate::stream::as_stored;
use crate::writer::{CHUNK, OPERATION, Rewrite, Written, asking};
use crate::{ErrorCode, PdfError};

/// The colour space families arrays name (8.6).
const FAMILIES: [&[u8]; 8] = [
    b"CalGray",
    b"CalRGB",
    b"DeviceN",
    b"ICCBased",
    b"Indexed",
    b"Lab",
    b"Pattern",
    b"Separation",
];

/// The bytes of a SHA-256 hash.
const HASH: usize = 32;

/// The tables of a [`Map`], a power of two: each holds the keys whose spread's top bits pick it.
const PARTS: usize = 64;

/// Spreads keys over slots: 2^64 over the golden ratio.
const SPREAD: u64 = 0x9E37_79B9_7F4A_7C15;

/// The types of dictionaries that are only shared resources (8.4.5, 9.6, 9.8).
const TYPES: [&[u8]; 4] = [b"Encoding", b"ExtGState", b"Font", b"FontDescriptor"];

/// Values below 2^`low`, never 0, by the bits of a key from `low` on, each packed below those
/// in the first free slot, from the one the key spreads to, of the table of [`PARTS`] it picks.
///
/// 8 bytes a slot, a table grown by a quarter when seven eighths would be in use.
struct Map<'run> {
    /// Bits of a slot below the key's: the value's.
    low: u32,
    /// The objects whose memory budget the tables are charged to.
    objects: Objects<'run>,
    /// The tables.
    parts: [Part<'run>; PARTS],
}

impl<'run> Map<'run> {
    /// The bits of a key kept.
    const fn above(&self) -> u64 {
        u64::MAX.wrapping_shl(self.low)
    }

    /// The values under `key`.
    fn get(&self, key: u64) -> impl Iterator<Item = u32> {
        let above = self.above();
        let high = key & above;
        let (part, bits) = spread(high);
        let slots = self
            .parts
            .get(part)
            .map_or_default(|found| found.slots.as_slice());
        probe(slots.len(), bits)
            .map(|at| slots.get(at).copied().unwrap_or_default())
            .take_while(|&slot| slot != 0)
            .filter(move |&slot| slot & above == high)
            .map(move |slot| u32::try_from(slot & !above).unwrap_or_default())
    }

    /// Adds `value` under `key`, its table grown first when seven eighths would be in use.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::LimitExceeded`] when its
    /// table cannot grow.
    fn insert(&mut self, key: u64, value: u32) -> Result<(), PdfError> {
        let (above, objects) = (self.above(), self.objects);
        let high = key & above;
        let Some(part) = self.parts.get_mut(spread(high).0) else {
            return Ok(());
        };
        let length = part.slots.len();
        if part.count.saturating_add(1).saturating_mul(8) > length.saturating_mul(7) {
            let wanted = length.saturating_add(length.wrapping_shr(2)).max(8);
            // Beside the old until it is freed.
            let mut charge = objects.memory();
            charge.take(reserved::<u64>(wanted), OPERATION)?;
            let mut grown = Vec::new();
            grown.try_reserve_exact(wanted).map_err(|_error| limit())?;
            grown.resize(wanted, 0);
            for &slot in part.slots.iter().filter(|&&slot| slot != 0) {
                place(&mut grown, slot, above);
            }
            part.slots = grown;
            part.charge = charge;
        }
        place(&mut part.slots, high | u64::from(value), above);
        part.count = part.count.saturating_add(1);
        Ok(())
    }

    /// None, values below 2^`low`, charged to `objects`' memory budget.
    fn new(low: u32, objects: Objects<'run>) -> Self {
        Self {
            low,
            objects,
            parts: array::from_fn(|_part| Part {
                charge: objects.memory(),
                count: 0,
                slots: Vec::new(),
            }),
        }
    }
}

/// Per object merged its number and that of the one kept, in order of either: 12 bytes each.
#[derive(Default)]
pub(super) struct Merged {
    /// Places in `by_old` in order of the one kept, then the merged.
    by_kept: Vec<u32>,
    /// Merged, then kept.
    by_old: Vec<(u32, u32)>,
}

impl Merged {
    /// The number of the object kept for merged object `old`.
    pub(super) fn kept(&self, old: u32) -> Option<u32> {
        let at = self.by_old.binary_search_by_key(&old, |pair| pair.0).ok()?;
        self.by_old.get(at).map(|pair| pair.1)
    }

    /// The pairs of `map`, merged by number above 32 bits, kept, each table freed once taken;
    /// charged to `charge`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::LimitExceeded`] when the
    /// pairs cannot be held.
    fn new(map: Map<'_>, charge: &mut Charge<'_>) -> Result<Self, PdfError> {
        let count = map.parts.iter().map(|part| part.count).sum();
        charge.take(
            reserved::<(u32, u32)>(count).saturating_add(reserved::<u32>(count)),
            OPERATION,
        )?;
        let mut by_old = Vec::new();
        by_old.try_reserve_exact(count).map_err(|_error| limit())?;
        for part in map.parts {
            by_old.extend(
                part.slots
                    .into_iter()
                    .filter(|&slot| slot != 0)
                    .map(|slot| {
                        (
                            u32::try_from(slot.wrapping_shr(32)).unwrap_or_default(),
                            u32::try_from(slot & u64::from(u32::MAX)).unwrap_or_default(),
                        )
                    }),
            );
        }
        by_old.sort_unstable();
        let mut by_kept = Vec::new();
        by_kept
            .try_reserve_exact(by_old.len())
            .map_err(|_error| limit())?;
        by_kept.extend((0..=u32::MAX).take(by_old.len()));
        by_kept.sort_unstable_by_key(|&at| {
            let (old, kept) = entry(&by_old, at);
            (kept, old)
        });
        Ok(Self { by_kept, by_old })
    }

    /// The objects merged into object `kept`.
    pub(super) fn olds(&self, kept: u32) -> impl Iterator<Item = u32> {
        let start = self
            .by_kept
            .partition_point(|&at| entry(&self.by_old, at).1 < kept);
        self.by_kept
            .get(start..)
            .unwrap_or_default()
            .iter()
            .map(|&at| entry(&self.by_old, at))
            .take_while(move |pair| pair.1 == kept)
            .map(|pair| pair.0)
    }
}

/// A table of a [`Map`].
struct Part<'run> {
    /// What the slots are charged.
    charge: Charge<'run>,
    /// Values held.
    count: usize,
    /// The slots, 0 when free.
    slots: Vec<u64>,
}

/// Reads objects, members of object streams read on, and merges those written alike.
struct Reader<'run, 'call> {
    /// What the sets are charged.
    charge: Charge<'run>,
    /// The streams encrypted as embedded files though untyped, kept apart from others.
    embedded: &'call BTreeSet<u32>,
    /// Per object merged, by number above 32 bits, the one kept.
    merged: Map<'run>,
    /// The objects walked whose references are not all added.
    open: Set,
    /// The objects reached without passing one [`candidate`] names.
    reached: Set,
    /// What is written.
    run: &'call Rewrite<'run>,
    /// The objects walked: of those reached, those [`candidate`] does not name, then those added.
    seen: Set,
    /// The numbers below which objects are written.
    size: u32,
    /// The objects kept, by the hash of their text and data.
    table: Map<'run>,
    /// The objects read.
    written: Written<'run>,
}

impl Reader<'_, '_> {
    /// Merges object `number`, `object`, whose references are added, into the first kept that is
    /// written alike, else keeps it.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit or when bookkeeping cannot grow, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn add(&mut self, number: u32, object: &Object) -> Result<(), PdfError> {
        let mut text = Vec::new();
        self.text(number, object, &mut text)?;
        let plain = text.len();
        if let Object::Stream(_, ref data) = *object {
            text.extend_from_slice(&self.digest(data)?);
        }
        let key = sha256(&text).iter().take(8).fold(0_u64, |value, &byte| {
            value.wrapping_shl(8) | u64::from(byte)
        });
        let alike: Vec<u32> = self.table.get(key).collect();
        for first in alike {
            if self.equal(first, (text.get(..plain).unwrap_or_default(), object))? {
                return self
                    .merged
                    .insert(u64::from(number).wrapping_shl(32), first);
            }
        }
        self.table.insert(key, number)
    }

    /// Appends the numbers of the objects `object` refers to that the writer follows and writes,
    /// none in `skip`, the last first, so that those taken from the end come in order; `out`
    /// charged to `charge`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit or when bookkeeping cannot grow, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::StaleHandle`] once the document changed.
    fn ahead(
        &self,
        object: &Object,
        skip: &Set,
        (out, charge): (&mut Vec<u32>, &mut Charge<'_>),
    ) -> Result<(), PdfError> {
        let start = out.len();
        self.refer(object, skip, (out, charge))?;
        if let Some(added) = out.get_mut(start..) {
            added.reverse();
        }
        Ok(())
    }

    /// Walks object `number`, which [`candidate`] names, `object`, and those not walked it refers
    /// to, in order, each added after those it refers to.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit or when bookkeeping cannot grow, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn descend(&mut self, number: u32, object: Object) -> Result<(), PdfError> {
        // Per object walked whose references are not all added its number, then those of the
        // objects it refers to not walked; only the last one's object is held, the others read
        // again when added.
        let (mut stack, mut charge) = (Vec::new(), self.run.objects.memory());
        let mut held = self.enter((number, object), (&mut stack, &mut charge))?;
        while let Some(top) = stack.pop() {
            if self.open.remove(top) {
                let found = match held.take() {
                    Some(found) => found,
                    None => self.read(top)?,
                };
                self.add(top, &found)?;
                continue;
            }
            if !self.seen.insert(top, &mut self.charge)? {
                continue;
            }
            let found = self.read(top)?;
            if let Some(entered) = self.enter((top, found), (&mut stack, &mut charge))? {
                held = Some(entered);
            }
        }
        Ok(())
    }

    /// The hash of `data`, read in chunks, each hashed after the hash before.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for a filter it cannot use.
    fn digest(&self, data: &Data) -> Result<[u8; HASH], PdfError> {
        let mut stored = as_stored(asking(self.run, data)?, data)?;
        let mut buffer = vec![0; HASH.saturating_add(CHUNK)];
        let mut state = [0; HASH];
        loop {
            let (head, tail) = buffer.split_at_mut(HASH);
            head.copy_from_slice(&state);
            let filled = fill(&mut *stored, tail)?;
            if filled == 0 {
                return Ok(state);
            }
            state = sha256(
                buffer
                    .get(..HASH.saturating_add(filled))
                    .unwrap_or_default(),
            );
        }
    }

    /// Adds object `number`, `object`, when it refers to none not walked, else gives it, its
    /// number and theirs on `stack`, which stays within the decoded limit, charged to `charge`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit or when bookkeeping cannot grow, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn enter(
        &mut self,
        (number, object): (u32, Object),
        (stack, charge): (&mut Vec<u32>, &mut Charge<'_>),
    ) -> Result<Option<Object>, PdfError> {
        let start = stack.len();
        self.push(stack, number, charge)?;
        self.ahead(&object, &self.seen, (stack, charge))?;
        if stack.len() <= start.saturating_add(1) {
            stack.truncate(start);
            self.add(number, &object)?;
            return Ok(None);
        }
        let _new = self.open.insert(number, &mut self.charge)?;
        Ok(Some(object))
    }

    /// Whether object `first` is written alike, byte for byte, to `object`, whose text is `text`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit or when bookkeeping cannot grow, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn equal(&mut self, first: u32, (text, object): (&[u8], &Object)) -> Result<bool, PdfError> {
        let one = self.read(first)?;
        let mut left = Vec::new();
        self.text(first, &one, &mut left)?;
        if left != text {
            return Ok(false);
        }
        let Object::Stream(_, ref kept) = one else {
            return Ok(true);
        };
        let Object::Stream(_, ref other) = *object else {
            return Ok(true);
        };
        let (mut one_data, mut other_data) = (
            as_stored(asking(self.run, kept)?, kept)?,
            as_stored(asking(self.run, other)?, other)?,
        );
        let (mut left_bytes, mut right_bytes) = (vec![0; CHUNK], vec![0; CHUNK]);
        loop {
            let got = fill(&mut *one_data, &mut left_bytes)?;
            let given = fill(&mut *other_data, &mut right_bytes)?;
            if left_bytes.get(..got) != right_bytes.get(..given) {
                return Ok(false);
            }
            if got == 0 {
                return Ok(true);
            }
        }
    }

    /// The number of the object kept for object `number`.
    fn first(&self, number: u32) -> u32 {
        self.merged
            .get(u64::from(number).wrapping_shl(32))
            .next()
            .unwrap_or(number)
    }

    /// Appends `item` to `list`, its growth, to twice and at least 4 items, charged to `charge`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] where grown it would pass the decoded limit or cannot grow,
    /// [`ErrorCode::BudgetExceeded`] past the memory budget.
    fn push(
        &self,
        list: &mut Vec<u32>,
        item: u32,
        charge: &mut Charge<'_>,
    ) -> Result<(), PdfError> {
        if list.len() == list.capacity() {
            let grown = list.capacity().saturating_mul(2).max(4);
            if reserved::<u32>(grown) > self.run.objects.decoded_limit() {
                return Err(limit());
            }
            let more = grown.saturating_sub(list.len());
            charge.reserve_or(list, more, (OPERATION, ErrorCode::LimitExceeded))?;
        }
        list.push(item);
        Ok(())
    }

    /// Reaches each object from `pending`, taken from its end, on without passing one
    /// [`candidate`] names not in `tops`, walking the others, the references of each in order.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit or when bookkeeping cannot grow, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn reach(
        &mut self,
        (mut pending, mut charge): (Vec<u32>, Charge<'_>),
        tops: &[u32],
    ) -> Result<(), PdfError> {
        while let Some(number) = pending.pop() {
            if !self.reached.insert(number, &mut self.charge)? {
                continue;
            }
            let object = self.read(number)?;
            if tops.contains(&number) || !candidate(&object) {
                let _new = self.seen.insert(number, &mut self.charge)?;
                self.ahead(&object, &self.reached, (&mut pending, &mut charge))?;
            }
        }
        Ok(())
    }

    /// Object `number`, as written.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn read(&mut self, number: u32) -> Result<Object, PdfError> {
        self.written.read(self.run, number)
    }

    /// Appends the numbers of the objects `object` refers to that the writer follows, all but a
    /// stream's `Length`, and writes, none in `skip`; `out` charged to `charge`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit or when bookkeeping cannot grow, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::StaleHandle`] once the document changed.
    fn refer(
        &self,
        object: &Object,
        skip: &Set,
        (out, charge): (&mut Vec<u32>, &mut Charge<'_>),
    ) -> Result<(), PdfError> {
        match *object {
            Object::Array(ref items) => {
                for item in items {
                    self.refer(item, skip, (out, charge))?;
                }
            }
            Object::Dictionary(ref entries) => {
                for entry in entries {
                    self.refer(&entry.1, skip, (out, charge))?;
                }
            }
            Object::Reference(id) => {
                if self.valid(id)? && !skip.contains(id.number) {
                    self.push(out, id.number, charge)?;
                }
            }
            Object::Stream(ref entries, _) => {
                for entry in entries.iter().filter(|entry| entry.0 != b"Length") {
                    self.refer(&entry.1, skip, (out, charge))?;
                }
            }
            Object::Boolean(_)
            | Object::Integer(_)
            | Object::Name(_)
            | Object::Null
            | Object::Real(_)
            | Object::String(_) => {}
        }
        Ok(())
    }

    /// Appends the text of object `number`, `object`, first whether it is in `embedded` and what
    /// its change depends on beside it.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit or when bookkeeping cannot grow, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::StaleHandle`] once the document changed.
    fn text(&self, number: u32, object: &Object, out: &mut Vec<u8>) -> Result<(), PdfError> {
        if self.embedded.contains(&number) {
            out.push(b'e');
        }
        if let Some(owner) = self.run.owner.and_then(|owned| owned(number)) {
            ended(out, b'o', &owner.to_string());
        }
        self.value(object, out)
    }

    /// Whether `id` refers to an object the writer writes (7.3.10).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::StaleHandle`] once the document changed.
    fn valid(&self, id: ObjectId) -> Result<bool, PdfError> {
        Ok(id.number != 0
            && id.number < self.size
            && self.run.generation(id.number)? == Some(id.generation))
    }

    /// Appends `object`'s text, telling apart what the writer writes apart: a reference to a
    /// merged object as to the one kept, one to no object as null, a stream without its `Length`,
    /// dictionary entries by key.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit or when bookkeeping cannot grow, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::StaleHandle`] once the document changed.
    fn value(&self, object: &Object, out: &mut Vec<u8>) -> Result<(), PdfError> {
        let mut entries = |open: u8, list: &[(Vec<u8>, Object)]| -> Result<(), PdfError> {
            // Stable: a repeated key keeps its order (7.3.7).
            let mut sorted = Vec::new();
            sorted
                .try_reserve_exact(list.len())
                .map_err(|_error| limit())?;
            sorted.extend(
                list.iter()
                    .filter(|entry| open != b's' || entry.0 != b"Length"),
            );
            sorted.sort_by(|left, right| left.0.cmp(&right.0));
            out.push(open);
            for entry in sorted {
                counted(out, b'/', &entry.0);
                self.value(&entry.1, out)?;
            }
            out.push(b'>');
            Ok(())
        };
        match *object {
            Object::Array(ref items) => {
                out.push(b'[');
                for item in items {
                    self.value(item, out)?;
                }
                out.push(b']');
            }
            Object::Boolean(flag) => out.push(if flag { b't' } else { b'f' }),
            Object::Dictionary(ref list) => entries(b'<', list)?,
            Object::Integer(number) => ended(out, b'i', &number.to_string()),
            Object::Name(ref bytes) => counted(out, b'/', bytes),
            Object::Null => out.push(b'n'),
            Object::Real(number) => ended(out, b'r', &number.to_bits().to_string()),
            Object::Reference(id) => {
                if self.valid(id)? {
                    ended(out, b'R', &self.first(id.number).to_string());
                } else {
                    out.push(b'n');
                }
            }
            Object::Stream(ref list, _) => entries(b's', list)?,
            Object::String(ref bytes) => counted(out, b'(', bytes),
        }
        Ok(())
    }
}

/// Object numbers.
pub(super) enum Set {
    /// One bit per number.
    Dense(Vec<u64>),
    /// The numbers.
    Sparse(BTreeSet<u32>),
}

impl Set {
    /// Whether `number` is in.
    pub(super) fn contains(&self, number: u32) -> bool {
        match *self {
            Self::Dense(ref bits) => usize::try_from(number.wrapping_shr(6))
                .ok()
                .and_then(|at| bits.get(at))
                .is_some_and(|word| word & 1_u64.wrapping_shl(number & 63) != 0),
            Self::Sparse(ref numbers) => numbers.contains(&number),
        }
    }

    /// The first number in from `from` on.
    pub(super) fn first_from(&self, from: u32) -> Option<u32> {
        match *self {
            Self::Dense(ref bits) => {
                let mut at = usize::try_from(from.wrapping_shr(6)).ok()?;
                let mut word = bits.get(at)? & u64::MAX.wrapping_shl(from & 63);
                while word == 0 {
                    at = at.checked_add(1)?;
                    word = *bits.get(at)?;
                }
                u32::try_from(at)
                    .ok()?
                    .checked_mul(64)?
                    .checked_add(word.trailing_zeros())
            }
            Self::Sparse(ref numbers) => numbers.range(from..).next().copied(),
        }
    }

    /// Adds `number`, a sparse entry charged to `charge`; whether it was not there.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] past the memory budget.
    pub(super) fn insert(
        &mut self,
        number: u32,
        charge: &mut Charge<'_>,
    ) -> Result<bool, PdfError> {
        Ok(match *self {
            Self::Dense(ref mut bits) => {
                let bit = 1_u64.wrapping_shl(number & 63);
                usize::try_from(number.wrapping_shr(6))
                    .ok()
                    .and_then(|at| bits.get_mut(at))
                    .is_some_and(|word| {
                        let new = *word & bit == 0;
                        *word |= bit;
                        new
                    })
            }
            Self::Sparse(ref mut numbers) => {
                if numbers.contains(&number) {
                    return Ok(false);
                }
                charge.take(mapped::<u32, ()>(1), OPERATION)?;
                numbers.insert(number)
            }
        })
    }

    /// None of the numbers below `size`, held as those in it when `sparse`, else as a bit each,
    /// charged to `charge`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::LimitExceeded`] when the
    /// bits cannot be held.
    pub(super) fn new(size: u32, sparse: bool, charge: &mut Charge<'_>) -> Result<Self, PdfError> {
        if sparse {
            return Ok(Self::Sparse(BTreeSet::new()));
        }
        let words = usize::try_from(size.wrapping_shr(6))
            .map_err(|_error| limit())?
            .saturating_add(1);
        charge.take(reserved::<u64>(words), OPERATION)?;
        let mut bits = Vec::new();
        bits.try_reserve_exact(words).map_err(|_error| limit())?;
        bits.resize(words, 0);
        Ok(Self::Dense(bits))
    }

    /// Takes out `number`; whether it was there.
    fn remove(&mut self, number: u32) -> bool {
        match *self {
            Self::Dense(ref mut bits) => {
                let bit = 1_u64.wrapping_shl(number & 63);
                usize::try_from(number.wrapping_shr(6))
                    .ok()
                    .and_then(|at| bits.get_mut(at))
                    .is_some_and(|word| {
                        let was = *word & bit != 0;
                        *word &= !bit;
                        was
                    })
            }
            Self::Sparse(ref mut numbers) => numbers.remove(&number),
        }
    }
}

/// Whether `object` may be merged: a stream, or a shared resource of a kind merged.
///
/// The kinds merged: a font, font descriptor, encoding, graphics state, function, shading, CID
/// system info or colour space (7.10, 8.4.5, 8.6, 8.7.4.3, 9.6, 9.7.3, 9.8); never a dictionary
/// whose `Type` names another kind, nor, without one, with a `Subtype`, as an annotation (12.5.2).
fn candidate(object: &Object) -> bool {
    match *object {
        Object::Array(ref items) => items.first().is_some_and(|family| {
            matches!(*family, Object::Name(ref name) if FAMILIES.contains(&name.as_slice()))
        }),
        Object::Dictionary(ref entries) => {
            let has = |key: &[u8]| entries.iter().any(|entry| entry.0 == key);
            let mut types = entries
                .iter()
                .filter(|entry| entry.0 == b"Type")
                .peekable();
            if types.peek().is_some() {
                return types.all(|entry| {
                    matches!(entry.1, Object::Name(ref name) if TYPES.contains(&name.as_slice()))
                });
            }
            !has(b"Subtype")
                && (has(b"FunctionType")
                || has(b"ShadingType")
                || has(b"Differences")
                    || [b"Ordering".as_slice(), b"Registry", b"Supplement"]
                        .into_iter()
                        .all(has))
        }
        Object::Stream(..) => true,
        Object::Boolean(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Null
        | Object::Real(_)
        | Object::Reference(_)
        | Object::String(_) => false,
    }
}

/// Appends `tag`, the count of `bytes`, a colon and `bytes`.
fn counted(out: &mut Vec<u8>, tag: u8, bytes: &[u8]) {
    ended(out, tag, &bytes.len().to_string());
    out.extend_from_slice(bytes);
}

/// Appends `tag`, `digits` and a colon.
fn ended(out: &mut Vec<u8>, tag: u8, digits: &str) {
    out.push(tag);
    out.extend_from_slice(digits.as_bytes());
    out.push(b':');
}

/// The pair at `at` of `pairs`, else zeros.
fn entry(pairs: &[(u32, u32)], at: u32) -> (u32, u32) {
    usize::try_from(at)
        .ok()
        .and_then(|index| pairs.get(index))
        .copied()
        .unwrap_or_default()
}

/// The failure of bookkeeping that cannot be held.
fn limit() -> PdfError {
    PdfError::new(ErrorCode::LimitExceeded, OPERATION)
}

/// Each object reached from `trailer`'s `Root` and `Info`, themselves never merged, below `size`,
/// written alike to one kept, the first such added, with the number of that one; charged to
/// `charge`.
///
/// Merged are streams and the shared resources [`candidate`] names, and what is reached only
/// through them, each added after those it refers to, so chains of any depth merge in one walk; a
/// reference back to one still walked counts as to it. One of `embedded` merges only with another.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit or when bookkeeping cannot grow, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
pub(super) fn merged(
    run: &Rewrite<'_>,
    (trailer, embedded): (&Object, &BTreeSet<u32>),
    size: u32,
    charge: &mut Charge<'_>,
) -> Result<Merged, PdfError> {
    // A member read again is not decoded again from its stream's start.
    let (bounded, objects) = (run.bounded(), run.objects);
    let mut held = objects.memory();
    let (open, reached, seen) = (
        Set::new(size, run.sparse, &mut held)?,
        Set::new(size, run.sparse, &mut held)?,
        Set::new(size, run.sparse, &mut held)?,
    );
    let mut reader = Reader {
        charge: held,
        embedded,
        merged: Map::new(32, objects),
        open,
        reached,
        run: &bounded,
        seen,
        size,
        // A number kept below `size` beside the hash's other bits.
        table: Map::new(
            u32::BITS
                .saturating_sub(size.saturating_sub(1).leading_zeros())
                .max(1),
            objects,
        ),
        written: Written::default(),
    };
    let (mut pending, mut tops, mut listed) = (Vec::new(), Vec::new(), objects.memory());
    tops.try_reserve_exact(2).map_err(|_error| limit())?;
    for key in [b"Root".as_slice(), b"Info"] {
        if let Some(top) = trailer.get(key) {
            if let Object::Reference(id) = top {
                tops.push(id.number);
            }
            reader.refer(&top, &reader.reached, (&mut pending, &mut listed))?;
        }
    }
    pending.reverse();
    reader.reach((pending, listed), &tops)?;
    // The candidates reached, each walked unless walked from one before.
    let mut from = 0;
    while let Some(number) = reader.reached.first_from(from) {
        if reader.seen.insert(number, &mut reader.charge)? {
            let object = reader.read(number)?;
            reader.descend(number, object)?;
        }
        let Some(next) = number.checked_add(1) else {
            break;
        };
        from = next;
    }
    let map = mem::replace(&mut reader.merged, Map::new(32, objects));
    drop(reader);
    Merged::new(map, charge)
}

/// Puts `slot`, the bits `above` marks of a key and a value below, in the first free one of
/// `slots` from the one the key spreads to.
fn place(slots: &mut [u64], slot: u64, above: u64) {
    let free = probe(slots.len(), spread(slot & above).1).find(|&at| slots.get(at) == Some(&0));
    if let Some(found) = free.and_then(|at| slots.get_mut(at)) {
        *found = slot;
    }
}

/// The slots among `count` from the one `bits` falls in, in turn.
fn probe(count: usize, bits: u64) -> impl Iterator<Item = usize> {
    let home = u128::from(bits)
        .wrapping_mul(u128::try_from(count).unwrap_or_default())
        .wrapping_shr(u64::BITS);
    let start = usize::try_from(home).unwrap_or_default();
    (0..count).map(move |step| {
        let at = start.wrapping_add(step);
        at.checked_sub(count).unwrap_or(at)
    })
}

/// The table of [`PARTS`] that `high`, the bits of a key kept, picks, and the bits that spread
/// it among the table's slots.
fn spread(high: u64) -> (usize, u64) {
    let mixed = (high ^ high.wrapping_shr(32)).wrapping_mul(SPREAD);
    let bits = PARTS.trailing_zeros();
    (
        usize::try_from(mixed.wrapping_shr(u64::BITS.wrapping_sub(bits))).unwrap_or_default(),
        mixed.wrapping_shl(bits),
    )
}
