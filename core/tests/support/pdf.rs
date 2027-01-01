//! PDF files built from objects, sharing no code with the library.

/// A PDF `version` file of `objects`, numbered from 1, the first the catalog, behind a cross-reference table whose
/// entries end in `eol`: `" \n"` or `"\r\n"` (ISO 32000-2:2020, 7.5).
#[must_use = "it has no effect but its result"]
pub fn file<T>(version: &str, eol: &str, objects: &[T]) -> Vec<u8>
where
    T: AsRef<[u8]>,
{
    laid(version, eol, objects).0
}

/// [`file()`] and the offsets of its objects, then of its table.
#[must_use = "it has no effect but its result"]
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

/// A PDF 1.7 file of `objects`, numbered from 1, the first the catalog, then of `members`, all in one
/// object stream, each `apart` bytes after the last (ISO 32000-2:2020, 7.5.7, 7.5.8).
#[must_use = "it has no effect but its result"]
pub fn packed(objects: &[String], members: &[String], apart: usize) -> Vec<u8> {
    let first = objects.len().saturating_add(1);
    let holder = objects
        .len()
        .saturating_add(members.len())
        .saturating_add(1);
    let table = holder.saturating_add(1);
    let pairs: Vec<_> = (first..holder)
        .zip(0_usize..)
        .map(|(number, at)| format!("{number:010} {:010} ", at.saturating_mul(apart)))
        .collect();
    let bodies: Vec<_> = members
        .iter()
        .map(|member| format!("{member:apart$}"))
        .collect();
    let (index, data) = (pairs.concat(), bodies.concat());
    let held = stream(
        &format!("/Type /ObjStm /N {} /First {}", members.len(), index.len()),
        format!("{index}{data}").as_bytes(),
    );
    let mut file = b"%PDF-1.7\n".to_vec();
    let mut add = |number: usize, body: &[u8]| {
        let offset = file.len();
        file.extend_from_slice(format!("{number} 0 obj\n").as_bytes());
        file.extend_from_slice(body);
        file.extend_from_slice(b"\nendobj\n");
        offset
    };
    // Each a type, an offset or object stream, and a generation or index, in hexadecimal.
    let mut rows = vec![String::from("0000000000FFFF")];
    for (number, object) in (1_usize..).zip(objects) {
        rows.push(format!("01{:08X}0000", add(number, object.as_bytes())));
    }
    rows.extend((0..members.len()).map(|at| format!("02{holder:08X}{at:04X}")));
    rows.push(format!("01{:08X}0000", add(holder, &held)));
    let size = table.saturating_add(1);
    // Its own entry, free, as nothing refers to it.
    rows.push(String::from("0000000000FFFF"));
    let entries =
        format!("/Type /XRef /Size {size} /W [1 4 2] /Root 1 0 R /Filter /ASCIIHexDecode");
    let start = add(
        table,
        &stream(&entries, format!("{}>", rows.concat()).as_bytes()),
    );
    file.extend_from_slice(format!("startxref\n{start}\n%%EOF\n").as_bytes());
    file
}

/// A stream object of `data` with `entries` beside its Length (ISO 32000-2:2020, 7.3.8).
#[must_use = "it has no effect but its result"]
pub fn stream(entries: &str, data: &[u8]) -> Vec<u8> {
    [
        format!("<< {entries} /Length {} >>\nstream\n", data.len()).as_bytes(),
        data,
        b"\nendstream",
    ]
    .concat()
}
