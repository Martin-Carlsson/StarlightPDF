//! Fixed pseudo-random numbers.

/// A linear congruential generator.
pub(crate) struct Random(u64);

impl Random {
    /// The next number, less than `limit`.
    pub(crate) fn below(&mut self, limit: u32) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(0x5851_F42D_4C95_7F2D)
            .wrapping_add(0x1405_7B7E_F767_814F);
        let high = self.0.wrapping_shr(32);
        let scaled = high.wrapping_mul(u64::from(limit)).wrapping_shr(32);
        u32::try_from(scaled).unwrap_or(0)
    }

    /// The generator, always with the same numbers.
    pub(crate) const fn new() -> Self {
        Self(0)
    }
}
