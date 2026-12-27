//! Published test vectors.

use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use std::fs;

use super::{Paragraph, order};
use crate::store::Store;
use crate::{PdfError, Version};

/// The test file, read as run: it is too large to include.
const FILE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../tests/unicode/BidiCharacterTest.txt"
);

/// The failures reported.
const REPORTED: usize = 5;

/// A data line's fields, as the file's header lists them.
struct Case {
    /// Field 1: the paragraph level given, `None` for 2, by P2 and P3.
    given: Option<u8>,
    /// Fields 2 to 4.
    shown: Shown,
    /// Field 0.
    text: Vec<char>,
}

/// How a paragraph of one line is shown.
#[derive(Debug, Eq, PartialEq)]
struct Shown {
    /// The paragraph's level.
    level: u8,
    /// Each character's level after L1, `None` where X9 removes it.
    levels: Vec<Option<u8>>,
    /// The places of the characters not removed, from left to right.
    order: Vec<usize>,
}

/// UAX #9, 4.2: every case of `BidiCharacterTest.txt` 16.0.0.
///
/// # Panics
///
/// If the file cannot be read or has no case, or a case is malformed or shown otherwise.
#[test]
fn bidi_character_test() {
    let file = fs::read_to_string(FILE).unwrap_or_default();
    let mut cases = 0_usize;
    let mut failed = 0_usize;
    let mut failures = Vec::new();
    for (line, number) in file.lines().zip(1_usize..) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        cases = cases.saturating_add(1);
        let failure = match parse(line) {
            Some(case) => {
                let got = shown(&case.text, case.given);
                if got == case.shown {
                    continue;
                }
                format!("line {number}: {got:?}, not {:?}", case.shown)
            }
            None => format!("line {number}: malformed"),
        };
        failed = failed.saturating_add(1);
        if failures.len() < REPORTED {
            failures.push(failure);
        }
    }
    assert!(cases > 0, "{FILE}: no case");
    assert!(
        failed == 0,
        "{failed} of {cases} cases failed, the first:\n{}",
        failures.join("\n")
    );
}

/// The case of a data line; `None` if malformed.
fn parse(line: &str) -> Option<Case> {
    let mut fields = line.split(';');
    let text = fields
        .next()?
        .split_whitespace()
        .map(|code| u32::from_str_radix(code, 16).ok().and_then(char::from_u32))
        .collect::<Option<_>>()?;
    let given = match fields.next()? {
        "0" => Some(0),
        "1" => Some(1),
        "2" => None,
        _ => return None,
    };
    let level = fields.next()?.parse().ok()?;
    let levels = fields
        .next()?
        .split_whitespace()
        .map(|field| match field {
            "x" => Some(None),
            _ => field.parse().ok().map(Some),
        })
        .collect::<Option<_>>()?;
    let order = fields
        .next()?
        .split_whitespace()
        .map(|place| place.parse().ok())
        .collect::<Option<_>>()?;
    fields.next().is_none().then_some(Case {
        given,
        shown: Shown {
            level,
            levels,
            order,
        },
        text,
    })
}

/// How the module shows `text`, a paragraph of one line; at level 255, which no case has, where it fails.
fn shown(text: &[char], given: Option<u8>) -> Shown {
    let resolve = || {
        let version = Version { major: 2, minor: 0 };
        let store = Arc::new(Store::create(None, version, BTreeMap::new())?);
        let objects = store.objects("bidi_character_test");
        let mut held = store.hold(0, objects.operation())?;
        let Paragraph { level, mut levels } = Paragraph::new(objects, &mut held, text, given)?;
        let places = order(objects, &mut held, text, &mut levels, level)?;
        Ok::<_, PdfError>(Shown {
            level,
            levels,
            order: places,
        })
    };
    resolve().unwrap_or(Shown {
        level: u8::MAX,
        levels: Vec::new(),
        order: Vec::new(),
    })
}
