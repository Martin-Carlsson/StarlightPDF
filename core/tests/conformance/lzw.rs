//! Reads the LZW streams a save writes, sharing no code with the library.

/// Most bytes the data may decode to.
const MOST: usize = 0x1000_0000;

/// The `LZWDecode` data `data` of `EarlyChange` 1, decoded: codes of 9 to 12 bits, 256 clearing the
/// table, 257 ending the data (ISO 32000-2:2020, 7.4.4.2).
///
/// # Errors
///
/// When the data ends without EOD, holds a code past the table or decodes past 256 MiB.
pub(crate) fn unlzw(data: &[u8]) -> Result<Vec<u8>, &'static str> {
    // Entries from 258, each added one code after the encoder added it.
    let mut added: Vec<Vec<u8>> = Vec::new();
    let mut before: Option<Vec<u8>> = None;
    let mut out = Vec::new();
    let mut at = 0_usize;
    loop {
        let next = added.len().saturating_add(258);
        // A code is 10 bits once entry 511 is made, and so on: one early, as the decoder lags.
        let width = next
            .saturating_add(1)
            .ilog2()
            .saturating_add(1)
            .clamp(9, 12);
        let mut code = 0_usize;
        for _ in 0..width {
            let byte = data.get(at.wrapping_shr(3)).ok_or("LZW data without EOD")?;
            let shift = 7_u32.saturating_sub(u32::try_from(at & 7).unwrap_or(0));
            code = code.wrapping_shl(1) | usize::from(byte.wrapping_shr(shift) & 1);
            at = at.saturating_add(1);
        }
        if code == 256 {
            added.clear();
            before = None;
            continue;
        }
        if code == 257 {
            return Ok(out);
        }
        let string = match (u8::try_from(code), code.checked_sub(258)) {
            (Ok(byte), _) => vec![byte],
            (Err(_), Some(index)) if index < added.len() => added
                .get(index)
                .cloned()
                .ok_or("an LZW code past the table")?,
            (Err(_), Some(_)) if code == next => {
                let mut made = before.clone().ok_or("an LZW code past the table")?;
                made.push(*made.first().ok_or("an empty LZW string")?);
                made
            }
            (Err(_), _) => return Err("an LZW code past the table"),
        };
        if let Some(mut made) = before.take()
            && next < 0x1000
        {
            made.push(*string.first().ok_or("an empty LZW string")?);
            added.push(made);
        }
        out.extend_from_slice(&string);
        if out.len() > MOST {
            return Err("too much data");
        }
        before = Some(string);
    }
}
