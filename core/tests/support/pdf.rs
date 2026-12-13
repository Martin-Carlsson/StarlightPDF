//! PDF files built from objects, sharing no code with the library.

/// A PDF `version` file of `objects`, numbered from 1, the first the catalog, behind a cross-reference table whose
/// entries end in `eol`: `" \n"` or `"\r\n"` (ISO 32000-2:2020, 7.5).
#[must_use]
pub fn file<T>(version: &str, eol: &str, objects: &[T]) -> Vec<u8>
where
    T: AsRef<[u8]>,
{
    laid(version, eol, objects).0
}

/// [`file()`] and the offsets of its objects, then of its table.
#[must_use]
pub fn laid<T>(version: &str, eol: &str, objects: &[T]) -> (Vec<u8>, Vec<usize>)
where
    T: AsRef<[u8]>,
{
    let mut file = format!("%PDF-{version}\n").into_bytes();
    let mut offsets = Vec::new();
    for (number, object) in (1_usize..).zip(objects) {
        offsets.push(file.len());
        file.extend_from_slice(format!("{number} 0 obj\n").as_bytes());
        file.extend_from_slice(object.as_ref());
        file.extend_from_slice(b"\nendobj\n");
    }
    let table = file.len();
    let size = objects.len().saturating_add(1);
    file.extend_from_slice(format!("xref\n0 {size}\n0000000000 65535 f{eol}").as_bytes());
    for offset in &offsets {
        file.extend_from_slice(format!("{offset:010} 00000 n{eol}").as_bytes());
    }
    file.extend_from_slice(
        format!("trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{table}\n%%EOF\n").as_bytes(),
    );
    offsets.push(table);
    (file, offsets)
}

/// A stream object of `data` with `entries` beside its Length (ISO 32000-2:2020, 7.3.8).
#[must_use]
pub fn stream(entries: &str, data: &[u8]) -> Vec<u8> {
    [
        format!("<< {entries} /Length {} >>\nstream\n", data.len()).as_bytes(),
        data,
        b"\nendstream",
    ]
    .concat()
}
