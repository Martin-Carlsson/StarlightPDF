//! The order text is shown in (UAX #9, Unicode 16.0).

#[cfg(test)]
mod tests;

/// The levels of a paragraph.
pub(crate) struct Paragraph {
    /// The paragraph's own.
    pub level: u8,
    /// Each character's before L1; `None` where X9 removes it.
    pub levels: Vec<Option<u8>>,
}

impl Paragraph {
    /// Resolves the levels of `text`, one paragraph, at paragraph level `given` (HL1), else by P2 and P3.
    pub(crate) const fn new(_text: &[char], _given: Option<u8>) -> Self {
        Self {
            level: 0,
            levels: Vec::new(),
        }
    }
}

/// The places in `text`, a line of a paragraph at `level`, from left to right, without those X9 removes (L2);
/// first resets `levels`, its characters', by L1.
pub(crate) const fn order(_text: &[char], _levels: &mut [Option<u8>], _level: u8) -> Vec<usize> {
    Vec::new()
}
