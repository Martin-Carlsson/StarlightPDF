//! The input as a source that counts the bytes read from it.

use alloc::sync::Arc;
use core::sync::atomic::{AtomicU64, Ordering};
use std::io;

use starlightpdf::PdfError;
use starlightpdf::input::{ReadAt, ReadAtSourceOptions, Source};

/// The input, summing the bytes served.
pub(crate) struct Counting {
    /// The input.
    bytes: Vec<u8>,
    /// Bytes served.
    served: AtomicU64,
}

impl Counting {
    /// Checks the bytes read: reads growing faster than the input fail.
    ///
    /// # Panics
    ///
    /// Past 512 bytes read per input byte and 1 MiB.
    pub(crate) fn bound(&self) {
        let served = self.served.load(Ordering::Relaxed);
        let len = u64::try_from(self.bytes.len()).unwrap_or(u64::MAX);
        assert!(
            served <= len.saturating_mul(512).saturating_add(1 << 20_u32),
            "read {served} bytes, past 512 per input byte and 1 MiB"
        );
    }

    /// Counts reads of `data`.
    pub(crate) fn new(data: &[u8]) -> Arc<Self> {
        Arc::new(Self {
            bytes: data.to_vec(),
            served: AtomicU64::new(0),
        })
    }

    /// A source over `counting`.
    ///
    /// # Errors
    ///
    /// None.
    pub(crate) fn source(counting: &Arc<Self>) -> Result<Source, PdfError> {
        let read_at: Arc<dyn ReadAt> = Arc::<Self>::clone(counting);
        Source::from_read_at(&read_at, &ReadAtSourceOptions::default())
    }
}

impl ReadAt for Counting {
    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> io::Result<usize> {
        let rest = usize::try_from(offset)
            .ok()
            .and_then(|start| self.bytes.get(start..))
            .unwrap_or_default();
        let count = rest.len().min(buffer.len());
        buffer
            .get_mut(..count)
            .unwrap_or_default()
            .copy_from_slice(rest.get(..count).unwrap_or_default());
        let _before = self.served.fetch_add(
            u64::try_from(count).map_err(io::Error::other)?,
            Ordering::Relaxed,
        );
        Ok(count)
    }

    fn size(&self) -> io::Result<u64> {
        u64::try_from(self.bytes.len()).map_err(io::Error::other)
    }
}
