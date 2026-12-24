//! Form fields read and filled.

extern crate alloc;

use alloc::sync::Arc;
use core::error::Error;
use core::sync::atomic::{AtomicUsize, Ordering};
use std::fs;
use std::io;
use std::path::PathBuf;

use starlightpdf::ErrorCode;
use starlightpdf::document::{Document, OpenOptions};
use starlightpdf::forms::{Field, SetValueOptions};
use starlightpdf::input::{FileSourceOptions, ReadAt, ReadAtSourceOptions, Source};

/// Files of checkboxes and radio groups, and how many choices they have.
const FILES: [(&str, u32); 2] = [("buttons.pdf", 5), ("on-states.pdf", 3)];

/// A file's bytes, summing the bytes served.
struct Counting {
    /// The file.
    bytes: Vec<u8>,
    /// Bytes served.
    served: AtomicUsize,
}

impl ReadAt for Counting {
    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> io::Result<usize> {
        let start = usize::try_from(offset).unwrap_or(usize::MAX);
        let rest = self.bytes.get(start..).unwrap_or_default();
        let count = rest.len().min(buffer.len());
        for (to, from) in buffer.iter_mut().zip(rest) {
            *to = *from;
        }
        let _all = self.served.fetch_add(count, Ordering::Relaxed);
        Ok(count)
    }

    fn size(&self) -> io::Result<u64> {
        u64::try_from(self.bytes.len()).map_err(io::Error::other)
    }
}

/// A radio group that lists its one widget 20,000 times has each of its 20,000 states once
/// (ISO 32000-2:2020, 12.7.5.2.4).
///
/// # Errors
///
/// If a call fails or the choices are others.
#[test]
fn a_widget_listed_often_gives_each_state_once() -> Result<(), Box<dyn Error>> {
    let document = opened("many-states.pdf")?;
    let field = document.fields()?.next()?.ok_or("no field")?;
    let found = field.info()?.choices;
    if !found
        .iter()
        .cloned()
        .eq((0..20_000_u32).map(|state| state.to_string()))
    {
        return Err(format!("{} choices, not 0 to 19999", found.len()).into());
    }
    Ok(())
}

/// Each choice of a checkbox or radio group sets it and reads back as its value
/// (ISO 32000-2:2020, 12.7.5.2.3, 12.7.5.2.4).
///
/// # Errors
///
/// If a call fails, a value read back differs, or a file has another number of choices.
#[test]
fn each_choice_sets_a_checkbox_or_radio_group() -> Result<(), Box<dyn Error>> {
    for (name, count) in FILES {
        let fields = opened(name)?.fields()?;
        let mut found = 0_u32;
        while let Some(field) = fields.next()? {
            let info = field.info()?;
            for choice in info.choices {
                let mut options = SetValueOptions::default();
                options.value.clone_from(&choice);
                field.set_value(&options)?;
                let value = field.info()?.value;
                if value != choice {
                    return Err(format!("{name}: {} set to {choice} is {value}", info.name).into());
                }
                found = found.saturating_add(1);
            }
        }
        if found != count {
            return Err(format!("{name}: {found} choices, not {count}").into());
        }
    }
    Ok(())
}

/// Checkboxes that share a normal appearance dictionary and dropdowns that share an `Opt` read it once.
///
/// There are 1,000 of each, all with its 5,000 entries as choices (ISO 32000-2:2020, 12.5.5,
/// 12.7.5.4).
///
/// # Errors
///
/// If a call fails, a field's choices are others, too much is read or a value set reads otherwise.
#[test]
fn fields_that_share_a_list_read_it_once() -> Result<(), Box<dyn Error>> {
    let fields = read_all("shared-lists.pdf", |choices| {
        choices.len() == 5000
            && choices
                .iter()
                .zip(0_u32..)
                .all(|(choice, at)| *choice == at.to_string())
    })?;
    let field = fields.first().ok_or("no field")?;
    let mut options = SetValueOptions::default();
    options.value = String::from("4999");
    field.set_value(&options)?;
    let info = field.info()?;
    if info.value != options.value || info.choices.len() != 5000 {
        return Err(format!("set to {}, {} choices", info.value, info.choices.len()).into());
    }
    Ok(())
}

/// Checkboxes under an `XFA` read it once.
///
/// There are 2,000 and it has 40,000 items; none has choices or takes a value (ISO 32000-2:2020,
/// 12.7.9).
///
/// # Errors
///
/// If a call fails, a field has choices, too much is read or a value is set.
#[test]
fn fields_under_xfa_read_it_once() -> Result<(), Box<dyn Error>> {
    let fields = read_all("shared-xfa.pdf", <[String]>::is_empty)?;
    let mut options = SetValueOptions::default();
    options.value = String::from("Yes");
    let refused = fields.first().ok_or("no field")?.set_value(&options);
    if refused.as_ref().err().map(starlightpdf::PdfError::code) != Some(ErrorCode::Unsupported) {
        return Err(format!("set gives {refused:?}").into());
    }
    Ok(())
}

/// The corpus file `name` of forms, opened.
///
/// # Errors
///
/// If it cannot be.
fn opened(name: &str) -> Result<Document, Box<dyn Error>> {
    let mut source = FileSourceOptions::default();
    source.file = path(name);
    Ok(Document::open(
        &Source::from_file(&source)?,
        None,
        &OpenOptions::default(),
    )?)
}

/// The path of the corpus file `name` of forms.
fn path(name: &str) -> PathBuf {
    [env!("CARGO_MANIFEST_DIR"), "../tests/corpus/forms", name]
        .iter()
        .collect()
}

/// The fields of the corpus file `name` of forms, each one's info read and its choices as
/// `expected` says.
///
/// # Errors
///
/// If a call fails, choices are not as expected or over 64 times the file is read.
fn read_all(
    name: &str,
    expected: impl Fn(&[String]) -> bool,
) -> Result<Vec<Field>, Box<dyn Error>> {
    let counting = Arc::new(Counting {
        bytes: fs::read(path(name))?,
        served: AtomicUsize::new(0),
    });
    let read_at: Arc<dyn ReadAt> = Arc::<Counting>::clone(&counting);
    let source = Source::from_read_at(&read_at, &ReadAtSourceOptions::default())?;
    let listed = Document::open(&source, None, &OpenOptions::default())?.fields()?;
    let mut fields = Vec::new();
    while let Some(field) = listed.next()? {
        let info = field.info()?;
        if !expected(&info.choices) {
            return Err(format!("{}: {} choices", info.name, info.choices.len()).into());
        }
        fields.push(field);
    }
    let served = counting.served.load(Ordering::Relaxed);
    if served > counting.bytes.len().saturating_mul(64) {
        return Err(format!("{served} bytes read").into());
    }
    Ok(fields)
}
