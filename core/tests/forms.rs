//! Form fields read and filled.

use core::error::Error;
use std::path::PathBuf;

use starlightpdf::document::{Document, OpenOptions};
use starlightpdf::forms::SetValueOptions;
use starlightpdf::input::{FileSourceOptions, Source};

/// Files of checkboxes and radio groups, and how many choices they have.
const FILES: [(&str, u32); 2] = [("buttons.pdf", 5), ("on-states.pdf", 3)];

/// Each choice of a checkbox or radio group sets it and reads back as its value
/// (ISO 32000-2:2020, 12.7.5.2.3, 12.7.5.2.4).
///
/// # Errors
///
/// If a call fails, a value read back differs, or a file has another number of choices.
#[test]
fn each_choice_sets_a_checkbox_or_radio_group() -> Result<(), Box<dyn Error>> {
    for (name, count) in FILES {
        let mut source = FileSourceOptions::default();
        source.file = [env!("CARGO_MANIFEST_DIR"), "../tests/corpus/forms", name]
            .iter()
            .collect::<PathBuf>();
        let document = Document::open(&Source::from_file(&source)?, None, &OpenOptions::default())?;
        let fields = document.fields()?;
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
