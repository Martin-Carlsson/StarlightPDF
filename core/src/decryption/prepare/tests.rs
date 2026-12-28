//! RFC 3454's tables.

use super::{a_1, b_1, c_1_2, c_2_1, c_2_2, c_3, c_4, c_6, c_7, c_8, c_9};

/// A line for each range of each table: its name, first and last code point, from Python's `stringprep`.
const FILE: &str = include_str!("../../../../tests/corpus/stringprep/tables.txt");

/// The failures reported of a table.
const REPORTED: usize = 5;

/// A table's name and predicate.
type Table = (&'static str, fn(char) -> bool);

/// A line's table and its first and last code point; `None` if malformed.
fn parse(line: &str) -> Option<(&str, char, char)> {
    let mut fields = line.split(' ');
    let table = fields.next()?;
    let mut code = || char::from_u32(u32::from_str_radix(fields.next()?, 16).ok()?);
    Some((table, code()?, code()?))
}

/// RFC 3454, A.1, B.1 and C: each table lists the code points it should, and no other.
///
/// # Panics
///
/// If the file is malformed or lacks a table, or a table lists others.
#[test]
fn rfc_3454_tables() {
    let tables: [Table; 11] = [
        ("A.1", a_1),
        ("B.1", b_1),
        ("C.1.2", c_1_2),
        ("C.2.1", c_2_1),
        ("C.2.2", c_2_2),
        ("C.3", c_3),
        ("C.4", c_4),
        ("C.6", c_6),
        ("C.7", c_7),
        ("C.8", c_8),
        ("C.9", c_9),
    ];
    let lines: Vec<_> = FILE.lines().map(parse).collect();
    for (table, lists) in tables {
        let mut expected = lines
            .iter()
            .flatten()
            .filter(|line| line.0 == table)
            .flat_map(|&(_, first, last)| first..=last)
            .peekable();
        assert!(expected.peek().is_some(), "{table}: no range");
        let wrong: Vec<_> = ('\0'..=char::MAX)
            .filter(|&character| lists(character) != expected.next_if_eq(&character).is_some())
            .take(REPORTED)
            .map(|character| character.escape_unicode().to_string())
            .collect();
        assert!(wrong.is_empty(), "{table}: wrong for {wrong:?}, the first");
    }
    assert!(lines.iter().all(Option::is_some), "a malformed line");
}
