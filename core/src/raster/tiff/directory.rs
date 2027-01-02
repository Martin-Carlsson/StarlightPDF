//! A TIFF file's directories and the values of their fields (TIFF 6.0, 2).

use core::iter;

use super::super::{Cursor, READ, Ranges, malformed};
use crate::input::Source;
use crate::pull::{Buffered, number, room};
use crate::{ErrorCode, PdfError};

/// Bytes of the header, before which nothing else starts.
pub(super) const HEADER: u64 = 8;

/// The unsigned integers, each read where another is meant: BYTE, SHORT and LONG.
pub(super) const INTEGERS: &Kinds = &[(1, 1), (3, 2), (4, 4)];

/// RATIONAL: two numbers, over and under the line.
pub(super) const RATIONAL: &Kinds = &[(5, 8)];

/// UNDEFINED: bytes.
pub(super) const UNDEFINED: &Kinds = &[(7, 1)];

/// The values of a field.
#[derive(Clone, Debug)]
pub(in crate::raster) struct Array {
    /// The offset of the first.
    at: u64,
    /// How many there are.
    count: u32,
    /// The file.
    file: File,
    /// Bytes of each.
    size: u64,
}

impl Array {
    /// How many there are.
    pub(super) const fn count(&self) -> u32 {
        self.count
    }

    /// Bytes of them all.
    pub(super) fn length(&self) -> u64 {
        self.size.saturating_mul(u64::from(self.count))
    }

    /// Their numbers, read in order.
    pub(super) fn numbers(&self) -> Numbers {
        let whole = Ranges::new(&self.file.source, &[self.part()], READ);
        Numbers {
            data: Buffered::new(whole),
            little: self.file.little,
            size: self.size.min(4),
        }
    }

    /// Their offset and length.
    pub(super) fn part(&self) -> (u64, u64) {
        (self.at, self.length())
    }
}

/// A directory.
#[derive(Debug)]
pub(super) struct Directory {
    /// Its fields, by ascending tag.
    fields: Vec<Field>,
    /// The file.
    file: File,
}

impl Directory {
    /// The values of field `tag`, of one of `kinds`; `None` without it.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for another type, no values, or values at an odd offset or outside the file, [`ErrorCode::Io`] if the source fails.
    pub(super) fn array(&self, tag: u32, kinds: &Kinds) -> Result<Option<Array>, PdfError> {
        let Ok(index) = self.fields.binary_search_by_key(&tag, |field| field.tag) else {
            return Ok(None);
        };
        let field = self.fields.get(index).ok_or_else(malformed)?;
        let &(_, size) = kinds
            .iter()
            .find(|kind| kind.0 == field.kind)
            .ok_or_else(malformed)?;
        let mut array = Array {
            at: field.slot,
            count: field.count,
            file: self.file.clone(),
            size,
        };
        if array.length() > 4 {
            array.at = u64::from(self.file.number(&self.file.bytes::<4>(field.slot)?));
            if array.at < HEADER || array.at & 1 != 0 || !self.file.holds(array.part()) {
                return Err(malformed());
            }
        }
        if field.count == 0 {
            return Err(malformed());
        }
        Ok(Some(array))
    }

    /// The file.
    pub(super) const fn file(&self) -> &File {
        &self.file
    }

    /// Whether it has field `tag`.
    pub(super) fn has(&self, tag: u32) -> bool {
        self.fields
            .binary_search_by_key(&tag, |field| field.tag)
            .is_ok()
    }

    /// The `count` integers of field `tag`; `None` without it.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for another count, else as [`Directory::array`].
    pub(super) fn integers(&self, tag: u32, count: u32) -> Result<Option<Vec<u32>>, PdfError> {
        self.list(tag, INTEGERS, (count, count))
    }

    /// The `numbers` numbers of the `count` values, of `kinds`, of field `tag`; `None` without it.
    ///
    /// # Errors
    ///
    /// As [`Directory::integers`].
    fn list(
        &self,
        tag: u32,
        kinds: &Kinds,
        (count, numbers): (u32, u32),
    ) -> Result<Option<Vec<u32>>, PdfError> {
        let Some(array) = self.array(tag, kinds)? else {
            return Ok(None);
        };
        if array.count != count {
            return Err(malformed());
        }
        let mut values = array.numbers();
        iter::repeat_with(|| values.next())
            .take(usize::try_from(numbers).unwrap_or(usize::MAX))
            .collect::<Result<_, _>>()
            .map(Some)
    }

    /// The integer of field `tag`; `None` without it.
    ///
    /// # Errors
    ///
    /// As [`Directory::integers`].
    pub(super) fn number(&self, tag: u32) -> Result<Option<u32>, PdfError> {
        Ok(self
            .integers(tag, 1)?
            .and_then(|values| values.first().copied()))
    }

    /// The `count` rationals of field `tag`, each as two numbers; `None` without it.
    ///
    /// # Errors
    ///
    /// As [`Directory::integers`].
    pub(super) fn rationals(&self, tag: u32, count: u32) -> Result<Option<Vec<u32>>, PdfError> {
        self.list(tag, RATIONAL, (count, count.saturating_mul(2)))
    }
}

/// An entry of a directory.
#[derive(Debug)]
struct Field {
    /// How many values it has.
    count: u32,
    /// Their type.
    kind: u32,
    /// The offset of its last 4 bytes: the values, or where they are more, their offset.
    slot: u64,
    /// What it is.
    tag: u32,
}

/// A TIFF file.
#[derive(Clone, Debug)]
pub(super) struct File {
    /// Numbers have their low byte first.
    little: bool,
    /// Bytes.
    size: u64,
    /// The file.
    source: Source,
}

impl File {
    /// The `N` bytes at `at`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] past the end, [`ErrorCode::Io`] if the source fails.
    fn bytes<const N: usize>(&self, at: u64) -> Result<[u8; N], PdfError> {
        let mut bytes = [0; N];
        if self.source.read(at, &mut bytes, READ)? != N {
            return Err(malformed());
        }
        Ok(bytes)
    }

    /// Walks the whole chain of directories from `first` on: how many there are, and the offset of
    /// the one of index `wanted`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a directory as [`File::link`] says, or a loop, [`ErrorCode::Io`] if the source fails.
    pub(super) fn chain(&self, first: u64, wanted: u32) -> Result<(u32, Option<u64>), PdfError> {
        let mut count = 0_u32;
        let mut found = None;
        let mut at = first;
        // Directories apart from each other hold no more than the file; those of a loop do.
        let mut left = self.size;
        loop {
            let (next, length) = self.link(at)?;
            left = left.checked_sub(length).ok_or_else(malformed)?;
            if count == wanted {
                found = Some(at);
            }
            count = count.saturating_add(1);
            if next == 0 {
                return Ok((count, found));
            }
            at = next;
        }
    }

    /// The directory at `at`, which [`File::link`] checked.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for one cut or with tags not ascending, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] if the source fails.
    pub(super) fn directory(&self, at: u64) -> Result<Directory, PdfError> {
        let count = self.number(&self.bytes::<2>(at)?);
        let mut cursor = Cursor::new(&self.source, at.saturating_add(2));
        let mut fields: Vec<Field> = room(usize::try_from(count).unwrap_or(usize::MAX), READ)?;
        for _ in 0..count {
            let slot = cursor.offset().saturating_add(8);
            let mut entry = [0; 12];
            if cursor.fill(&mut entry)? != entry.len() {
                return Err(malformed());
            }
            let [t0, t1, k0, k1, c0, c1, c2, c3, ..] = entry;
            let tag = self.number(&[t0, t1]);
            if fields.last().is_some_and(|last| last.tag >= tag) {
                return Err(malformed());
            }
            fields.push(Field {
                count: self.number(&[c0, c1, c2, c3]),
                kind: self.number(&[k0, k1]),
                slot,
                tag,
            });
        }
        Ok(Directory {
            fields,
            file: self.clone(),
        })
    }

    /// Whether the bytes of an offset and a length are in it.
    pub(super) fn holds(&self, (at, length): (u64, u64)) -> bool {
        at.checked_add(length).is_some_and(|end| end <= self.size)
    }

    /// The offset of the directory after the one at `at`, 0 after the last, and the bytes of this.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for one at an odd offset, in the header, outside the file or without fields, [`ErrorCode::Io`] if the source fails.
    pub(super) fn link(&self, at: u64) -> Result<(u64, u64), PdfError> {
        if at < HEADER || at & 1 != 0 {
            return Err(malformed());
        }
        let count = u64::from(self.number(&self.bytes::<2>(at)?));
        if count == 0 {
            return Err(malformed());
        }
        let entries = count.saturating_mul(12).saturating_add(2);
        let next = self.bytes::<4>(at.saturating_add(entries))?;
        Ok((u64::from(self.number(&next)), entries.saturating_add(4)))
    }

    /// Whether numbers have their low byte first.
    pub(super) const fn little(&self) -> bool {
        self.little
    }

    /// The number in `bytes`.
    fn number(&self, bytes: &[u8]) -> u32 {
        ordered(bytes, self.little)
    }

    /// The TIFF in `source` and the offset of its first directory.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Unsupported`] for a `BigTIFF`, [`ErrorCode::Malformed`] for another header or a cut one, [`ErrorCode::Io`] if the source fails.
    pub(super) fn open(source: &Source) -> Result<(Self, u64), PdfError> {
        let mut file = Self {
            little: false,
            size: source.size(READ)?,
            source: source.clone(),
        };
        let [o0, o1, v0, v1, f0, f1, f2, f3] = file.bytes::<8>(0)?;
        file.little = [o0, o1] == *b"II";
        match file.number(&[v0, v1]) {
            42 => Ok((file.clone(), u64::from(file.number(&[f0, f1, f2, f3])))),
            43 => Err(PdfError::new(ErrorCode::Unsupported, READ)),
            _ => Err(malformed()),
        }
    }

    /// Bytes.
    pub(super) const fn size(&self) -> u64 {
        self.size
    }

    /// The source.
    pub(super) const fn source(&self) -> &Source {
        &self.source
    }
}

/// Field types and the bytes of a value of each.
type Kinds = [(u32, u64)];

/// Numbers of a file, read in order.
pub(super) struct Numbers {
    /// Their bytes.
    data: Buffered<Ranges>,
    /// Each has its low byte first.
    little: bool,
    /// Bytes of each, at most 4.
    size: u64,
}

impl Numbers {
    /// The next.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] after the last, [`ErrorCode::Io`] if the source fails.
    pub(super) fn next(&mut self) -> Result<u32, PdfError> {
        let mut value = 0_u32;
        let mut shift = 0_u32;
        for _ in 0..self.size {
            let byte = u32::from(self.data.byte()?.ok_or_else(malformed)?);
            if self.little {
                value |= byte.wrapping_shl(shift);
                shift = shift.wrapping_add(8);
            } else {
                value = value.wrapping_shl(8) | byte;
            }
        }
        Ok(value)
    }
}

/// The number in `bytes`, with their low byte first if `little`.
pub(in crate::raster) fn ordered(bytes: &[u8], little: bool) -> u32 {
    if little {
        bytes.iter().rev().fold(0, |value: u32, byte| {
            value.wrapping_shl(8) | u32::from(*byte)
        })
    } else {
        number(bytes)
    }
}
