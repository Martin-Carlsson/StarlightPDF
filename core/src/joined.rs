//! A page's content streams read as one (ISO 32000-2:2020, 7.8.2).

use crate::PdfError;
use crate::overlay::Object;
use crate::pull::Pull;
use crate::writer::size;

/// The deviation of a content stream that cannot be read.
pub(crate) const DAMAGED: &str = "a content stream is damaged";

/// A page's content streams as one, white space between them, from so many bytes into the first.
pub(crate) struct Joined<'doc, S> {
    /// The stream being read.
    current: Option<Box<dyn Pull + 'doc>>,
    /// The stream after it.
    next: usize,
    /// The bytes given.
    read: u64,
    /// The bytes of the first stream not given.
    skip: u64,
    /// The streams.
    streams: S,
}

impl<S> Joined<'_, S> {
    /// The streams `streams` from `skip` bytes into the first.
    pub(crate) const fn starting(streams: S, skip: u64) -> Self {
        Self {
            current: None,
            next: 0,
            read: 0,
            skip,
            streams,
        }
    }
}

impl<'doc, S: Streams<'doc>> Pull for Joined<'doc, S> {
    fn pass(&mut self, _count: u64) -> Result<u64, PdfError> {
        Ok(0)
    }

    fn pull(&mut self, buf: &mut [u8]) -> Result<usize, PdfError> {
        if buf.is_empty() {
            return Ok(0);
        }
        loop {
            if let Some(data) = self.current.as_mut() {
                // Damage ends that stream, not those after it.
                let read = self.streams.read(data.pull(buf))?;
                if let Some(count @ 1..) = read {
                    let dropped = usize::try_from(self.skip).unwrap_or(usize::MAX).min(count);
                    self.skip = self.skip.saturating_sub(size(dropped));
                    if dropped == count {
                        continue;
                    }
                    if dropped > 0 {
                        buf.copy_within(dropped..count, 0);
                    }
                    let given = count.saturating_sub(dropped);
                    self.read = self.read.saturating_add(size(given));
                    return Ok(given);
                }
                (self.current, self.skip) = (None, 0);
                self.streams.ended(self.read);
                if let Some(slot) = buf.first_mut() {
                    *slot = b'\n';
                    self.read = self.read.saturating_add(1);
                    return Ok(1);
                }
            }
            let Some(item) = self.streams.listed().get(self.next).cloned() else {
                return Ok(0);
            };
            self.next = self.next.saturating_add(1);
            self.current = self.streams.open(item)?;
            if self.current.is_none() {
                self.skip = 0;
            }
            self.streams.begun(self.read, self.current.is_some());
        }
    }
}

/// The streams a [`Joined`] reads, and what it tells of them.
pub(crate) trait Streams<'doc> {
    /// A stream begins `at` bytes into those given, `opened` with data.
    fn begun(&self, at: u64, opened: bool);

    /// The stream being read ends `at` bytes into those given.
    fn ended(&self, at: u64);

    /// The streams, in order.
    fn listed(&self) -> &[Object];

    /// The data of the stream `item`, taking work; none for null or where damage leaves it
    /// unopened.
    ///
    /// # Errors
    ///
    /// Those ending the read: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed), [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded), [`ErrorCode::Io`](crate::ErrorCode::Io), [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded), [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported), [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
    fn open(&self, item: Object) -> Result<Option<Box<dyn Pull + 'doc>>, PdfError>;

    /// The bytes a stream's data gave, `read`: `None` where damage ends it.
    ///
    /// # Errors
    ///
    /// Those ending the read, as [`Self::open`].
    fn read(&self, read: Result<usize, PdfError>) -> Result<Option<usize>, PdfError>;
}
