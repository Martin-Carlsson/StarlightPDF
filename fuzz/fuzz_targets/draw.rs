//! Draws input on a new page and saves the document: path data, clip, fill, stroke and options, split at `|`.
//! Options, words: `EvenOdd` or none, then opacity, stroke width and dash lengths, each default where not given.

#![no_main]

mod policy;

use starlightpdf::arrange::InsertBlankPageOptions;
use starlightpdf::document::{CreateOptions, Document, SaveOptions};
use starlightpdf::drawing::{DrawPathOptions, FillRule};
use starlightpdf::limits::ResourcePolicy;
use starlightpdf::output::{MemorySinkOptions, Sink};

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let text = String::from_utf8_lossy(data);
    let mut fields = text.split('|').map(String::from);
    let mut field = || fields.next().unwrap_or_default();
    let mut draw = DrawPathOptions::default();
    draw.path = field();
    draw.clip = field();
    draw.fill = field();
    draw.stroke = field();
    let options = field();
    if options.starts_with("EvenOdd") {
        draw.fill_rule = FillRule::EvenOdd;
    }
    let mut numbers = options
        .split_ascii_whitespace()
        .filter_map(|word| word.parse().ok());
    draw.opacity = numbers.next();
    draw.stroke_width = numbers.next();
    draw.dash = numbers.collect();
    let limits = policy::limits();
    drop(ResourcePolicy::new(&limits).and_then(|policy| {
        let document = Document::create(Some(&policy), &CreateOptions::default())?;
        document
            .insert_blank_page(&InsertBlankPageOptions::default())?
            .draw_path(None, &draw)?;
        document.save(
            &Sink::in_memory(&MemorySinkOptions::default())?,
            None,
            &SaveOptions::default(),
        )
    }));
});
