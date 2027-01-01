//! PDF syntax read with no code from the library (ISO 32000-2:2020, 7.3).

/// Pushes to `string` what the escape at the start of `rest` stands for and returns what follows it.
fn escaped<'data>(rest: &'data [u8], string: &mut Vec<u8>) -> &'data [u8] {
    let Some((&byte, after)) = rest.split_first() else {
        return rest;
    };
    let octal = rest
        .iter()
        .take(3)
        .take_while(|digit| matches!(digit, b'0'..=b'7'))
        .count();
    if octal > 0 {
        let (digits, tail) = rest.split_at(octal);
        string.push(
            digits
                .iter()
                .fold(0_u8, |sum, &digit| sum.wrapping_shl(3) | (digit & 7)),
        );
        return tail;
    }
    match byte {
        b'n' => string.push(b'\n'),
        b'r' => string.push(b'\r'),
        b't' => string.push(b'\t'),
        b'b' => string.push(8),
        b'f' => string.push(12),
        b'\r' => return after.strip_prefix(b"\n").unwrap_or(after),
        b'\n' => {}
        other => string.push(other),
    }
    after
}

/// The bytes of the literal string whose `(` precedes `rest`, escapes resolved, and what follows its `)` (7.3.4.2).
#[must_use = "it has no effect but its result"]
pub(crate) fn literal(mut rest: &[u8]) -> (Vec<u8>, &[u8]) {
    let mut string = Vec::new();
    let mut depth = 0_usize;
    while let Some((&byte, tail)) = rest.split_first() {
        rest = tail;
        match byte {
            b')' if depth == 0 => break,
            b'\\' => rest = escaped(rest, &mut string),
            b'(' => depth = depth.saturating_add(1),
            b')' => depth = depth.saturating_sub(1),
            _ => {}
        }
        if byte != b'\\' {
            string.push(byte);
        }
    }
    (string, rest)
}
