//! Objects that are not streams packed into object streams where the file is then smaller, or
//! encrypted (ISO 32000-2:2020, 7.5.7).

use crate::PdfError;
use crate::deflate::Deflate;
use crate::overlay::Object;
use crate::writer::{DONE, Numbers, Out, PACKED, renumbered, size, value};

/// The most an entry in a cross-reference stream takes.
const ENTRY: u64 = 8;

/// The fewest bytes a cross-reference stream entry saves over a table entry (7.5.4, 7.5.8).
const GAIN: u64 = 12;

/// The most members of an object stream.
const MEMBERS: usize = 100;

/// The most bytes a cross-reference stream's wrapping and own entry take beyond a table's head
/// and trailer: charged to the first object stream, which gains [`GAIN`] per object numbered.
const SWITCH: u64 = 110;

/// The bytes of its members' texts at which an object stream is full.
const TEXTS: usize = 0x1_0000;

/// Objects gathered for one object stream.
#[derive(Default)]
pub(super) struct Chunk {
    /// Each member's new number and where its text starts.
    members: Vec<(u32, usize)>,
    /// Whether an object stream was written.
    packed: bool,
    /// The members' texts, each ended by a newline.
    texts: Vec<u8>,
}

impl Chunk {
    /// Adds `object`, new number `number`, writing the chunk once full.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, the object numbers or the offsets a file takes, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source or the output fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when the progress callback cancels, [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed.
    pub(super) fn add(
        &mut self,
        out: &mut Out<'_>,
        numbers: &mut Numbers<'_>,
        number: usize,
        object: Object,
    ) -> Result<(), PdfError> {
        let start = self.texts.len();
        value(&mut self.texts, object, numbers)?;
        self.texts.push(b'\n');
        self.members
            .push((u32::try_from(number).unwrap_or_default(), start));
        if self.members.len() >= MEMBERS || self.texts.len() >= TEXTS {
            self.write(out, numbers)?;
        }
        Ok(())
    }

    /// Writes what is left; whether an object stream was written.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past the object numbers, the policy's object limit or the offsets a file takes, [`ErrorCode::Io`](crate::ErrorCode::Io) if the output fails.
    pub(super) fn finish(
        &mut self,
        out: &mut Out<'_>,
        numbers: &mut Numbers<'_>,
    ) -> Result<bool, PdfError> {
        self.write(out, numbers)?;
        Ok(self.packed)
    }

    /// Writes the members as a deflated object stream where smaller or encrypted, else as they are.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past the object numbers, the policy's object limit or the offsets a file takes, [`ErrorCode::Io`](crate::ErrorCode::Io) if the output or the system's random number generator fails, [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a key the cipher does not take.
    fn write(&mut self, out: &mut Out<'_>, numbers: &mut Numbers<'_>) -> Result<(), PdfError> {
        let ends = self
            .members
            .iter()
            .skip(1)
            .map(|member| member.1)
            .chain([self.texts.len()]);
        let spans: Vec<(u32, usize, usize)> = self
            .members
            .iter()
            .zip(ends)
            .map(|(&(number, start), end)| (number, start, end.saturating_sub(1)))
            .collect();
        if spans.is_empty() {
            return Ok(());
        }
        let mut header = Vec::new();
        let mut plain = 0_u64;
        for &(number, start, end) in &spans {
            header.extend_from_slice(format!("{number} {start} ").as_bytes());
            let wrapped = format!("{number} 0 obj\n\nendobj\n").len();
            plain = plain.saturating_add(size(end.saturating_sub(start).saturating_add(wrapped)));
        }
        let mut flated = Vec::new();
        let mut deflate = Deflate::new(&mut flated);
        deflate.write(&header, &mut flated);
        deflate.write(&self.texts, &mut flated);
        deflate.finish(&mut flated);
        let data = size(flated.len());
        let count = spans.len();
        let head = |number: u32, length: u64| {
            format!(
                "{number} 0 obj\n<< /Type /ObjStm /N {count} /First {} /Filter /FlateDecode /Length {length} >>\nstream\n",
                header.len()
            )
        };
        let tail = b"\nendstream\nendobj\n";
        let next = u32::try_from(numbers.slots.len().saturating_add(1)).unwrap_or(u32::MAX);
        let total = size(head(next, data).len())
            .saturating_add(data)
            .saturating_add(size(tail.len()))
            .saturating_add(ENTRY);
        let (cost, gain) = if self.packed {
            (total, plain)
        } else {
            // And object 0.
            let entries = size(numbers.slots.len()).saturating_add(1);
            (
                total.saturating_add(SWITCH),
                plain.saturating_add(GAIN.saturating_mul(entries)),
            )
        };
        // Written as they are, the members' strings would not be encrypted (7.6.2).
        if cost < gain || out.handler.is_some() {
            let offset = out.at()?;
            let stream = numbers.reserve(offset | DONE)?;
            let cipher = match out.handler {
                Some(handler) => handler.stream_encryptor(
                    numbers.run.objects,
                    (renumbered(stream), out.ivs),
                    &[],
                    (None, false),
                )?,
                None => None,
            };
            if let Some(mut found) = cipher {
                out.put(head(stream, found.length(data)).as_bytes())?;
                found.update(&flated, &mut |piece| out.put(piece))?;
                found.finish(&mut |piece| out.put(piece))?;
            } else {
                out.put(head(stream, data).as_bytes())?;
                out.put(&flated)?;
            }
            out.put(tail)?;
            for (index, &(number, _, _)) in (0_u64..).zip(&spans) {
                numbers.set(number, PACKED | u64::from(stream).wrapping_shl(8) | index);
            }
            self.packed = true;
        } else {
            for &(number, start, end) in &spans {
                numbers.set(number, out.at()?);
                out.put(format!("{number} 0 obj\n").as_bytes())?;
                out.put(self.texts.get(start..end).unwrap_or_default())?;
                out.put(b"\nendobj\n")?;
            }
        }
        self.members.clear();
        self.texts.clear();
        Ok(())
    }
}

/// Slots for `count` objects, the object streams most fill and the cross-reference stream.
pub(super) fn slots(count: usize) -> usize {
    count
        .saturating_add(count.checked_div(MEMBERS).unwrap_or_default())
        .saturating_add(2)
}
