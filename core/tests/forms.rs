//! Form fields read and filled.

extern crate alloc;

#[path = "support/pdf.rs"]
pub mod pdf;

use alloc::sync::Arc;
use core::error::Error;
use core::sync::atomic::{AtomicUsize, Ordering};
use std::fs;
use std::io;
use std::path::PathBuf;

use starlightpdf::arrange::InsertBlankPageOptions;
use starlightpdf::document::{Document, OpenOptions};
use starlightpdf::forms::{Field, SetValueOptions};
use starlightpdf::input::{
    BytesSourceOptions, FileSourceOptions, ReadAt, ReadAtSourceOptions, Source,
};
use starlightpdf::limits::{ResourcePolicy, ResourcePolicyOptions};
use starlightpdf::{ErrorCode, PdfError};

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

/// Whatever was read before on its listing, reading or setting a field gives what it gives first on a
/// listing of the document opened anew.
///
/// The files are of checkboxes and a radio group that share appearances in one object stream of 4 MB,
/// of fields that share states and options, and of those under an `XFA`; the limits a tight decoded
/// limit and memory budgets from too small to ample (ISO 32000-2:2020, 7.5.7, 12.7.5).
///
/// # Errors
///
/// If a file cannot be made or two answers differ.
#[test]
fn a_field_gives_the_same_whatever_was_read_before() -> Result<(), Box<dyn Error>> {
    let mut decoded = ResourcePolicyOptions::default();
    decoded.decoded_limit = Some(5_000_000);
    let budgets: Vec<_> = (12..24_u32)
        .step_by(2)
        .flat_map(|power| (2..8_u64).map(move |half| half << power))
        .map(|budget| {
            let mut limits = ResourcePolicyOptions::default();
            limits.memory_budget = Some(budget);
            limits
        })
        .collect();
    let mut answered = [0_usize; 2];
    for (bytes, limits) in [
        (packed_buttons(), [decoded].as_slice()),
        (sharing(""), &budgets),
        (sharing("/XFA [(a) 11 0 R]"), &budgets),
    ] {
        for limit in limits {
            let Ok((_, first)) = listed(bytes.clone(), limit) else {
                continue;
            };
            let mut expected = Vec::new();
            for at in 0..first.len() {
                for set in [None, Some("none")] {
                    let (_document, fields) = listed(bytes.clone(), limit)?;
                    let told = answer(fields.get(at).ok_or("no field")?, set);
                    if let Some(count) = answered.get_mut(usize::from(told.is_err())) {
                        *count = count.saturating_add(1);
                    }
                    expected.push((at, set, told));
                }
            }
            for seed in 1..5_u32 {
                let (_document, fields) = listed(bytes.clone(), limit)?;
                let mut state = seed;
                for turn in 0..expected.len() {
                    // Xorshift (Marsaglia, 2003).
                    state ^= state << 13_u32;
                    state ^= state >> 17_u32;
                    state ^= state << 5_u32;
                    let &(at, set, ref told) = usize::try_from(state)?
                        .checked_rem(expected.len())
                        .and_then(|place| expected.get(place))
                        .ok_or("no answers")?;
                    let found = answer(fields.get(at).ok_or("no field")?, set);
                    if found != *told {
                        return Err(format!(
                            "{limit:?}, seed {seed}, turn {turn}, {at} {set:?}: {found:?}, not {told:?}"
                        )
                        .into());
                    }
                }
            }
        }
    }
    if answered.contains(&0) {
        return Err(format!("{answered:?} given and refused").into());
    }
    Ok(())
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

/// A state's name depends on where its object stands: `X`, One's `AP` and Two's `N`, gives One the
/// keys of its `N` and Two its own (ISO 32000-2:2020, 12.5.5, 12.7.5.2.3).
///
/// # Errors
///
/// If a call fails or the choices are others.
#[test]
fn an_object_shared_as_appearances_and_states_gives_each() -> Result<(), Box<dyn Error>> {
    let fields = made(
        &[
            "/FT /Btn /Rect [0 0 9 9] /AP 6 0 R",
            "/FT /Btn /Rect [0 0 9 9] /AP << /N 6 0 R >>",
        ],
        &["<< /N << /A 0 /B 0 >> /C 0 >>"],
        &ResourcePolicyOptions::default(),
    )?
    .1;
    let found = fields
        .iter()
        .map(|field| Ok(field.info()?.choices))
        .collect::<Result<Vec<_>, PdfError>>()?;
    if found != [["A", "B"], ["N", "C"]] {
        return Err(format!("choices {found:?}").into());
    }
    Ok(())
}

/// What reading `field` gives, or setting it to `set`: its choices and value, or the error's code.
///
/// # Errors
///
/// As reading or setting it.
fn answer(field: &Field, set: Option<&str>) -> Result<Option<(Vec<String>, String)>, ErrorCode> {
    if let Some(value) = set {
        let mut options = SetValueOptions::default();
        options.value = String::from(value);
        return field
            .set_value(&options)
            .map(|()| None)
            .map_err(|error| error.code());
    }
    field
        .info()
        .map(|info| Some((info.choices, info.value)))
        .map_err(|error| error.code())
}

/// Choices change with the document: an `N` without an object, null (ISO 32000-2:2020, 7.3.10),
/// gives the entries of the page that takes its number (7.7.3.3).
///
/// # Errors
///
/// If a call fails or the choices are others.
#[test]
fn choices_follow_the_document() -> Result<(), Box<dyn Error>> {
    let (document, fields) = made(
        &["/FT /Btn /Rect [0 0 9 9] /AP << /N 5 0 R >>"],
        &[],
        &ResourcePolicyOptions::default(),
    )?;
    let field = fields.first().ok_or("no field")?;
    let before = field.info()?.choices;
    let _page = document.insert_blank_page(&InsertBlankPageOptions::default())?;
    let after = field.info()?.choices;
    if !before.is_empty() || !after.iter().any(|choice| choice == "MediaBox") {
        return Err(format!("choices {before:?}, then {after:?}").into());
    }
    Ok(())
}

/// Reading a radio group that takes more work than allowed gives the same each time.
///
/// # Errors
///
/// If the file cannot be opened or the second reading gives something else.
#[test]
fn choices_past_the_work_limit_stay_so() -> Result<(), Box<dyn Error>> {
    let kids: Vec<_> = (5..45_u32).map(|kid| format!("{kid} 0 R")).collect();
    let states: Vec<_> = (0..20_000_u32).map(|state| format!("/{state} 0")).collect();
    let mut others: Vec<_> = (45..85_u32)
        .map(|states_at| format!("<< /Parent 4 0 R /AP << /N {states_at} 0 R >> >>"))
        .collect();
    others.resize(80, format!("<< {} >>", states.concat()));
    let mut limits = ResourcePolicyOptions::default();
    limits.decoded_limit = Some(0x1_0000);
    let fields = made(
        &[&format!("/FT /Btn /Ff 32768 /Kids [{}]", kids.join(" "))],
        &others.iter().map(String::as_str).collect::<Vec<_>>(),
        &limits,
    )?
    .1;
    let field = fields.first().ok_or("no field")?;
    let read = || {
        field
            .info()
            .map(|info| info.choices.len())
            .map_err(|error| error.code())
    };
    let (first, second) = (read(), read());
    if first != Err(ErrorCode::LimitExceeded) || second != first {
        return Err(format!("{first:?}, then {second:?}").into());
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

/// Within a memory budget a dropdown is read and set as if none shared its 130,000 choices.
///
/// # Errors
///
/// If a call fails.
#[test]
fn fields_that_share_a_list_need_no_more_memory() -> Result<(), Box<dyn Error>> {
    let choices: Vec<_> = (0..130_000_u32)
        .map(|choice| format!("({choice})"))
        .collect();
    let listed = format!("[{}]", choices.concat());
    for budget in [12, 19_u64] {
        let mut limits = ResourcePolicyOptions::default();
        limits.memory_budget = Some(budget.saturating_mul(0x10_0000));
        let fields = made(
            &["/FT /Ch /Ff 131072 /DA (/F 9 Tf) /Rect [0 0 9 9] /Opt 6 0 R"; 2],
            &[&listed],
            &limits,
        )?
        .1;
        for field in &fields {
            let _info = field.info()?;
        }
        if cfg!(feature = "rendering") {
            let mut options = SetValueOptions::default();
            options.value = String::from("7");
            fields.first().ok_or("no field")?.set_value(&options)?;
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
    if refused.as_ref().err().map(PdfError::code) != Some(ErrorCode::Unsupported) {
        return Err(format!("set gives {refused:?}").into());
    }
    Ok(())
}

/// The first objects of a file of `fields`, terminal fields' entries, whose form has the entries
/// `form` too, as [`made`] numbers them.
fn head(fields: &[&str], form: &str) -> Vec<String> {
    let numbers: Vec<_> = (4_u32..)
        .zip(fields)
        .map(|(number, _)| format!("{number} 0 R"))
        .collect();
    let mut objects = vec![
        format!(
            "<< /Type /Catalog /Pages 2 0 R /AcroForm << {form} /Fields [{}] /DR << /Font << /F << \
             /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> >> >> >>",
            numbers.join(" ")
        ),
        String::from("<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 9 9] /Annots [{}] >>",
            numbers.join(" ")
        ),
    ];
    objects.extend(
        (0_u32..)
            .zip(fields)
            .map(|(at, entries)| format!("<< /T ({at}) {entries} >>")),
    );
    objects
}

/// The document `bytes`, opened within `limits`, and its fields.
///
/// # Errors
///
/// As opening it and listing them.
fn listed(
    bytes: Vec<u8>,
    limits: &ResourcePolicyOptions,
) -> Result<(Document, Vec<Field>), PdfError> {
    let mut given = BytesSourceOptions::default();
    given.bytes = bytes.into();
    let source = Source::from_bytes(&given)?;
    let policy = ResourcePolicy::new(limits)?;
    let document = Document::open(&source, Some(&policy), &OpenOptions::default())?;
    let listed = document.fields()?;
    let mut found = Vec::new();
    while let Some(field) = listed.next()? {
        found.push(field);
    }
    Ok((document, found))
}

/// A file of `fields`, terminal fields' entries, then `others`, opened within `limits`, and its
/// fields.
///
/// The fields are objects 4 on, behind the catalog, the page tree and a page (ISO 32000-2:2020,
/// 7.7, 12.7.3).
///
/// # Errors
///
/// If it cannot be.
fn made(
    fields: &[&str],
    others: &[&str],
    limits: &ResourcePolicyOptions,
) -> Result<(Document, Vec<Field>), Box<dyn Error>> {
    let mut objects = head(fields, "");
    objects.extend(others.iter().copied().map(String::from));
    Ok(listed(pdf::file("1.7", " \n", &objects), limits)?)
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

/// A file of 100 checkboxes and a radio group whose 100 widgets have the checkboxes' appearances, the
/// last first, all of those in one object stream of 4 MB.
fn packed_buttons() -> Vec<u8> {
    let boxes: Vec<_> = (0..100_u32)
        .map(|at| {
            let states = 205_u32.saturating_add(at);
            format!("/FT /Btn /Rect [0 0 9 9] /AP << /N {states} 0 R >>")
        })
        .collect();
    let kids: Vec<_> = (105..205_u32).map(|kid| format!("{kid} 0 R")).collect();
    let group = format!("/FT /Btn /Ff 32768 /Kids [{}]", kids.join(" "));
    let mut fields: Vec<_> = boxes.iter().map(String::as_str).collect();
    fields.push(&group);
    let mut objects = head(&fields, "");
    objects.extend((0..100_u32).map(|at| {
        let states = 304_u32.saturating_sub(at);
        format!("<< /Parent 104 0 R /Rect [0 0 9 9] /AP << /N {states} 0 R >> >>")
    }));
    let states: Vec<_> = (0..100_u32).map(|at| format!("<< /{at} 0 >>")).collect();
    pdf::packed(&objects, &states, 40_000)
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

/// A file of fields, whose form has the entries `form` too: three checkboxes and a radio group of the
/// same 2,000 states and two dropdowns of the same 2,000 options, 4 to 9, those in 12 to 14.
fn sharing(form: &str) -> Vec<u8> {
    let button = "/FT /Btn /Rect [0 0 9 9] /AP << /N 12 0 R >>";
    let choice = "/FT /Ch /Ff 131072 /DA (/F 9 Tf) /Rect [0 0 9 9] /Opt 13 0 R";
    let group = "/FT /Btn /Ff 32768 /Kids [14 0 R 15 0 R]";
    let mut objects = head(
        &[button, choice, group, button, choice, button, "/FT /Tx"],
        form,
    );
    let states: Vec<_> = (0..2000_u32).map(|state| format!("/{state} 0")).collect();
    let options: Vec<_> = (0..2000_u32).map(|option| format!("({option})")).collect();
    let widget = "<< /Parent 6 0 R /Rect [0 0 9 9] /AP << /N 12 0 R >> >>";
    objects.extend([
        String::from("(XFA)"),
        format!("<< {} >>", states.concat()),
        format!("[{}]", options.concat()),
        String::from(widget),
        String::from(widget),
    ]);
    pdf::file("1.7", " \n", &objects)
}
