//! SHA-1 (FIPS 180-4, 6.1), for verifying signatures only.

use super::blocks::{Blocks, put};

/// SHA-1's initial hash value (FIPS 180-4, 5.3.1).
const INITIAL: [u32; 5] = [
    0x6745_2301,
    0xEFCD_AB89,
    0x98BA_DCFE,
    0x1032_5476,
    0xC3D2_E1F0,
];

/// A SHA-1 digest being computed (FIPS 180-4, 6.1).
#[derive(Clone, Debug)]
pub(crate) struct Sha1 {
    /// The message so far.
    blocks: Blocks<64>,
    /// The hash value.
    state: [u32; 5],
}

impl Sha1 {
    /// The digest of the bytes given.
    pub(crate) fn finish(mut self) -> [u8; 20] {
        let state = &mut self.state;
        self.blocks.finish(|block| compress(state, block));
        let mut digest = [0; 20];
        for (bytes, word) in digest.as_chunks_mut::<4>().0.iter_mut().zip(self.state) {
            put(bytes, word.into());
        }
        digest
    }

    /// Hashes more bytes.
    pub(crate) fn update(&mut self, data: &[u8]) {
        let state = &mut self.state;
        self.blocks.update(data, |block| compress(state, block));
    }
}

impl Default for Sha1 {
    fn default() -> Self {
        Self {
            blocks: Blocks::new(),
            state: INITIAL,
        }
    }
}

/// SHA-1's compression of `block` into `state` (FIPS 180-4, 6.1.2), with its functions and constants (4.1.1,
/// 4.2.1).
fn compress(state: &mut [u32; 5], block: &[u8; 64]) {
    let mut schedule = [0_u32; 80];
    for (word, bytes) in schedule.iter_mut().zip(block.as_chunks::<4>().0) {
        *word = bytes
            .iter()
            .fold(0, |acc, &byte| (acc << 8_u8) | u32::from(byte));
    }
    for index in 16_usize..80 {
        let at = |back: usize| {
            schedule
                .get(index.wrapping_sub(back))
                .copied()
                .unwrap_or_default()
        };
        let word = (at(3) ^ at(8) ^ at(14) ^ at(16)).rotate_left(1);
        if let Some(slot) = schedule.get_mut(index) {
            *slot = word;
        }
    }
    let [mut first, mut second, mut third, mut fourth, mut fifth] = *state;
    for (index, word) in schedule.into_iter().enumerate() {
        let (mix, constant) = match index {
            0..20 => ((second & third) ^ (!second & fourth), 0x5A82_7999),
            20..40 => (second ^ third ^ fourth, 0x6ED9_EBA1),
            40..60 => (
                (second & third) ^ (second & fourth) ^ (third & fourth),
                0x8F1B_BCDC,
            ),
            _ => (second ^ third ^ fourth, 0xCA62_C1D6),
        };
        let next = first
            .rotate_left(5)
            .wrapping_add(mix)
            .wrapping_add(fifth)
            .wrapping_add(constant)
            .wrapping_add(word);
        fifth = fourth;
        fourth = third;
        third = second.rotate_left(30);
        second = first;
        first = next;
    }
    let work = [first, second, third, fourth, fifth];
    for (value, add) in state.iter_mut().zip(work) {
        *value = value.wrapping_add(add);
    }
}
