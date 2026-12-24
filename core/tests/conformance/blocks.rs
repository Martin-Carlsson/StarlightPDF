//! The blocks cases: each block of a page as `TEXT X Y WIDTH HEIGHT`, `;`-separated, or `none`.

use starlightpdf::PdfError;
use starlightpdf::document::{Document, PageOptions};
use starlightpdf::extract::{Block, BlockUnit, BlocksOptions};

use crate::{
    Failure, IMPOSED, OPEN, combine, failed, has, integer, open, parse, render, round, sheets,
    source,
};

/// Each block of page `index` of `document` with `options`, as [`shown`] gives it, `;`-separated, or `none`.
///
/// # Errors
///
/// The failure of the first call that fails.
pub(crate) fn blocks(
    document: &Document,
    index: u32,
    options: BlocksOptions,
) -> Result<String, PdfError> {
    let mut at = PageOptions::default();
    at.index = index;
    let found = document.page(&at)?.blocks(&options)?;
    let mut all = Vec::new();
    while let Some(block) = found.next()? {
        all.push(shown(&block));
    }
    Ok(if all.is_empty() {
        String::from("none")
    } else {
        all.join(";")
    })
}

/// The blocks of page `index=` of the file at `relative` in `unit=`, with `imposed` of its [`sheets`].
///
/// Without rendering a `Character` case passes on `CapabilityMissing`.
///
/// # Errors
///
/// For bad arguments, an unreadable file or a case failure, or, without rendering, a `Character` case failing before
/// the blocks or otherwise than `CapabilityMissing`; a library error is returned as its code.
pub(crate) fn call(
    operation: &str,
    file: bool,
    relative: &str,
    args: &[&str],
    expected: &str,
) -> Result<String, String> {
    let (mut page, mut named, mut others) = (None, None, Vec::new());
    for &arg in args {
        let bad = || format!("{operation}: bad argument '{arg}'");
        match arg.split_once('=') {
            Some(("index", text)) if page.is_none() => {
                page = Some(integer::<u32>(text).ok_or_else(bad)?);
            }
            Some(("unit", text)) if named.is_none() => {
                named = Some(text.parse::<BlockUnit>().map_err(|_error| bad())?);
            }
            _ => others.push(arg),
        }
    }
    let (Some(index), Some(unit)) = (page, named) else {
        return Err(format!("{operation} needs index= and unit="));
    };
    let case = parse(operation, &[OPEN.as_slice(), &IMPOSED].concat(), &others)?;
    combine(operation, "blocks", &case)?;
    // By name, so that this compiles before `BlockUnit::Character` exists.
    let rendered = unit.name() == "Character";
    let mut options = BlocksOptions::default();
    options.unit = unit;
    let opened = source(relative, file)?
        .and_then(|found| open(&found, &case))
        .map_err(Failure::Pdf)
        .and_then(|document| {
            if has(&case, "imposed") {
                sheets(&document, &case, None)
            } else {
                Ok(document)
            }
        });
    let document = match opened {
        Ok(document) => document,
        Err(Failure::Case(why)) => return Err(format!("{operation}: {why}")),
        Err(Failure::Pdf(error)) if cfg!(feature = "rendering") || !rendered => {
            return Ok(failed(&error, expected));
        }
        Err(Failure::Pdf(error)) => {
            return Err(format!(
                "{operation}: {} before the blocks",
                error.code().name()
            ));
        }
    };
    let listed = blocks(&document, index, options);
    if !cfg!(feature = "rendering") && rendered {
        return render::without_rendering(operation, listed.err(), expected);
    }
    Ok(listed.unwrap_or_else(|error| failed(&error, expected)))
}

/// `block` as `TEXT X Y WIDTH HEIGHT`: its code points as `U+XXXX` joined by `+`, each number rounded to 4 fraction
/// digits, then ` heading=N` unless its heading is 0.
fn shown(block: &Block) -> String {
    let text: Vec<String> = block
        .text
        .chars()
        .map(|character| format!("U+{:04X}", u32::from(character)))
        .collect();
    let heading = if block.heading == 0 {
        String::new()
    } else {
        format!(" heading={}", block.heading)
    };
    format!(
        "{} {} {} {} {}{heading}",
        text.join("+"),
        round(block.x),
        round(block.y),
        round(block.width),
        round(block.height)
    )
}
