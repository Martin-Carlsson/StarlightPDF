//! The cases of a save that shrinks the file: its size, the layout of its objects, and what a build without
//! rendering gives; and what an incremental save appends.

use starlightpdf::ErrorCode;
use starlightpdf::document::{Document, Optimization, SaveOptions};
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf::progress::Progress;
use starlightpdf::security::Cipher;

use crate::decode::inflate;
use crate::{
    After, Failure, Object, digest, entry, failed, filter, parse_object, save_bytes, tokens,
};

/// The expected value of a save no larger than one with the same options but `color_space`.
const PLAIN: &str = "no-larger-than-plain";

/// White-space bytes (ISO 32000-2:2020, 7.2.3).
const WHITE: &[u8] = b"\0\t\n\x0C\r ";

/// One object written at the top level of a file: its value, and a stream's stored data.
struct Top {
    /// The stream's data, if a stream.
    data: Option<Vec<u8>>,
    /// The dictionary or other value.
    value: Object,
}

/// `table` or `stream`: what the cross-reference section `startxref` names is (ISO 32000-2:2020, 7.5.4, 7.5.5, 7.5.8).
///
/// # Errors
///
/// A case failure if `startxref` names no cross-reference section the runner can read.
fn cross_reference(saved: &[u8]) -> Result<&'static str, Failure> {
    let bad = || Failure::Case(String::from("no cross-reference section at startxref"));
    let offset = startxref(saved).ok_or_else(bad)?;
    let section = saved.get(offset..).ok_or_else(bad)?;
    if section.starts_with(b"xref") {
        return Ok("table");
    }
    let (_, body) = header(saved, offset)
        .filter(|found| found.0 == offset)
        .ok_or_else(bad)?;
    let found = object(saved, body)?.1;
    let kind = entry(found.value, "Type");
    if matches!(kind, Some(Object::Name(name)) if name == "XRef") && found.data.is_some() {
        Ok("stream")
    } else {
        Err(bad())
    }
}

/// The index of `needle` in `haystack` from `from` on.
fn find(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    haystack
        .get(from..)?
        .windows(needle.len())
        .position(|window| window == needle)?
        .checked_add(from)
}

/// Where the next `N G obj` at or after `from` starts, and where its body starts after `obj`
/// (ISO 32000-2:2020, 7.3.10).
fn header(saved: &[u8], from: usize) -> Option<(usize, usize)> {
    let mut search = from;
    loop {
        let at = find(saved, b"obj", search)?;
        search = at.saturating_add(3);
        let after = saved.get(search).copied();
        if after.is_some_and(|byte| !WHITE.contains(&byte) && !b"<[(/".contains(&byte)) {
            continue;
        }
        let before = saved.get(..at).unwrap_or_default();
        let generation = before.trim_ascii_end();
        let number_end = generation
            .iter()
            .rposition(|byte| !byte.is_ascii_digit())
            .map_or(0, |last| last.saturating_add(1));
        if number_end == generation.len() {
            continue;
        }
        let spaced = generation.get(..number_end).unwrap_or_default();
        let number = spaced.trim_ascii_end();
        if number.len() == spaced.len() {
            continue;
        }
        let start = number
            .iter()
            .rposition(|byte| !byte.is_ascii_digit())
            .map_or(0, |last| last.saturating_add(1));
        let lead = start
            .checked_sub(1)
            .and_then(|previous| saved.get(previous));
        if start == number.len() || lead.is_some_and(|byte| !WHITE.contains(byte)) {
            continue;
        }
        return Some((start, search));
    }
}

/// `top=K packed=M xref=table|stream`.
///
/// The objects `saved` holds at its top level, those its object streams hold, inflated by the runner, and the kind of
/// its last cross-reference section (ISO 32000-2:2020, 7.5.7, 7.5.8).
///
/// # Errors
///
/// A case failure for an object, object stream or cross-reference section the runner cannot read.
pub(crate) fn layout(saved: &[u8]) -> Result<String, Failure> {
    let mut objects = Vec::new();
    let mut from = 0_usize;
    while let Some((_, body)) = header(saved, from) {
        let found = object(saved, body)?;
        from = found.0;
        objects.push(found.1);
    }
    let mut packed = 0_usize;
    for top in &objects {
        if matches!(entry(top.value.clone(), "Type"), Some(Object::Name(name)) if name == "ObjStm")
        {
            packed = packed.saturating_add(members(top)?);
        }
    }
    Ok(format!(
        "top={} packed={packed} xref={}",
        objects.len(),
        cross_reference(saved)?
    ))
}

/// The objects the object stream `top` holds: its `N`, once its data, inflated by the runner, starts with `N` pairs of
/// numbers before `First` (ISO 32000-2:2020, 7.5.7).
///
/// # Errors
///
/// A case failure if `top` is not an object stream the runner can read.
fn members(top: &Top) -> Result<usize, Failure> {
    let bad = |why: &str| Failure::Case(format!("an object stream {why}"));
    let whole = |key: &str| match entry(top.value.clone(), key) {
        Some(Object::Other(text)) => text.parse::<usize>().ok(),
        Some(Object::Array(_) | Object::Dictionary(_) | Object::Name(_) | Object::Reference(_))
        | None => None,
    };
    let (Some(count), Some(first)) = (whole("N"), whole("First")) else {
        return Err(bad("without a direct N and First"));
    };
    if entry(top.value.clone(), "DecodeParms").is_some() {
        return Err(bad("with DecodeParms"));
    }
    let stored = top.data.clone().unwrap_or_default();
    let data = match filter(entry(top.value.clone(), "Filter"))?.as_str() {
        "none" => stored,
        "FlateDecode" => inflate(&stored).map_err(bad)?,
        other => return Err(bad(&format!("filtered by {other}"))),
    };
    let head = String::from_utf8_lossy(data.get(..first).ok_or_else(|| bad("shorter than First"))?)
        .into_owned();
    let numbers = tokens(&head);
    if numbers.len() != count.saturating_mul(2)
        || !numbers
            .iter()
            .all(|token| token.bytes().all(|byte| byte.is_ascii_digit()))
    {
        return Err(bad("whose pairs before First are not N"));
    }
    Ok(count)
}

/// Whether `options` need the rendering part: subsetting fonts, or changing images or colours.
pub(crate) fn needs_rendering(options: &SaveOptions) -> bool {
    options.optimizations.contains(&Optimization::SubsetFonts)
        || options.image_resolution.is_some()
        || options.image_quality.is_some()
        || options.color_space.is_some()
}

/// The object whose body starts at `body`, after its `obj`, and where the bytes after its `endobj` start; a stream's data
/// ends where its direct `Length` says (ISO 32000-2:2020, 7.3.8.1, 7.3.10).
///
/// # Errors
///
/// A case failure if the object cannot be parsed or does not end as it should.
fn object(saved: &[u8], body: usize) -> Result<(usize, Top), Failure> {
    let bad = |why: &str| Failure::Case(format!("an object at {body}: {why}"));
    let end = find(saved, b"endobj", body).ok_or_else(|| bad("no endobj"))?;
    let keyword = find(saved, b"stream", body).filter(|&at| at < end);
    let parsed = |until: usize| -> Result<Object, Failure> {
        let syntax =
            String::from_utf8_lossy(saved.get(body..until).unwrap_or_default()).into_owned();
        let words = tokens(&syntax);
        let refs: Vec<&str> = words.iter().map(String::as_str).collect();
        parse_object(&refs)
            .map(|pair| pair.0)
            .ok_or_else(|| bad("cannot parse it"))
    };
    let Some(at) = keyword else {
        let value = parsed(end)?;
        return Ok((end.saturating_add(6), Top { data: None, value }));
    };
    let value = parsed(at)?;
    let after = at.saturating_add(6);
    let start = match saved.get(after..after.saturating_add(2)) {
        Some(b"\r\n") => after.saturating_add(2),
        Some(&[b'\n', ..]) => after.saturating_add(1),
        Some(_) | None => return Err(bad("no end of line after stream")),
    };
    let length = match entry(value.clone(), "Length") {
        Some(Object::Other(number)) => number.parse::<usize>().ok(),
        Some(Object::Array(_) | Object::Dictionary(_) | Object::Name(_) | Object::Reference(_))
        | None => None,
    }
    .ok_or_else(|| bad("no direct Length"))?;
    let stop = start.saturating_add(length);
    let data = saved
        .get(start..stop)
        .ok_or_else(|| bad("data past the file"))?;
    let tail = saved.get(stop..).unwrap_or_default();
    let rest = tail
        .iter()
        .position(|byte| !WHITE.contains(byte))
        .and_then(|skip| tail.get(skip..))
        .unwrap_or_default();
    if !rest.starts_with(b"endstream") {
        return Err(bad("no endstream where Length ends"));
    }
    let close = find(saved, b"endobj", stop).ok_or_else(|| bad("no endobj"))?;
    Ok((
        close.saturating_add(6),
        Top {
            data: Some(data.to_vec()),
            value,
        },
    ))
}

/// `no-larger` when a save with `options` writes no more bytes than one with the defaults, else `larger by N`.
///
/// Where `expected` is `no-larger-than-plain`, that when it writes no more than one with `options` but `color_space`,
/// else `larger than plain by N`. Each save's report must count the bytes it wrote; those with `options` let `cancel`
/// progress calls through when given.
///
/// # Errors
///
/// The failure of the first save that fails, or a case failure if a report miscounts the bytes written.
pub(crate) fn size(
    document: &Document,
    options: &SaveOptions,
    cancel: Option<u64>,
    expected: &str,
) -> Result<String, Failure> {
    let written = |given: &SaveOptions, stop: Option<u64>| -> Result<u64, Failure> {
        let sink = Sink::in_memory(&MemorySinkOptions::default())?;
        let counted = stop.map(After::onward);
        let progress = counted.as_ref().map(|after| -> &dyn Progress { after });
        let report = document.save(&sink, progress, given)?;
        let saved = sink.take_bytes()?;
        digest(document, given, &saved)?;
        let bytes = u64::try_from(saved.len()).unwrap_or(u64::MAX);
        if bytes == report.length {
            Ok(bytes)
        } else {
            Err(Failure::Case(format!(
                "a report of {} bytes for {bytes} written",
                report.length
            )))
        }
    };
    let shrunk = written(options, cancel)?;
    if expected == PLAIN {
        let mut plain = options.clone();
        plain.color_space = None;
        let other = written(&plain, cancel)?;
        return Ok(match shrunk.checked_sub(other) {
            Some(more) if more > 0 => format!("larger than plain by {more}"),
            Some(_) | None => String::from(PLAIN),
        });
    }
    let plain = written(&SaveOptions::default(), None)?;
    Ok(match shrunk.checked_sub(plain) {
        Some(more) if more > 0 => format!("larger by {more}"),
        Some(_) | None => String::from("no-larger"),
    })
}

/// The offset the last `startxref` of `bytes` gives (ISO 32000-2:2020, 7.5.5).
fn startxref(bytes: &[u8]) -> Option<usize> {
    let at = bytes
        .windows(9)
        .rposition(|window| window == b"startxref")?;
    let digits: String = bytes
        .get(at.saturating_add(9)..)?
        .iter()
        .skip_while(|byte| WHITE.contains(byte))
        .take_while(|byte| byte.is_ascii_digit())
        .map(|&byte| char::from(byte))
        .collect();
    digits.parse().ok()
}

/// The numbers of the free entries of the cross-reference stream `top`: its rows of type 0, by `W` and `Index`, its
/// data inflated by the runner (ISO 32000-2:2020, 7.5.8.2, 7.5.8.3).
///
/// # Errors
///
/// A case failure if `top` is not a cross-reference stream the runner can read.
fn stream_free(top: &Top) -> Result<Vec<u64>, Failure> {
    let bad = |why: &str| Failure::Case(format!("a cross-reference stream {why}"));
    let whole = |value: &Object| match *value {
        Object::Other(ref text) => text.parse::<u64>().ok(),
        Object::Array(_) | Object::Dictionary(_) | Object::Name(_) | Object::Reference(_) => None,
    };
    let list = |key: &str| match entry(top.value.clone(), key) {
        Some(Object::Array(items)) => items.iter().map(whole).collect::<Option<Vec<u64>>>(),
        Some(Object::Dictionary(_) | Object::Name(_) | Object::Other(_) | Object::Reference(_))
        | None => None,
    };
    if !matches!(entry(top.value.clone(), "Type"), Some(Object::Name(name)) if name == "XRef") {
        return Err(bad("not of Type XRef"));
    }
    let widths: Vec<usize> = list("W")
        .filter(|found| found.len() == 3)
        .and_then(|found| {
            found
                .into_iter()
                .map(|width| usize::try_from(width).ok())
                .collect()
        })
        .ok_or_else(|| bad("without a direct W of three integers"))?;
    let index = if entry(top.value.clone(), "Index").is_some() {
        list("Index").filter(|found| found.len().is_multiple_of(2))
    } else {
        entry(top.value.clone(), "Size")
            .as_ref()
            .and_then(whole)
            .map(|size| vec![0, size])
    }
    .ok_or_else(|| bad("without a direct Index or Size"))?;
    if entry(top.value.clone(), "DecodeParms").is_some() {
        return Err(bad("with DecodeParms"));
    }
    let stored = top.data.clone().unwrap_or_default();
    let data = match filter(entry(top.value.clone(), "Filter"))?.as_str() {
        "none" => stored,
        "FlateDecode" => inflate(&stored).map_err(bad)?,
        other => return Err(bad(&format!("filtered by {other}"))),
    };
    let stride = widths
        .iter()
        .try_fold(0_usize, |sum, &each| sum.checked_add(each))
        .filter(|&sum| sum > 0)
        .ok_or_else(|| bad("with a bad W"))?;
    let kind = widths.first().copied().unwrap_or_default();
    let mut rows = data.chunks_exact(stride);
    let mut free = Vec::new();
    for &[first, count] in index.as_chunks::<2>().0 {
        let end = first
            .checked_add(count)
            .ok_or_else(|| bad("with a bad Index"))?;
        for number in first..end {
            let row = rows.next().ok_or_else(|| bad("shorter than its Index"))?;
            // Type 1 when W gives the type no bytes.
            if kind > 0
                && row
                    .get(..kind)
                    .is_some_and(|field| field.iter().all(|&byte| byte == 0))
            {
                free.push(number);
            }
        }
    }
    Ok(free)
}

/// The trailer of the cross-reference table at `offset` of `saved` and the numbers of its `f` entries
/// (ISO 32000-2:2020, 7.5.4, 7.5.5); `None` if the runner cannot read it.
fn table_free(saved: &[u8], offset: usize) -> Option<(Object, Vec<u64>)> {
    let start = offset.checked_add(4)?;
    let at = find(saved, b"trailer", start)?;
    let rows = tokens(&String::from_utf8_lossy(saved.get(start..at)?));
    let mut rest = rows.as_slice();
    let mut free = Vec::new();
    while let [ref head, ref size, ref tail @ ..] = *rest {
        let first: u64 = head.parse().ok()?;
        let count: usize = size.parse().ok()?;
        let entries = tail.get(..count.checked_mul(3)?)?;
        for (number, row) in (first..).zip(entries.as_chunks::<3>().0) {
            let [_, _, ref kind] = *row;
            match kind.as_str() {
                "f" => free.push(number),
                "n" => {}
                _ => return None,
            }
        }
        rest = tail.get(entries.len()..)?;
    }
    if !rest.is_empty() {
        return None;
    }
    let words = tokens(&String::from_utf8_lossy(saved.get(at.checked_add(7)?..)?));
    let refs: Vec<&str> = words.iter().map(String::as_str).collect();
    Some((parse_object(&refs)?.0, free))
}

/// `same` when `saved` is `source`; `rewritten` when it does not start with `source`; else
/// `appended xref=table|stream prev=ok|wrong free=N+...|none`.
///
/// The kind of the section the last `startxref` of `saved` names, whether its trailer's `Prev` is the last `startxref`
/// of `source`, and the numbers but 0 of its free entries, ascending (ISO 32000-2:2020, 7.5.4, 7.5.6, 7.5.8).
///
/// # Errors
///
/// A case failure if the runner cannot read the section.
pub(crate) fn update(source: &[u8], saved: &[u8]) -> Result<String, Failure> {
    if saved == source {
        return Ok(String::from("same"));
    }
    if !saved.starts_with(source) {
        return Ok(String::from("rewritten"));
    }
    let bad = |why: &str| Failure::Case(format!("the update's cross-reference section: {why}"));
    let before = startxref(source).ok_or_else(|| bad("the source has no startxref"))?;
    let offset = startxref(saved).ok_or_else(|| bad("no startxref"))?;
    let (kind, trailer, mut free) = if saved
        .get(offset..)
        .is_some_and(|section| section.starts_with(b"xref"))
    {
        let (trailer, free) =
            table_free(saved, offset).ok_or_else(|| bad("a table the runner cannot read"))?;
        ("table", trailer, free)
    } else {
        let (_, body) = header(saved, offset)
            .filter(|found| found.0 == offset)
            .ok_or_else(|| bad("no object at startxref"))?;
        let found = object(saved, body)?.1;
        let free = stream_free(&found)?;
        ("stream", found.value, free)
    };
    let prev = match entry(trailer, "Prev") {
        Some(Object::Other(text)) if text.parse::<usize>().ok() == Some(before) => "ok",
        Some(
            Object::Array(_)
            | Object::Dictionary(_)
            | Object::Name(_)
            | Object::Other(_)
            | Object::Reference(_),
        )
        | None => "wrong",
    };
    free.retain(|&number| number != 0);
    free.sort_unstable();
    free.dedup();
    let listed = if free.is_empty() {
        String::from("none")
    } else {
        free.iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join("+")
    };
    Ok(format!("appended xref={kind} prev={prev} free={listed}"))
}

/// A save with `options`, which need rendering, in a build without it: `expected` when it fails `CapabilityMissing` and
/// leaves `document` as before, the code when it fails otherwise.
///
/// # Errors
///
/// The failure of a plain save, or a case failure if the save succeeds or fails `CapabilityMissing` with the document changed.
pub(crate) fn without_rendering(
    document: &Document,
    options: &SaveOptions,
    expected: &str,
) -> Result<String, Failure> {
    // One that no signature or encryption of the source stops, as neither comes before `CapabilityMissing`.
    let mut plain = SaveOptions::default();
    plain.break_signatures = true;
    plain.cipher = Some(Cipher::Unencrypted);
    let before = save_bytes(document, &plain, None)?;
    match save_bytes(document, options, None) {
        Ok(_) => Err(Failure::Case(String::from("saved without rendering"))),
        Err(error) if error.code() == ErrorCode::CapabilityMissing => {
            if save_bytes(document, &plain, None)? == before {
                Ok(String::from(expected))
            } else {
                Err(Failure::Case(String::from(
                    "CapabilityMissing with the document changed",
                )))
            }
        }
        Err(error) => Ok(failed(&error, expected)),
    }
}
