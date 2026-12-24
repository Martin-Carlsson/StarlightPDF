//! Arithmetic modulo an odd number, by Montgomery multiplication (P. L. Montgomery, "Modular multiplication
//! without trial division", 1985); for public values only, so not constant-time.
//!
//! Numbers are little-endian 64-bit limbs. With `R = 2^(64 * size)`, `size` the modulus's limb count, a value
//! `x` in Montgomery form is held as `x * R mod modulus`.

use core::iter;

/// An odd modulus above 1 and its Montgomery constants.
#[derive(Clone, Debug)]
pub(crate) struct Modulus {
    /// `-modulus^-1 mod 2^64`.
    inverse: u64,
    /// The modulus, its top limb not zero.
    limbs: Vec<u64>,
    /// One in Montgomery form, `R mod modulus`.
    one: Vec<u64>,
    /// `R^2 mod modulus`, which brings a value into Montgomery form.
    square: Vec<u64>,
}

impl Modulus {
    /// The sum of two values below the modulus, in or out of Montgomery form.
    pub(crate) fn add(&self, left: &[u64], right: &[u64]) -> Vec<u64> {
        let addend = self.fit(right);
        let mut sum = self.fit(left);
        add_in_place(&mut sum, &addend);
        if less(&sum, &addend) || !less(&sum, &self.limbs) {
            sub_in_place(&mut sum, &self.limbs);
        }
        sum
    }

    /// `value * R mod modulus`, `value` in Montgomery form, for any `value` of at most `size` limbs.
    pub(crate) fn enter(&self, value: &[u64]) -> Vec<u64> {
        self.mul(value, &self.square)
    }

    /// `value` padded to `size` limbs; its limbs above `size` dropped.
    fn fit(&self, value: &[u64]) -> Vec<u64> {
        value
            .iter()
            .copied()
            .chain(iter::repeat(0))
            .take(self.limbs.len())
            .collect()
    }

    /// The inverse of `value` in Montgomery form, for a prime modulus (Fermat's little theorem); zero for zero.
    pub(crate) fn invert(&self, value: &[u64]) -> Vec<u64> {
        let mut exponent = self.limbs.clone();
        sub_in_place(&mut exponent, &[2]);
        self.pow(value, &exponent)
    }

    /// `value` out of Montgomery form.
    pub(crate) fn leave(&self, value: &[u64]) -> Vec<u64> {
        self.mul(value, &self.fit(&[1]))
    }

    /// The Montgomery product `left * right / R mod modulus`, for `left` below `R` and `right` below the
    /// modulus or the reverse.
    pub(crate) fn mul(&self, left: &[u64], right: &[u64]) -> Vec<u64> {
        let size = self.limbs.len();
        let mut acc = vec![0_u64; size.saturating_add(2)];
        for word in right.iter().copied().chain(iter::repeat(0)).take(size) {
            mul_add(&mut acc, left, word);
            let factor = acc
                .first()
                .copied()
                .unwrap_or_default()
                .wrapping_mul(self.inverse);
            mul_add(&mut acc, &self.limbs, factor);
            acc.rotate_left(1);
        }
        acc.truncate(size.saturating_add(1));
        let top = acc.pop().unwrap_or_default();
        if top != 0 || !less(&acc, &self.limbs) {
            sub_in_place(&mut acc, &self.limbs);
        }
        acc
    }

    /// The modulus `limbs`, if odd and above 1.
    pub(crate) fn new(mut limbs: Vec<u64>) -> Option<Self> {
        while limbs.last() == Some(&0) {
            let _: Option<u64> = limbs.pop();
        }
        let low = *limbs.first()?;
        if low & 1 == 0 || limbs == [1] {
            return None;
        }
        let mut inverse = low;
        for _ in 0_u8..5 {
            inverse = inverse.wrapping_mul(2_u64.wrapping_sub(low.wrapping_mul(inverse)));
        }
        let bits = u64::try_from(limbs.len()).ok()?.checked_mul(64)?;
        let mut modulus = Self {
            inverse: inverse.wrapping_neg(),
            limbs,
            one: Vec::new(),
            square: Vec::new(),
        };
        let mut one = modulus.fit(&[1]);
        for _ in 0..bits {
            one = modulus.add(&one, &one);
        }
        let two = modulus.add(&one, &one);
        modulus.one = one;
        modulus.square = modulus.pow(&two, &[bits]);
        Some(modulus)
    }

    /// One in Montgomery form.
    pub(crate) fn one(&self) -> Vec<u64> {
        self.one.clone()
    }

    /// `base^exponent` in Montgomery form, `base` in Montgomery form.
    pub(crate) fn pow(&self, base: &[u64], exponent: &[u64]) -> Vec<u64> {
        let mut acc = self.one();
        for bit in bits(exponent).skip_while(|&bit| !bit) {
            acc = self.mul(&acc, &acc);
            if bit {
                acc = self.mul(&acc, base);
            }
        }
        acc
    }

    /// `value mod modulus`, for any `value` of at most `size` limbs.
    pub(crate) fn reduce(&self, value: &[u64]) -> Vec<u64> {
        self.leave(&self.enter(value))
    }

    /// `value` padded to `size` limbs, if below the modulus.
    pub(crate) fn residue(&self, value: &[u64]) -> Option<Vec<u64>> {
        let fitted = self.fit(value);
        (value.len() <= fitted.len() && less(&fitted, &self.limbs)).then_some(fitted)
    }

    /// The difference of two values below the modulus, in or out of Montgomery form.
    pub(crate) fn sub(&self, left: &[u64], right: &[u64]) -> Vec<u64> {
        let subtrahend = self.fit(right);
        let mut difference = self.fit(left);
        let borrow = less(&difference, &subtrahend);
        sub_in_place(&mut difference, &subtrahend);
        if borrow {
            add_in_place(&mut difference, &self.limbs);
        }
        difference
    }
}

/// Adds `other`, no longer than `acc`, to `acc`, modulo `2^(64 * acc.len())`.
fn add_in_place(acc: &mut [u64], other: &[u64]) {
    let mut carry = false;
    for (slot, limb) in acc
        .iter_mut()
        .zip(other.iter().copied().chain(iter::repeat(0)))
    {
        let (sum, first) = slot.overflowing_add(limb);
        let (total, second) = sum.overflowing_add(u64::from(carry));
        *slot = total;
        carry = first || second;
    }
}

/// The bits of `value`, most significant first.
pub(crate) fn bits(value: &[u64]) -> impl Iterator<Item = bool> {
    value.iter().rev().flat_map(|&limb| {
        (0..64_u32)
            .rev()
            .map(move |shift| limb.wrapping_shr(shift) & 1 == 1)
    })
}

/// `value` as `length` big-endian bytes (RFC 8017, 4.1), if it fits.
pub(crate) fn bytes(value: &[u64], length: usize) -> Option<Vec<u8>> {
    let mut digits = value.iter().flat_map(|&limb| {
        (0..64_u32)
            .step_by(8)
            .map(move |shift| u8::try_from(limb.wrapping_shr(shift) & 0xFF).unwrap_or_default())
    });
    let mut out = vec![0_u8; length];
    for slot in out.iter_mut().rev() {
        *slot = digits.next().unwrap_or_default();
    }
    digits.all(|digit| digit == 0).then_some(out)
}

/// Whether `value` is zero.
pub(crate) fn is_zero(value: &[u64]) -> bool {
    value.iter().all(|&limb| limb == 0)
}

/// Whether `left` is below `right`, both of one length.
fn less(left: &[u64], right: &[u64]) -> bool {
    left.iter().rev().lt(right.iter().rev())
}

/// The value of big-endian `bytes` (RFC 8017, 4.2), without leading zero limbs.
pub(crate) fn limbs(bytes: &[u8]) -> Vec<u64> {
    let start = bytes
        .iter()
        .position(|&byte| byte != 0)
        .unwrap_or(bytes.len());
    bytes
        .get(start..)
        .unwrap_or_default()
        .rchunks(8)
        .map(|chunk| {
            chunk
                .iter()
                .fold(0, |acc, &byte| (acc << 8_u8) | u64::from(byte))
        })
        .collect()
}

/// Adds `limbs * factor` to `acc`, dropping a carry out of it.
fn mul_add(acc: &mut [u64], limbs: &[u64], factor: u64) {
    let mut carry = 0_u64;
    for (slot, limb) in acc
        .iter_mut()
        .zip(limbs.iter().copied().chain(iter::repeat(0)))
    {
        let sum = u128::from(limb)
            .wrapping_mul(u128::from(factor))
            .wrapping_add(u128::from(*slot))
            .wrapping_add(u128::from(carry));
        *slot = u64::try_from(sum & u128::from(u64::MAX)).unwrap_or_default();
        carry = u64::try_from(sum >> 64_u8).unwrap_or_default();
    }
}

/// Subtracts `other`, no longer than `acc`, from `acc`, modulo `2^(64 * acc.len())`.
fn sub_in_place(acc: &mut [u64], other: &[u64]) {
    let mut borrow = false;
    for (slot, limb) in acc
        .iter_mut()
        .zip(other.iter().copied().chain(iter::repeat(0)))
    {
        let (difference, first) = slot.overflowing_sub(limb);
        let (total, second) = difference.overflowing_sub(u64::from(borrow));
        *slot = total;
        borrow = first || second;
    }
}
