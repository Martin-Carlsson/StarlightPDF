//! Published test vectors.

use super::prepared;

/// RFC 4013, 3: the `SASLprep` examples; a prohibited character or bidirectional string has none.
#[test]
fn saslprep_rfc_4013() {
    for (password, expected) in [
        ("I\u{AD}X", Some("IX")),
        ("user", Some("user")),
        ("USER", Some("USER")),
        ("\u{AA}", Some("a")),
        ("\u{2168}", Some("IX")),
        ("\u{7}", None),
        ("\u{627}1", None),
    ] {
        assert_eq!(
            prepared(password),
            expected.map(|text| text.as_bytes().to_vec()),
            "{password:?}"
        );
    }
}
