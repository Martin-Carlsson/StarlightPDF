//! Whether the checksums of an sfnt font program balance (ISO/IEC 14496-22: the table directory, and head's
//! checkSumAdjustment).

/// What the whole font adds to with head's checkSumAdjustment.
const WHOLE: u32 = 0xB1B0_AFBA;

/// `balanced` when every checksum of `font` holds, else `unbalanced` and what does not, or `malformed`.
pub(crate) fn checksums(font: &[u8]) -> String {
    match unbalanced(font) {
        None => String::from("malformed"),
        Some(wrong) if wrong.is_empty() => String::from("balanced"),
        Some(wrong) => format!("unbalanced {}", wrong.join(" ")),
    }
}

/// The big-endian number of `size` bytes at `at` in `font`.
fn field(font: &[u8], at: usize, size: usize) -> Option<usize> {
    let bytes = font.get(at..at.checked_add(size)?)?;
    Some(bytes.iter().fold(0, |value: usize, &byte| {
        value.saturating_mul(256).saturating_add(usize::from(byte))
    }))
}

/// The sum of `data` as big-endian 32-bit words, zero-padded to a multiple of 4 bytes.
fn sum(data: &[u8]) -> u32 {
    data.chunks(4).fold(0_u32, |total, chunk| {
        let word = (0..4).fold(0_u32, |word, at| {
            word.wrapping_shl(8) | u32::from(chunk.get(at).copied().unwrap_or(0))
        });
        total.wrapping_add(word)
    })
}

/// The tags of the tables whose recorded checksum is not their data's, head's counted with checkSumAdjustment 0, then
/// `whole` when there is no head or the font does not add to 0xB1B0AFBA.
///
/// `None` when the directory does not fit.
fn unbalanced(font: &[u8]) -> Option<Vec<String>> {
    let mut wrong = Vec::new();
    let mut head = false;
    for index in 0..field(font, 4, 2)? {
        let record = index.checked_mul(16)?.checked_add(12)?;
        let tag = font.get(record..record.checked_add(4)?)?;
        let recorded = u32::try_from(field(font, record.checked_add(4)?, 4)?).ok()?;
        let offset = field(font, record.checked_add(8)?, 4)?;
        let length = field(font, record.checked_add(12)?, 4)?;
        let mut data = font.get(offset..offset.checked_add(length)?)?.to_vec();
        if tag == b"head" {
            head = true;
            data.get_mut(8..12)?.fill(0);
        }
        if sum(&data) != recorded {
            wrong.push(String::from_utf8_lossy(tag).into_owned());
        }
    }
    if !head || sum(font) != WHOLE {
        wrong.push(String::from("whole"));
    }
    Some(wrong)
}
