//! ECDSA signature verification on P-256 and P-384 (FIPS 186-5, 6.4.2); public keys only, so not constant-time.

use super::modular::{self, Modulus, is_zero};

/// P-256's domain parameters (SP 800-186, 3.2.1.3).
const P256: Domain = Domain {
    coefficient: &[
        0x3BCE_3C3E_27D2_604B,
        0x651D_06B0_CC53_B0F6,
        0xB3EB_BD55_7698_86BC,
        0x5AC6_35D8_AA3A_93E7,
    ],
    generator: (
        &[
            0xF4A1_3945_D898_C296,
            0x7703_7D81_2DEB_33A0,
            0xF8BC_E6E5_63A4_40F2,
            0x6B17_D1F2_E12C_4247,
        ],
        &[
            0xCBB6_4068_37BF_51F5,
            0x2BCE_3357_6B31_5ECE,
            0x8EE7_EB4A_7C0F_9E16,
            0x4FE3_42E2_FE1A_7F9B,
        ],
    ),
    order: &[
        0xF3B9_CAC2_FC63_2551,
        0xBCE6_FAAD_A717_9E84,
        0xFFFF_FFFF_FFFF_FFFF,
        0xFFFF_FFFF_0000_0000,
    ],
    prime: &[
        0xFFFF_FFFF_FFFF_FFFF,
        0x0000_0000_FFFF_FFFF,
        0x0000_0000_0000_0000,
        0xFFFF_FFFF_0000_0001,
    ],
};

/// P-384's domain parameters (SP 800-186, 3.2.1.4).
const P384: Domain = Domain {
    coefficient: &[
        0x2A85_C8ED_D3EC_2AEF,
        0xC656_398D_8A2E_D19D,
        0x0314_088F_5013_875A,
        0x181D_9C6E_FE81_4112,
        0x988E_056B_E3F8_2D19,
        0xB331_2FA7_E23E_E7E4,
    ],
    generator: (
        &[
            0x3A54_5E38_7276_0AB7,
            0x5502_F25D_BF55_296C,
            0x59F7_41E0_8254_2A38,
            0x6E1D_3B62_8BA7_9B98,
            0x8EB1_C71E_F320_AD74,
            0xAA87_CA22_BE8B_0537,
        ],
        &[
            0x7A43_1D7C_90EA_0E5F,
            0x0A60_B1CE_1D7E_819D,
            0xE9DA_3113_B5F0_B8C0,
            0xF8F4_1DBD_289A_147C,
            0x5D9E_98BF_9292_DC29,
            0x3617_DE4A_9626_2C6F,
        ],
    ),
    order: &[
        0xECEC_196A_CCC5_2973,
        0x581A_0DB2_48B0_A77A,
        0xC763_4D81_F437_2DDF,
        0xFFFF_FFFF_FFFF_FFFF,
        0xFFFF_FFFF_FFFF_FFFF,
        0xFFFF_FFFF_FFFF_FFFF,
    ],
    prime: &[
        0x0000_0000_FFFF_FFFF,
        0xFFFF_FFFF_0000_0000,
        0xFFFF_FFFF_FFFF_FFFE,
        0xFFFF_FFFF_FFFF_FFFF,
        0xFFFF_FFFF_FFFF_FFFF,
        0xFFFF_FFFF_FFFF_FFFF,
    ],
};

/// A curve (SP 800-186, 3.2.1).
#[derive(Clone, Copy, Debug)]
pub(crate) enum Curve {
    /// P-256.
    P256,
    /// P-384.
    P384,
}

impl Curve {
    /// The curve's domain parameters.
    const fn domain(self) -> &'static Domain {
        match self {
            Self::P256 => &P256,
            Self::P384 => &P384,
        }
    }
}

/// The domain parameters of a curve `y^2 = x^3 - 3x + b` of prime order: little-endian limbs, the field and
/// the order of one limb count, a multiple of 8 bits each.
#[derive(Debug)]
struct Domain {
    /// `b`.
    coefficient: &'static [u64],
    /// The base point's `x` and `y`.
    generator: (&'static [u64], &'static [u64]),
    /// The order `n` of the base point.
    order: &'static [u64],
    /// The field's prime `p`.
    prime: &'static [u64],
}

/// A point in Jacobian coordinates, `(x / z^2, y / z^3)`, in Montgomery form; the point at infinity when `z` is
/// zero.
#[derive(Clone, Debug)]
struct Point {
    /// `X`.
    x: Vec<u64>,
    /// `Y`.
    y: Vec<u64>,
    /// `Z`.
    z: Vec<u64>,
}

/// The sum of two points ("add-2007-bl", Explicit-Formulas Database), and of the special cases.
fn add(field: &Modulus, left: &Point, right: &Point) -> Point {
    if is_zero(&left.z) {
        return right.clone();
    }
    if is_zero(&right.z) {
        return left.clone();
    }
    let left_square = field.mul(&left.z, &left.z);
    let right_square = field.mul(&right.z, &right.z);
    let left_x = field.mul(&left.x, &right_square);
    let right_x = field.mul(&right.x, &left_square);
    let left_y = field.mul(&field.mul(&left.y, &right.z), &right_square);
    let right_y = field.mul(&field.mul(&right.y, &left.z), &left_square);
    let gap = field.sub(&right_x, &left_x);
    let rise = twice(field, &field.sub(&right_y, &left_y));
    if is_zero(&gap) {
        return if is_zero(&rise) {
            double(field, left)
        } else {
            infinity(field)
        };
    }
    let doubled_gap = twice(field, &gap);
    let gap_factor = field.mul(&doubled_gap, &doubled_gap);
    let cube = field.mul(&gap, &gap_factor);
    let base = field.mul(&left_x, &gap_factor);
    let x = field.sub(
        &field.sub(&field.mul(&rise, &rise), &cube),
        &twice(field, &base),
    );
    let y = field.sub(
        &field.mul(&rise, &field.sub(&base, &x)),
        &twice(field, &field.mul(&left_y, &cube)),
    );
    let sum = field.add(&left.z, &right.z);
    let z = field.mul(
        &field.sub(
            &field.sub(&field.mul(&sum, &sum), &left_square),
            &right_square,
        ),
        &gap,
    );
    Point { x, y, z }
}

/// The public key `04 || x || y` (SEC 1, 2.3.4), if a point of the curve (SP 800-186, D.1.1.2).
fn decode(domain: &Domain, field: &Modulus, point: &[u8]) -> Option<Point> {
    let size = domain.prime.len().checked_mul(8)?;
    let (&tag, coordinates) = point.split_first()?;
    if tag != 4 || coordinates.len() != size.checked_mul(2)? {
        return None;
    }
    let (x_bytes, y_bytes) = coordinates.split_at_checked(size)?;
    let x = field.enter(&field.residue(&modular::limbs(x_bytes))?);
    let y = field.enter(&field.residue(&modular::limbs(y_bytes))?);
    let cube = field.mul(&field.mul(&x, &x), &x);
    let triple = field.add(&field.add(&x, &x), &x);
    let right = field.sub(&field.add(&cube, &field.enter(domain.coefficient)), &triple);
    (field.mul(&y, &y) == right).then(|| Point {
        x,
        y,
        z: field.one(),
    })
}

/// Twice a point ("dbl-2001-b", Explicit-Formulas Database, for `a = -3`).
fn double(field: &Modulus, point: &Point) -> Point {
    let delta = field.mul(&point.z, &point.z);
    let gamma = field.mul(&point.y, &point.y);
    let beta = field.mul(&point.x, &gamma);
    let product = field.mul(&field.sub(&point.x, &delta), &field.add(&point.x, &delta));
    let alpha = field.add(&field.add(&product, &product), &product);
    let quadruple = twice(field, &twice(field, &beta));
    let x = field.sub(&field.mul(&alpha, &alpha), &twice(field, &quadruple));
    let sum = field.add(&point.y, &point.z);
    let z = field.sub(&field.sub(&field.mul(&sum, &sum), &gamma), &delta);
    let gamma_square = field.mul(&gamma, &gamma);
    let y = field.sub(
        &field.mul(&alpha, &field.sub(&quadruple, &x)),
        &twice(field, &twice(field, &twice(field, &gamma_square))),
    );
    Point { x, y, z }
}

/// The point at infinity.
fn infinity(field: &Modulus) -> Point {
    Point {
        x: field.one(),
        y: field.one(),
        z: Vec::new(),
    }
}

/// Twice a field element.
fn twice(field: &Modulus, value: &[u64]) -> Vec<u64> {
    field.add(value, value)
}

/// Whether ECDSA accepts the signature `r`, `s` of `digest` under the key `point` (FIPS 186-5, 6.4.2).
///
/// `point` is `04 || x || y` (SEC 1, 2.3.3), `r` and `s` are big-endian. False for a key not on `curve` or `r`,
/// `s` outside `[1, n - 1]`. A digest longer than the order is cut to its leftmost bits.
pub(crate) fn verify(
    curve: Curve,
    point: &[u8],
    digest: &[u8],
    r_bytes: &[u8],
    s_bytes: &[u8],
) -> bool {
    verify_in(curve.domain(), point, digest, (r_bytes, s_bytes)).unwrap_or(false)
}

/// [`verify`] on `domain`; `None` for input out of range.
fn verify_in(
    domain: &Domain,
    point: &[u8],
    digest: &[u8],
    (r_bytes, s_bytes): (&[u8], &[u8]),
) -> Option<bool> {
    let field = Modulus::new(domain.prime.to_vec())?;
    let group = Modulus::new(domain.order.to_vec())?;
    let key = decode(domain, &field, point)?;
    let scalar = |bytes: &[u8]| {
        group
            .residue(&modular::limbs(bytes))
            .filter(|value| !is_zero(value))
    };
    let r_value = scalar(r_bytes)?;
    let s_inverse = group.invert(&group.enter(&scalar(s_bytes)?));
    let size = domain.order.len().checked_mul(8)?;
    let hashed = modular::limbs(digest.get(..size).unwrap_or(digest));
    let first = group.leave(&group.mul(&group.enter(&hashed), &s_inverse));
    let second = group.leave(&group.mul(&group.enter(&r_value), &s_inverse));
    let (base_x, base_y) = domain.generator;
    let base = Point {
        x: field.enter(base_x),
        y: field.enter(base_y),
        z: field.one(),
    };
    let both = add(&field, &base, &key);
    let mut sum = infinity(&field);
    for pair in modular::bits(&first).zip(modular::bits(&second)) {
        sum = double(&field, &sum);
        let addend = match pair {
            (true, true) => &both,
            (true, false) => &base,
            (false, true) => &key,
            (false, false) => continue,
        };
        sum = add(&field, &sum, addend);
    }
    if is_zero(&sum.z) {
        return Some(false);
    }
    let x = field.leave(&field.mul(&sum.x, &field.invert(&field.mul(&sum.z, &sum.z))));
    Some(group.reduce(&x) == r_value)
}
