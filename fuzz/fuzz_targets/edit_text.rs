//! Edits the text in a box of the first page and saves by rewrite and incrementally. The input's first line is the
//! box's x, y, width and height, then any of `font=`, `font_size=`, `color=` and `fallback=`, a comma list, separated
//! by spaces; its second `=` and the text, `\n` breaking a line, else the text is unset. The rest is the whole file if
//! it starts `%PDF-`, opened with the empty password or `user`, else the content of a page, a form feed starting its
//! next stream. The document has the font `SLFox-Regular` added where an option names it. A failed edit must change
//! nothing; after another, each save must read strictly unless the unedited file's does not.

#![no_main]

extern crate alloc;

mod edited;
mod file;
mod opened;
mod policy;

use edited::{NAME, add, line, pages, read_saved, save, state};
use opened::opened;
use starlightpdf::document::{PageOptions, SaveMode};
use starlightpdf::drawing::EditTextOptions;

/// The options of `header`, the box then the others, and of the line `text`.
fn options(header: &str, text: &str) -> EditTextOptions {
    let mut options = EditTextOptions::default();
    let mut words = header.split(' ');
    for side in [
        &mut options.x,
        &mut options.y,
        &mut options.width,
        &mut options.height,
    ] {
        *side = words
            .next()
            .and_then(|word| word.parse().ok())
            .unwrap_or_default();
    }
    for (key, value) in words.filter_map(|word| word.split_once('=')) {
        match key {
            "color" => options.color = Some(String::from(value)),
            "fallback" => options.fallback = value.split(',').map(String::from).collect(),
            "font" => options.font = Some(String::from(value)),
            "font_size" => options.font_size = value.parse().ok(),
            _ => {}
        }
    }
    options.text = text.strip_prefix('=').map(|line| line.replace("\\n", "\n"));
    options
}

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let (header, rest) = line(data);
    let (text, content) = line(rest);
    let options = options(&header, &text);
    let built = if content.starts_with(b"%PDF-") {
        content.to_vec()
    } else {
        pages(content, 1)
    };
    let Some((document, password)) = opened(&built, false) else {
        return;
    };
    let mut named = options.font.iter().chain(&options.fallback);
    if named.any(|name| name == NAME) && add(&document).is_err() {
        return;
    }
    let Ok(page) = document.page(&PageOptions::default()) else {
        return;
    };
    // A save may find damage, which the next then leaves out.
    drop(save(&document, SaveMode::Rewrite));
    let before = state(&document);
    if let Err(error) = page.edit_text(&options) {
        assert!(
            state(&document) == before,
            "a failed edit changed the document: {error}"
        );
        return;
    }
    read_saved(&built, &document, password, 1);
});
