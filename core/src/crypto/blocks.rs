//! Padding and parsing a message into blocks for SHA-1 and SHA-2 (FIPS 180-4, 5.1 and 5.2).

/// A message being split into `N`-byte blocks.
#[derive(Clone, Debug)]
pub(super) struct Blocks<const N: usize> {
    /// The start of the current block.
    buffer: [u8; N],
    /// Bytes given so far.
    length: u64,
}

impl<const N: usize> Blocks<N> {
    /// Bytes in the current block.
    fn filled(&self) -> usize {
        let mask = u64::try_from(N.wrapping_sub(1)).unwrap_or_default();
        usize::try_from(self.length & mask).unwrap_or_default()
    }

    /// Pads the message (FIPS 180-4, 5.1) and passes its last blocks to `compress`.
    pub(super) fn finish<F>(mut self, mut compress: F)
    where
        F: FnMut(&[u8; N]),
    {
        let bits = u128::from(self.length).wrapping_shl(3);
        let field = N >> 3_u8;
        self.update(&[0x80], &mut compress);
        let room = N.saturating_sub(field);
        let filled = self.filled();
        let zeros = if filled <= room {
            room.saturating_sub(filled)
        } else {
            N.saturating_sub(filled).saturating_add(room)
        };
        self.update([0; N].get(..zeros).unwrap_or_default(), &mut compress);
        let mut tail = [0; 16];
        put(&mut tail, bits);
        self.update(
            tail.get(16_usize.saturating_sub(field)..)
                .unwrap_or_default(),
            &mut compress,
        );
    }

    /// No message yet.
    pub(super) const fn new() -> Self {
        Self {
            buffer: [0; N],
            length: 0,
        }
    }

    /// Adds `data` to the message, passing each block it completes to `compress`.
    pub(super) fn update<F>(&mut self, data: &[u8], mut compress: F)
    where
        F: FnMut(&[u8; N]),
    {
        let filled = self.filled();
        self.length = self
            .length
            .wrapping_add(u64::try_from(data.len()).unwrap_or(u64::MAX));
        let take = N.saturating_sub(filled).min(data.len());
        let (head, rest) = data.split_at_checked(take).unwrap_or_default();
        let end = filled.saturating_add(take);
        if let Some(slot) = self.buffer.get_mut(filled..end) {
            slot.copy_from_slice(head);
        }
        if end < N {
            return;
        }
        compress(&self.buffer);
        let (chunks, tail) = rest.as_chunks();
        for block in chunks {
            compress(block);
        }
        if let Some(slot) = self.buffer.get_mut(..tail.len()) {
            slot.copy_from_slice(tail);
        }
    }
}

/// Writes `value`'s low bytes to `out`, most significant first.
pub(super) fn put(out: &mut [u8], mut value: u128) {
    for byte in out.iter_mut().rev() {
        *byte = u8::try_from(value & 0xFF).unwrap_or_default();
        value >>= 8_u8;
    }
}
