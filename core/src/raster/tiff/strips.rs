//! The strips of a TIFF frame (TIFF 6.0, 8).

use super::super::{Filter, READ, Ranges, WRITE, malformed};
use super::directory::{Array, Directory, HEADER, INTEGERS, Numbers};
use super::{ROWS_PER_STRIP, STRIP_BYTE_COUNTS, STRIP_OFFSETS};
use crate::PdfError;
use crate::input::Source;
use crate::pull::{Pull, room};

/// A strip's offset and length.
pub(super) type Part = (u32, u32);

/// Where the strips of a frame are.
#[derive(Debug)]
pub(in crate::raster) struct Places {
    /// The length of each.
    counts: Array,
    /// The frame's rows.
    height: u32,
    /// The offset of each.
    offsets: Array,
    /// Rows of each but the last, which may have fewer.
    rows: u32,
    /// The file's bytes.
    size: u64,
    /// The file.
    source: Source,
}

impl Places {
    /// Checks that each strip holds bytes of the file, and all together no more than it, so that
    /// what they decode or copy to does not grow with their number.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) unless they do, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails.
    pub(super) fn check(&self) -> Result<(), PdfError> {
        let mut left = self.size;
        let mut walk = self.walk();
        while let Some((_, (offset, length))) = walk.next()? {
            let end = u64::from(offset).saturating_add(u64::from(length));
            if u64::from(offset) < HEADER || length == 0 || end > self.size {
                return Err(malformed());
            }
            left = left.checked_sub(u64::from(length)).ok_or_else(malformed)?;
        }
        Ok(())
    }

    /// How many there are.
    pub(super) const fn count(&self) -> u32 {
        self.offsets.count()
    }

    /// Those of `directory`, of a frame of `height` rows, not yet checked.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) without their offsets or lengths or with another number of them than the rows take, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails.
    pub(super) fn new(directory: &Directory, height: u32) -> Result<Self, PdfError> {
        let rows = directory.number(ROWS_PER_STRIP)?.unwrap_or(u32::MAX);
        let wanted = height
            .saturating_sub(1)
            .checked_div(rows)
            .ok_or_else(malformed)?
            .saturating_add(1);
        let array = |tag| {
            directory
                .array(tag, INTEGERS)?
                .filter(|found| found.count() == wanted)
                .ok_or_else(malformed)
        };
        Ok(Self {
            counts: array(STRIP_BYTE_COUNTS)?,
            height,
            offsets: array(STRIP_OFFSETS)?,
            rows,
            size: directory.file().size(),
            source: directory.file().source().clone(),
        })
    }

    /// Rows of each but the last.
    pub(super) const fn rows(&self) -> u32 {
        self.rows
    }

    /// The file.
    pub(super) const fn source(&self) -> &Source {
        &self.source
    }

    /// Bytes of their offsets and lengths.
    pub(super) fn stored(&self) -> u64 {
        self.counts.length().saturating_add(self.offsets.length())
    }

    /// They, from the top.
    pub(super) fn walk(&self) -> Walk {
        Walk {
            counts: self.counts.numbers(),
            left: self.height,
            offsets: self.offsets.numbers(),
            rows: self.rows,
        }
    }
}

/// Data whose bytes have their low bit first, as `CCITTFaxDecode` reads it, high bit first.
struct Reversed(Ranges);

impl Pull for Reversed {
    fn pass(&mut self, count: u64) -> Result<u64, PdfError> {
        self.0.pass(count)
    }

    fn pull(&mut self, buf: &mut [u8]) -> Result<usize, PdfError> {
        let count = self.0.pull(buf)?;
        for byte in buf.iter_mut().take(count) {
            *byte = byte.reverse_bits();
        }
        Ok(count)
    }
}

/// Strips kept as they are, each an image of its own.
#[derive(Debug)]
pub(in crate::raster) struct Strips {
    /// What decodes each.
    filter: Filter,
    /// The frame's rows.
    height: u32,
    /// They, from the top.
    parts: Vec<Part>,
    /// Each byte's first bit is its low one (`FillOrder` 2).
    reversed: bool,
    /// Rows of each but the last.
    rows: u32,
    /// The offset and length of what goes before the data of each in place of its first 2 bytes:
    /// JPEG tables without their end marker (Technical Note 2).
    tables: Option<(u64, u64)>,
}

impl Strips {
    /// How many there are.
    pub(in crate::raster) const fn count(&self) -> usize {
        self.parts.len()
    }

    /// The data of strip `index`, of the file `source`, for a save.
    pub(in crate::raster) fn data(&self, source: &Source, index: usize) -> Box<dyn Pull> {
        let stored = Ranges::new(source, &self.parts(index), WRITE);
        if self.reversed {
            Box::new(Reversed(stored))
        } else {
            Box::new(stored)
        }
    }

    /// What decodes each.
    pub(in crate::raster) const fn filter(&self) -> Filter {
        self.filter
    }

    /// Bytes of the data of strip `index`.
    pub(in crate::raster) fn length(&self, index: usize) -> u64 {
        self.parts(index)
            .iter()
            .fold(0, |sum, part| part.1.saturating_add(sum))
    }

    /// Those of `places`, each decoded by `filter`, its bytes' low bit first if `reversed`, after
    /// `tables`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a source cut since, [`ErrorCode::Io`](crate::ErrorCode::Io) if it fails.
    pub(super) fn new(
        places: &Places,
        filter: Filter,
        reversed: bool,
        tables: Option<(u64, u64)>,
    ) -> Result<Self, PdfError> {
        let mut parts = room(usize::try_from(places.count()).unwrap_or(usize::MAX), READ)?;
        let mut walk = places.walk();
        while let Some((_, part)) = walk.next()? {
            parts.push(part);
        }
        Ok(Self {
            filter,
            height: places.height,
            parts,
            reversed,
            rows: places.rows,
            tables,
        })
    }

    /// The offsets and lengths of the data of strip `index`, in order.
    fn parts(&self, index: usize) -> Vec<(u64, u64)> {
        let (offset, length) = self.parts.get(index).copied().unwrap_or_default();
        let whole = (u64::from(offset), u64::from(length));
        let rest = (whole.0.saturating_add(2), whole.1.saturating_sub(2));
        self.tables
            .map_or_else(|| vec![whole], |tables| vec![tables, rest])
    }

    /// Rows of strip `index`.
    pub(in crate::raster) fn rows(&self, index: usize) -> u32 {
        u32::try_from(index)
            .ok()
            .and_then(|above| above.checked_mul(self.rows))
            .and_then(|above| self.height.checked_sub(above))
            .unwrap_or_default()
            .min(self.rows)
    }
}

/// The strips of a frame, read one at a time from the top.
pub(super) struct Walk {
    /// Their lengths.
    counts: Numbers,
    /// The rows of those left.
    left: u32,
    /// Their offsets.
    offsets: Numbers,
    /// Rows of each but the last.
    rows: u32,
}

impl Walk {
    /// The next, and its rows; `None` after the last.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a source cut since, [`ErrorCode::Io`](crate::ErrorCode::Io) if it fails.
    pub(super) fn next(&mut self) -> Result<Option<(u32, Part)>, PdfError> {
        let rows = self.rows.min(self.left);
        if rows == 0 {
            return Ok(None);
        }
        self.left = self.left.saturating_sub(rows);
        Ok(Some((rows, (self.offsets.next()?, self.counts.next()?))))
    }
}
