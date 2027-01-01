//! Form fields read and filled.

extern crate alloc;

#[cfg(feature = "rendering")]
#[path = "conformance/decode.rs"]
mod decode;
#[path = "support/pdf.rs"]
pub mod pdf;

use alloc::sync::Arc;
use core::error::Error;
use core::sync::atomic::{AtomicUsize, Ordering};
use std::fs;
use std::io;
use std::path::PathBuf;

#[cfg(feature = "rendering")]
use decode::Image;
use starlightpdf::arrange::InsertBlankPageOptions;
#[cfg(feature = "rendering")]
use starlightpdf::document::PageOptions;
use starlightpdf::document::{Document, OpenOptions, SaveMode, SaveOptions};
use starlightpdf::forms::{Field, SetValueOptions};
use starlightpdf::input::{
    BytesSourceOptions, FileSourceOptions, ReadAt, ReadAtSourceOptions, Source,
};
use starlightpdf::limits::{ResourcePolicy, ResourcePolicyOptions};
#[cfg(feature = "rendering")]
use starlightpdf::objects::{ObjectId, ObjectOptions};
use starlightpdf::output::{MemorySinkOptions, Sink};
#[cfg(feature = "rendering")]
use starlightpdf::rendering::RenderOptions;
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

/// Reading a field or setting its value gives the same whatever was read or set before, if it
/// succeeds, also near a limit; it fails only for the limit.
///
/// The files, of two pages, are of checkboxes and a radio group that share appearances in one object
/// stream of 4 MB, of fields that share states and options, and of those under an `XFA`; the limits a
/// tight decoded limit and memory budgets from too small to ample (ISO 32000-2:2020, 7.5.7, 12.7.5).
///
/// # Errors
///
/// If a file cannot be made or an answer is another.
#[test]
fn a_field_gives_the_same_whatever_was_read_before() -> Result<(), Box<dyn Error>> {
    let ample = ResourcePolicyOptions::default();
    let mut decoded = ample.clone();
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
    for (bytes, limits, xfa) in [
        (packed_buttons(), [decoded].as_slice(), false),
        (sharing(""), &budgets, false),
        (sharing("/XFA [(a) 11 0 R]"), &budgets, true),
    ] {
        // Without limits, each alone.
        let count = listed(bytes.clone(), &ample)?.1.len();
        let mut fresh = Vec::new();
        for at in 0..count {
            let (_document, fields) = listed(bytes.clone(), &ample)?;
            fresh.push(fields.get(at).ok_or("no field")?.info()?);
        }
        for (limit, seed) in limits
            .iter()
            .flat_map(|limit| (1..5_u32).map(move |seed| (limit, seed)))
        {
            let Ok((_document, fields)) = listed(bytes.clone(), limit) else {
                continue;
            };
            let mut expected = fresh.clone();
            let mut state = seed;
            for turn in 0..count.saturating_mul(2) {
                // Xorshift (Marsaglia, 2003).
                state ^= state << 13_u32;
                state ^= state >> 17_u32;
                state ^= state << 5_u32;
                let at = usize::try_from(state >> 2_u32)?
                    .checked_rem(count)
                    .ok_or("no fields")?;
                let (field, told) = fields.get(at).zip(expected.get_mut(at)).ok_or("no field")?;
                let read = state & 3 != 0;
                let result = if read {
                    field.info().map(|info| info == *told)
                } else {
                    let value = told.choices.last().cloned().unwrap_or_default();
                    set(field, &value).map(|()| {
                        told.value = value;
                        !xfa
                    })
                };
                let right = match result {
                    Ok(same) => same,
                    Err(ref error) => {
                        let code = error.code();
                        matches!(code, ErrorCode::BudgetExceeded | ErrorCode::LimitExceeded)
                            || !read && xfa && code == ErrorCode::Unsupported
                            || !read && code == ErrorCode::CapabilityMissing
                    }
                };
                if !right {
                    return Err(format!(
                        "{limit:?}, seed {seed}, turn {turn}, {at}, read {read}: {result:?}"
                    )
                    .into());
                }
                if let Some(times) = answered.get_mut(usize::from(result.is_err())) {
                    *times = times.saturating_add(1);
                }
            }
        }
    }
    if answered.contains(&0) {
        return Err(format!("{answered:?} given and refused").into());
    }
    Ok(())
}

/// Setting a value near a limit of work or memory writes the field and its widgets, and for text or
/// a choice an appearance a widget, or fails and changes nothing (ISO 32000-2:2020, 12.7.4.3, 12.7.5).
///
/// # Errors
///
/// If a file cannot be made or saved, or a value is set in part.
#[test]
fn a_value_is_set_whole_or_not_at_all() -> Result<(), Box<dyn Error>> {
    let states = "/AP << /N << /On 0 /Off 0 >> >>";
    let widget = format!("<< /Parent 4 0 R /Rect [0 0 9 9] {states} >>");
    let widgets = [widget.as_str(); 3];
    let mut kinds = vec![
        (format!("/FT /Btn {states}"), "On", 1_usize),
        (
            String::from("/FT /Btn /Ff 32768 /Kids [5 0 R 6 0 R 7 0 R]"),
            "On",
            4,
        ),
    ];
    if cfg!(feature = "rendering") {
        kinds.extend([
            (String::from("/FT /Tx /DA (/F 9 Tf)"), "7", 2),
            // Its widget listed twice gets one appearance.
            (
                String::from("/FT /Tx /DA (/F 9 Tf) /Kids [5 0 R 5 0 R]"),
                "7",
                3,
            ),
            (
                String::from("/FT /Ch /Ff 131072 /DA (/F 9 Tf) /Opt [(6) (7)]"),
                "7",
                2,
            ),
        ]);
    }
    let mut cases = Vec::new();
    // Read three times, it takes most of the work allowed, then more than all.
    for padding in [500_000_usize, 600_000] {
        let mut limits = ResourcePolicyOptions::default();
        limits.decoded_limit = Some(0x1_0000);
        cases.push((padding, limits));
    }
    for power in 9..18_u32 {
        for half in [2_u64, 3] {
            let mut limits = ResourcePolicyOptions::default();
            limits.memory_budget = Some(half << power);
            cases.push((0, limits));
        }
    }
    let mut least = ResourcePolicyOptions::default();
    least.memory_budget = Some(512);
    cases.push((0, least));
    for (entries, value, written) in kinds {
        let mut ended = [0_usize; 2];
        for &(padding, ref limits) in &cases {
            let padded = format!("{entries} /Rect [0 0 9 9] /Pad [{}]", "0 ".repeat(padding));
            let Ok((document, fields)) = made(&[&padded], &widgets, limits) else {
                continue;
            };
            let field = fields.first().ok_or("no field")?;
            let Ok(before) = saved(&document) else {
                continue;
            };
            let result = set(field, value);
            let after = match saved(&document) {
                // A value set is more to save.
                Err(error) if result.is_ok() && error.code() == ErrorCode::BudgetExceeded => {
                    continue;
                }
                other => other?,
            };
            let grown = objects(&after).saturating_sub(objects(&before));
            if result.is_ok() && grown != written || result.is_err() && after != before {
                return Err(format!(
                    "{value}, {padding}, {limits:?}: {result:?}, {grown} objects written"
                )
                .into());
            }
            if let Some(times) = ended.get_mut(usize::from(result.is_err())) {
                *times = times.saturating_add(1);
            }
        }
        if ended.contains(&0) {
            return Err(format!("{entries}: {ended:?} set and refused").into());
        }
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

/// Dropdowns and lists of a value without `AP` render as after each is set to its value, each in the
/// red of its `DA` (ISO 32000-2:2020, 12.7.4.3, 12.7.5.4).
///
/// # Errors
///
/// If a call fails, a field is not drawn or the renders differ.
#[cfg(feature = "rendering")]
#[test]
fn choice_without_appearance_renders_as_after_set_value() -> Result<(), Box<dyn Error>> {
    let document = opened("no-ap-choice.pdf")?;
    let before = rendered(&document)?;
    let image = decoded(&before)?;
    // The first column of each field's `Rect`, 160 wide, and its rows.
    for (name, left, rows) in [
        ("Color", 20_usize, 20..60_usize),
        ("Edit", 20, 70..110),
        ("Fruits", 20, 140..220),
        ("Single", 20, 230..290),
        ("Word", 220, 20..60),
        ("Words", 220, 140..220),
    ] {
        if !rows
            .flat_map(|row| (left..left.saturating_add(160)).map(move |column| (column, row)))
            .any(|(column, row)| image.pixel(column, row) == Some(&[255, 0, 0]))
        {
            return Err(format!("{name} is not drawn").into());
        }
    }
    let other = opened("no-ap-choice.pdf")?;
    let fields = other.fields()?;
    while let Some(field) = fields.next()? {
        set(&field, &field.info()?.value)?;
    }
    if rendered(&other)? != before {
        return Err("another render once set".into());
    }
    Ok(())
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

/// Reading a radio group that takes more work than allowed fails, never gives fewer choices; what one
/// reading keeps may let the next succeed.
///
/// # Errors
///
/// If the file cannot be opened or a reading gives something else.
#[test]
fn choices_past_the_work_limit_are_refused() -> Result<(), Box<dyn Error>> {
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
    if first != Err(ErrorCode::LimitExceeded) || second != first && second != Ok(20_000) {
        return Err(format!("{first:?}, then {second:?}").into());
    }
    Ok(())
}

/// The PNG `bytes`, decoded.
///
/// # Errors
///
/// If they are no PNG.
#[cfg(feature = "rendering")]
fn decoded(bytes: &[u8]) -> Result<Image, Box<dyn Error>> {
    let image = Image::read(bytes)?;
    if image.jpeg {
        return Err("a JPEG, not a PNG".into());
    }
    Ok(image)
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

/// How many objects `file` has, their numbers and generations before `obj`.
fn objects(file: &[u8]) -> usize {
    file.windows(5).filter(|found| found == b" obj\n").count()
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
/// last first, all of those in one object stream of 4 MB; the group's are on page 2.
fn packed_buttons() -> Vec<u8> {
    let boxes: Vec<_> = (0..100_u32)
        .map(|at| {
            let states = 206_u32.saturating_add(at);
            format!("/FT /Btn /Rect [0 0 9 9] /AP << /N {states} 0 R >>")
        })
        .collect();
    let kids: Vec<_> = (105..205_u32).map(|kid| format!("{kid} 0 R")).collect();
    let group = format!("/FT /Btn /Ff 32768 /Kids [{}]", kids.join(" "));
    let mut fields: Vec<_> = boxes.iter().map(String::as_str).collect();
    fields.push(&group);
    let mut objects = head(&fields, "");
    objects.extend((0..100_u32).map(|at| {
        let states = 305_u32.saturating_sub(at);
        format!("<< /Parent 104 0 R /Rect [0 0 9 9] /AP << /N {states} 0 R >> >>")
    }));
    spread(&mut objects, &kids.join(" "));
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

/// Rendering draws the value of fields without `AP` and adds none: the document has no changes, and
/// once saved no widget has one (ISO 32000-2:2020, 12.5.5, 12.7.4.3).
///
/// # Errors
///
/// If a call fails, the value is not drawn, the document changed or a widget has an `AP`.
#[cfg(feature = "rendering")]
#[test]
fn render_of_field_value_leaves_document_unchanged() -> Result<(), Box<dyn Error>> {
    let document = opened("no-ap-text.pdf")?;
    let image = decoded(&rendered(&document)?)?;
    // In the one glyph of Centre.
    let drawn = image.pixel(100, 90);
    if drawn != Some(&[255, 0, 0]) {
        return Err(format!("{drawn:?} drawn").into());
    }
    if document.has_changes()? {
        return Err("rendering changed the document".into());
    }
    let sink = Sink::in_memory(&MemorySinkOptions::default())?;
    let _done = document.save(&sink, None, &SaveOptions::default())?;
    let (reopened, _fields) = listed(sink.take_bytes()?, &ResourcePolicyOptions::default())?;
    let mut options = ObjectOptions::default();
    options.id = reopened.page(&PageOptions::default())?.id()?;
    let page = reopened.object(&options)?;
    let widgets = page
        .split_once("/Annots")
        .and_then(|(_, rest)| rest.split_once('[')?.1.split_once(']'))
        .ok_or("no Annots")?
        .0;
    let mut count = 0_u32;
    for widget in widgets.split_terminator('R') {
        let number = widget.split_whitespace().next().ok_or("no number")?;
        options.id = ObjectId::default();
        options.id.number = number.parse()?;
        let entries = reopened.object(&options)?;
        if !entries.contains("/Widget") || entries.contains("/AP") {
            return Err(format!("saved as {entries}").into());
        }
        count = count.saturating_add(1);
    }
    if count != 6 {
        return Err(format!("{count} widgets, not 6").into());
    }
    Ok(())
}

/// The first page of `document` as a PNG.
///
/// # Errors
///
/// As rendering it.
#[cfg(feature = "rendering")]
fn rendered(document: &Document) -> Result<Vec<u8>, PdfError> {
    let sink = Sink::in_memory(&MemorySinkOptions::default())?;
    let page = document.page(&PageOptions::default())?;
    page.render(&sink, None, &RenderOptions::default())?;
    sink.take_bytes()
}

/// `document` saved, its changes appended, also objects nothing refers to.
///
/// # Errors
///
/// As saving it.
fn saved(document: &Document) -> Result<Vec<u8>, PdfError> {
    let sink = Sink::in_memory(&MemorySinkOptions::default())?;
    let mut options = SaveOptions::default();
    options.mode = SaveMode::Incremental;
    let _done = document.save(&sink, None, &options)?;
    sink.take_bytes()
}

/// Sets `field` to `value`.
///
/// # Errors
///
/// As [`Field::set_value`].
fn set(field: &Field, value: &str) -> Result<(), PdfError> {
    let mut options = SetValueOptions::default();
    options.value = String::from(value);
    field.set_value(&options)
}

/// A file of fields, whose form has the entries `form` too: three checkboxes and a radio group of the
/// same 2,000 states and two dropdowns of the same 2,000 options, 4 to 9, those in 12 to 14.
fn sharing(form: &str) -> Vec<u8> {
    let button = "/FT /Btn /Rect [0 0 9 9] /AP << /N 12 0 R >>";
    let choice = "/FT /Ch /Ff 131072 /DA (/F 9 Tf) /Rect [0 0 9 9] /Opt 13 0 R";
    let group = "/FT /Btn /Ff 32768 /Kids [14 0 R 15 0 R]";
    let mut objects = head(
        &[
            button,
            choice,
            group,
            button,
            choice,
            button,
            "/FT /Tx /Rect [0 0 9 9]",
        ],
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
    spread(&mut objects, "14 0 R 15 0 R");
    pdf::file("1.7", " \n", &objects)
}

/// Adds to the file `objects` that [`head`] begins a second page, that of the widgets `kids`
/// (ISO 32000-2:2020, 7.7.3).
fn spread(objects: &mut Vec<String>, kids: &str) {
    objects.push(format!(
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 9 9] /Annots [{kids}] >>"
    ));
    let page = objects.len();
    if let Some(tree) = objects.get_mut(1) {
        *tree = format!("<< /Type /Pages /Kids [3 0 R {page} 0 R] /Count 2 >>");
    }
}
