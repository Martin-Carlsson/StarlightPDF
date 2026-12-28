//! Published test vectors.

use std::fs;

use super::nfkc;

/// The test file, read as run: it is too large to include.
const FILE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../tests/unicode/NormalizationTest.txt"
);

/// The code points in the test file that Unicode 17.0 and 18.0 assigned: the first and last of each range.
const NEWER: [(char, char); 26] = [
    ('\u{558}', '\u{558}'),
    ('\u{58B}', '\u{58C}'),
    ('\u{5C8}', '\u{5C9}'),
    ('\u{1ACF}', '\u{1AF0}'),
    ('\u{209D}', '\u{209F}'),
    ('\u{A7F1}', '\u{A7F1}'),
    ('\u{107BB}', '\u{107BF}'),
    ('\u{10ECB}', '\u{10ECF}'),
    ('\u{10EF0}', '\u{10EFB}'),
    ('\u{1B123}', '\u{1B126}'),
    ('\u{1D127}', '\u{1D128}'),
    ('\u{1D250}', '\u{1D252}'),
    ('\u{1D25B}', '\u{1D25C}'),
    ('\u{1D25F}', '\u{1D25F}'),
    ('\u{1D280}', '\u{1D281}'),
    ('\u{1D6A6}', '\u{1D6A6}'),
    ('\u{1DF2B}', '\u{1DF2C}'),
    ('\u{1DF3E}', '\u{1DF3F}'),
    ('\u{1DF50}', '\u{1DF50}'),
    ('\u{1DF57}', '\u{1DF59}'),
    ('\u{1DF95}', '\u{1DF95}'),
    ('\u{1DFCD}', '\u{1DFFF}'),
    ('\u{1E6E3}', '\u{1E6E3}'),
    ('\u{1E6E6}', '\u{1E6E6}'),
    ('\u{1E6EE}', '\u{1E6EF}'),
    ('\u{1E6F5}', '\u{1E6F5}'),
];

/// The failures reported.
const REPORTED: usize = 5;

/// Whether Unicode 16.0 leaves `character`, of the test file, unassigned.
fn newer(character: char) -> bool {
    NEWER
        .iter()
        .any(|&(first, last)| (first..=last).contains(&character))
}

/// UAX #15, conformance: NFKC of each column of a case of `NormalizationTest.txt` 18.0.0 is its
/// column 4, for every case of code points Unicode 16.0 assigns.
///
/// # Panics
///
/// If the file cannot be read or holds other cases, or a case is malformed or normalized otherwise.
#[test]
fn nfkc_normalization_test() {
    let file = fs::read_to_string(FILE).unwrap_or_default();
    let mut cases = 0_usize;
    let mut used = 0_usize;
    let mut failures = Vec::new();
    for (line, number) in file.lines().zip(1_usize..) {
        if line.is_empty() || line.starts_with(['#', '@']) {
            continue;
        }
        cases = cases.saturating_add(1);
        let Some(columns) = parse(line) else {
            failures.push(format!("line {number}: malformed"));
            continue;
        };
        if columns.iter().any(|column| column.contains(newer)) {
            continue;
        }
        used = used.saturating_add(1);
        let [_, _, _, ref expected, _] = columns;
        for (column, place) in columns.iter().zip(1_usize..) {
            let got = nfkc(column);
            if got != *expected {
                failures.push(format!(
                    "line {number}, column {place}: {}, not {}",
                    got.escape_unicode(),
                    expected.escape_unicode()
                ));
            }
        }
    }
    assert_eq!((used, cases), (19_966, 20_171), "{FILE}: cases used, held");
    let first = failures.get(..REPORTED).unwrap_or(&failures).join("\n");
    assert!(
        failures.is_empty(),
        "{} failures, the first:\n{first}",
        failures.len()
    );
}

/// The five columns of a data line; `None` if malformed.
fn parse(line: &str) -> Option<[String; 5]> {
    let columns: Vec<String> = line
        .split(';')
        .take(5)
        .map(|column| {
            column
                .split_whitespace()
                .map(|code| u32::from_str_radix(code, 16).ok().and_then(char::from_u32))
                .collect()
        })
        .collect::<Option<_>>()?;
    columns.try_into().ok()
}
