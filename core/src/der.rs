//! DER reading (ITU-T X.690, 8 and 10) from an in-memory slice: elements borrow it, nothing is
//! copied, and no recursion follows the input, so its nesting costs nothing.

/// The tag of a `BIT STRING`.
pub(crate) const BIT_STRING: u8 = 0x03;

/// The tag of a `BOOLEAN`.
pub(crate) const BOOLEAN: u8 = 0x01;

/// The tag of a `GeneralizedTime`.
pub(crate) const GENERALIZED_TIME: u8 = 0x18;

/// The tag of an `INTEGER`.
pub(crate) const INTEGER: u8 = 0x02;

/// The tag of a `NULL`.
pub(crate) const NULL: u8 = 0x05;

/// The tag of an `OCTET STRING`.
pub(crate) const OCTET_STRING: u8 = 0x04;

/// The tag of an `OBJECT IDENTIFIER`.
pub(crate) const OID: u8 = 0x06;

/// The tag of a `SEQUENCE`.
pub(crate) const SEQUENCE: u8 = 0x30;

/// The tag of a `SET`.
pub(crate) const SET: u8 = 0x31;

/// The tag of a `UTCTime`.
pub(crate) const UTC_TIME: u8 = 0x17;

/// An element (X.690, 8.1.1).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Element<'der> {
    /// The contents octets.
    pub contents: &'der [u8],
    /// The whole encoding: identifier, length and contents octets.
    pub encoding: &'der [u8],
    /// The first identifier octet; in the high tag number form (X.690, 8.1.2.4) never a tag a
    /// reader asks for.
    pub tag: u8,
}

/// Reads elements one after another.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Reader<'der> {
    /// What is left to read.
    rest: &'der [u8],
}

impl<'der> Reader<'der> {
    /// The next element; `None` at the end or for a malformed one: a length past the input, too
    /// long or indefinite (X.690, 8.1.3, 10.1).
    pub(crate) fn element(&mut self) -> Option<Element<'der>> {
        let (&tag, mut after) = self.rest.split_first()?;
        if tag & 0x1F == 0x1F {
            // High tag number form: more octets while bit 8 is set (8.1.2.4.2).
            let more = after.iter().position(|&octet| octet & 0x80 == 0)?;
            after = after.get(more.checked_add(1)?..)?;
        }
        let (&first, after_length) = after.split_first()?;
        let (length, contents_on) = if first < 0x80 {
            (usize::from(first), after_length)
        } else {
            let count = usize::from(first & 0x7F);
            if count == 0 || count > 4 {
                return None;
            }
            let (octets, on) = after_length.split_at_checked(count)?;
            let length = octets.iter().try_fold(0_usize, |sum, &octet| {
                sum.checked_mul(0x100)?.checked_add(usize::from(octet))
            })?;
            (length, on)
        };
        let (contents, rest) = contents_on.split_at_checked(length)?;
        let header = self.rest.len().checked_sub(contents_on.len())?;
        let encoding = self.rest.get(..header.checked_add(length)?)?;
        self.rest = rest;
        Some(Element {
            contents,
            encoding,
            tag,
        })
    }

    /// The contents of the next element, which must be tagged `tag`.
    pub(crate) fn expect(&mut self, tag: u8) -> Option<&'der [u8]> {
        self.element()
            .filter(|found| found.tag == tag)
            .map(|found| found.contents)
    }

    /// Whether nothing is left.
    pub(crate) const fn is_empty(&self) -> bool {
        self.rest.is_empty()
    }

    /// A reader of `bytes`.
    pub(crate) const fn new(bytes: &'der [u8]) -> Self {
        Self { rest: bytes }
    }

    /// The next element when tagged `tag`; otherwise `None`, reading nothing.
    pub(crate) fn optional(&mut self, tag: u8) -> Option<Element<'der>> {
        if self.rest.first() == Some(&tag) {
            self.element()
        } else {
            None
        }
    }
}

/// The bits of `BIT STRING` contents `contents` and the count of unused bits in the last octet
/// (X.690, 8.6.2).
pub(crate) fn bits(contents: &[u8]) -> Option<(&[u8], u8)> {
    let (&unused, octets) = contents.split_first()?;
    (unused < 8 && (unused == 0 || !octets.is_empty())).then_some((octets, unused))
}

/// The value of `BOOLEAN` contents `contents` (X.690, 8.2, 11.1).
pub(crate) const fn boolean(contents: &[u8]) -> Option<bool> {
    // Any other octet is true too, as BER has it (8.2.2).
    match *contents {
        [octet] => Some(octet != 0),
        _ => None,
    }
}

/// Days from 1970-01-01 to the date `year`, `month`, `day` of the proleptic Gregorian calendar.
pub(crate) fn days(year: i64, month: u8, day: u8) -> Option<i64> {
    // March first, so that a leap day ends the year.
    let shifted = if month <= 2 {
        year.checked_sub(1)?
    } else {
        year
    };
    let era = shifted.div_euclid(400);
    let of_era = shifted.checked_sub(era.checked_mul(400)?)?;
    let month_from_march = i64::from(if month > 2 {
        month.checked_sub(3)?
    } else {
        month.checked_add(9)?
    });
    let of_year = month_from_march
        .checked_mul(153)?
        .checked_add(2)?
        .checked_div(5)?
        .checked_add(i64::from(day))?
        .checked_sub(1)?;
    let of_cycle = of_era
        .checked_mul(365)?
        .checked_add(of_era.checked_div(4)?)?
        .checked_sub(of_era.checked_div(100)?)?
        .checked_add(of_year)?;
    era.checked_mul(146_097)?
        .checked_add(of_cycle)?
        .checked_sub(719_468)
}

/// The value of two decimal digits.
fn digits(pair: &[u8]) -> Option<u8> {
    match *pair {
        [high @ b'0'..=b'9', low @ b'0'..=b'9'] => high
            .wrapping_sub(b'0')
            .checked_mul(10)?
            .checked_add(low.wrapping_sub(b'0')),
        _ => None,
    }
}

/// The element of tag `tag` whose contents are `parts`, one after another, its length in the
/// fewest octets (X.690, 8.1, 10.1).
#[cfg(feature = "signing")]
pub(crate) fn encoded(tag: u8, parts: &[&[u8]]) -> Vec<u8> {
    let length = parts
        .iter()
        .fold(0_usize, |sum, part| sum.saturating_add(part.len()));
    let mut out = vec![tag];
    match u8::try_from(length) {
        Ok(short) if short < 0x80 => out.push(short),
        Ok(_) | Err(_) => {
            let count = usize::BITS
                .saturating_sub(length.leading_zeros())
                .div_ceil(8);
            out.push(0x80 | u8::try_from(count).unwrap_or_default());
            out.extend((0..count).rev().map(|at| {
                u8::try_from(length.wrapping_shr(at.wrapping_mul(8)) & 0xFF).unwrap_or_default()
            }));
        }
    }
    for part in parts {
        out.extend_from_slice(part);
    }
    out
}

/// The days of `month` in `year`.
const fn month_days(year: i64, month: u8) -> u8 {
    match month {
        2 => {
            if year.trailing_zeros() >= 2
                && (year.rem_euclid(100) != 0 || year.rem_euclid(400) == 0)
            {
                29
            } else {
                28
            }
        }
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// The `SET OF` the elements `items`, in DER's order (X.690, 11.6).
#[cfg(feature = "signing")]
pub(crate) fn set_of(mut items: Vec<Vec<u8>>) -> Vec<u8> {
    items.sort_unstable();
    encoded(SET, &items.iter().map(Vec::as_slice).collect::<Vec<_>>())
}

/// The value of non-negative `INTEGER` contents `contents` when it fits (X.690, 8.3).
pub(crate) fn small(contents: &[u8]) -> Option<u64> {
    if contents.first().is_none_or(|&octet| octet & 0x80 != 0) {
        return None;
    }
    contents.iter().try_fold(0_u64, |sum, &octet| {
        sum.checked_mul(0x100)?.checked_add(u64::from(octet))
    })
}

/// Seconds since 1970-01-01T00:00:00Z of a `UTCTime` or `GeneralizedTime` element, in the form
/// RFC 5280, 4.1.2.5.1 and 4.1.2.5.2 require: seconds, `Z`, no fraction.
pub(crate) fn time(element: &Element<'_>) -> Option<i64> {
    let (year, rest) = match element.tag {
        UTC_TIME => {
            let (two, rest) = element.contents.split_at_checked(2)?;
            let short = i64::from(digits(two)?);
            // 50 to 99 are 1950 to 1999 (4.1.2.5.1).
            let century = if short >= 50 { 1900 } else { 2000 };
            (short.checked_add(century)?, rest)
        }
        GENERALIZED_TIME => {
            let (four, rest) = element.contents.split_at_checked(4)?;
            let (high, low) = four.split_at_checked(2)?;
            (
                i64::from(digits(high)?)
                    .checked_mul(100)?
                    .checked_add(i64::from(digits(low)?))?,
                rest,
            )
        }
        _ => return None,
    };
    let [m1, m2, d1, d2, h1, h2, n1, n2, s1, s2, b'Z'] = *rest else {
        return None;
    };
    let [
        Some(month),
        Some(day),
        Some(hour),
        Some(minute),
        Some(second),
    ] = [[m1, m2], [d1, d2], [h1, h2], [n1, n2], [s1, s2]].map(|pair| digits(&pair))
    else {
        return None;
    };
    if !(1..=12).contains(&month)
        || day == 0
        || day > month_days(year, month)
        || hour > 23
        || minute > 59
        || second > 59
    {
        return None;
    }
    days(year, month, day)?
        .checked_mul(86_400)?
        .checked_add(i64::from(hour).checked_mul(3_600)?)?
        .checked_add(i64::from(minute).checked_mul(60)?)?
        .checked_add(i64::from(second))
}
