//! Runs the conformance suite in `tests/conformance/*.tsv` through the core crate.

extern crate alloc;

#[path = "conformance/annotation.rs"]
mod annotation;
#[path = "conformance/blocks.rs"]
mod blocks;
#[path = "conformance/bookmarks.rs"]
mod bookmarks;
#[path = "conformance/convert.rs"]
mod convert;
#[path = "conformance/decode.rs"]
mod decode;
#[path = "conformance/draw.rs"]
mod draw;
#[path = "conformance/edit.rs"]
mod edit;
#[path = "conformance/fonts.rs"]
mod fonts;
#[path = "conformance/forms.rs"]
mod forms;
#[path = "conformance/images.rs"]
mod images;
#[path = "conformance/insert.rs"]
mod insert;
#[path = "conformance/lzw.rs"]
mod lzw;
#[path = "conformance/optimize.rs"]
mod optimize;
#[path = "conformance/redact.rs"]
mod redact;
#[path = "conformance/render.rs"]
mod render;
#[path = "conformance/replace.rs"]
mod replace;
#[path = "conformance/search.rs"]
mod search;
#[path = "conformance/sfnt.rs"]
mod sfnt;
#[path = "conformance/sign.rs"]
mod sign;
#[path = "conformance/signatures.rs"]
mod signatures;
#[path = "conformance/stamp.rs"]
mod stamp;
#[path = "conformance/suite.rs"]
mod suite;
#[path = "conformance/text.rs"]
mod text;

use alloc::collections::BTreeSet;
use alloc::sync::Arc;
use core::cell::{Cell, RefCell};
use core::fmt::Write as _;
use core::mem;
use core::num::NonZero;
use core::panic::AssertUnwindSafe;
use core::sync::atomic::{AtomicU64, Ordering};
use std::collections::HashMap;
use std::env;
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Write as _};
use std::panic;
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, PoisonError};
use std::thread;

use starlightpdf::arrange::{
    ImposeOptions, Imposition, InsertBlankPageOptions, SplitBy, SplitOptions,
};
use starlightpdf::compliance::Standard;
use starlightpdf::document::{
    CloseOptions, CreateOptions, Document, OpenOptions, Optimization, PageOptions, SaveMode,
    SaveOptions,
};
use starlightpdf::drawing::DrawImageOptions;
use starlightpdf::images::ImageFormat;
use starlightpdf::input::{BytesSourceOptions, FileSourceOptions, Source};
use starlightpdf::limits::{ResourcePolicy, ResourcePolicyOptions};
use starlightpdf::metadata::SetInfoDictionaryOptions;
use starlightpdf::objects::{ObjectId, ObjectOptions, StreamDataOptions};
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf::page::{
    Boundary, BoundaryOptions, Rect, RotateByOptions, ScaleByOptions, SetBoundaryOptions,
    SetRotationOptions,
};
use starlightpdf::progress::Progress;
use starlightpdf::rendering::ColorSpace;
use starlightpdf::security::{Cipher, Permission};
use starlightpdf::{ErrorCode, PdfError, Version};

/// Each `box=` value's boundary.
const BOXES: [(&str, Boundary); 5] = [
    ("Art", Boundary::Art),
    ("Bleed", Boundary::Bleed),
    ("Crop", Boundary::Crop),
    ("Media", Boundary::Media),
    ("Trim", Boundary::Trim),
];

/// Each cipher's name.
const CIPHERS: [(Cipher, &str); 4] = [
    (Cipher::Aes128, "Aes128"),
    (Cipher::Aes256, "Aes256"),
    (Cipher::Rc4, "Rc4"),
    (Cipher::Unencrypted, "Unencrypted"),
];

/// Each `color_space=` value.
const COLOR_SPACES: [(ColorSpace, &str); 3] = [
    (ColorSpace::Cmyk, "Cmyk"),
    (ColorSpace::Gray, "Gray"),
    (ColorSpace::Rgb, "Rgb"),
];

/// Held while a line is appended to the file `STARLIGHTPDF_DIGESTS` names.
static DIGESTS: Mutex<()> = Mutex::new(());

/// The keys `draw_image` takes besides the page edits.
const DRAW: [&str; 17] = [
    "decoded_limit",
    "draws",
    "format",
    "frame",
    "height",
    "ignore_orientation",
    "index",
    "mask",
    "on",
    "opacity",
    "page_height",
    "page_width",
    "read",
    "strict",
    "width",
    "x",
    "y",
];

/// The page edit keys: `rotate_by=I@D`, `scale_by=I@S`, `set_boundary=I@Kind@x,y,w,h`, `set_rotation=I@D`.
pub(crate) const EDITS: [&str; 4] = ["rotate_by", "scale_by", "set_boundary", "set_rotation"];

/// The keys without a value.
const FLAGS: [&str; 17] = [
    "allow_loss",
    "break_signatures",
    "cancel",
    "closed",
    "counted",
    "decode",
    "details",
    "filter",
    "ignore_orientation",
    "imposed",
    "inflate",
    "reading_order",
    "saved",
    "sfnt_checksums",
    "sha256",
    "strict",
    "unlzw",
];

/// Each `format=` value.
const FORMATS: [(ImageFormat, &str); 4] = [
    (ImageFormat::Gif, "Gif"),
    (ImageFormat::Jpeg, "Jpeg"),
    (ImageFormat::Png, "Png"),
    (ImageFormat::Tiff, "Tiff"),
];

/// Signalled when a case stops running.
static FREED: Condvar = Condvar::new();

/// Gray files that stay in colour, covered by `same~T`: #172 leaves malformed or undefined parts unconverted.
const GRAY_KEPT: [&str; 7] = [
    "tests/corpus/optimize/gray-default-kept.pdf",
    "tests/corpus/optimize/gray-default-kept-alternates.pdf",
    "tests/corpus/optimize/gray-kept-shading-unused-patterns.pdf",
    "tests/corpus/optimize/gray-matte-short-rgb.pdf",
    "tests/corpus/optimize/gray-pattern-painter-default.pdf",
    "tests/corpus/optimize/gray-split-default.pdf",
    "tests/corpus/optimize/gray-split-named.pdf",
];

/// The CTM relative to default user space where no `cm` is in effect.
const IDENTITY: [f64; 6] = [1.0_f64, 0.0_f64, 0.0_f64, 1.0_f64, 0.0_f64, 0.0_f64];

/// The impose options' keys.
const IMPOSE: [&str; 7] = [
    "allow_loss",
    "columns",
    "kind",
    "margin",
    "rows",
    "sheet_height",
    "sheet_width",
];

/// The keys reading an imposed result: `imposed` and the impose options.
pub(crate) const IMPOSED: [&str; 8] = [
    "allow_loss",
    "columns",
    "imposed",
    "kind",
    "margin",
    "rows",
    "sheet_height",
    "sheet_width",
];

/// SHA-256's initial hash value (FIPS 180-4, 5.3.3).
const INITIAL: [u32; 8] = [
    0x6A09_E667,
    0xBB67_AE85,
    0x3C6E_F372,
    0xA54F_F53A,
    0x510E_527F,
    0x9B05_688C,
    0x1F83_D9AB,
    0x5BE0_CD19,
];

/// Each `mode=` value.
const MODES: [(SaveMode, &str); 3] = [
    (SaveMode::InPlace, "InPlace"),
    (SaveMode::Incremental, "Incremental"),
    (SaveMode::Rewrite, "Rewrite"),
];

/// The keys every family that opens a file takes.
const OPEN: [&str; 9] = [
    "cache_limit",
    "cmaps",
    "decoded_limit",
    "depth_limit",
    "memory_budget",
    "object_limit",
    "password",
    "strict",
    "warning_limit",
];

/// Each `optimizations=` value.
const OPTIMIZATIONS: [(Optimization, &str); 5] = [
    (Optimization::CompressStreams, "CompressStreams"),
    (Optimization::Deduplicate, "Deduplicate"),
    (Optimization::Linearize, "Linearize"),
    (Optimization::ObjectStreams, "ObjectStreams"),
    (Optimization::SubsetFonts, "SubsetFonts"),
];

/// The families whose module's `call` takes the operation, `_file` or not, the path, the arguments after it and the
/// expected value.
const PATHED: [(&str, Pathed); 11] = [
    ("annotation", annotation::call),
    ("blocks", blocks::call),
    ("bookmarks", bookmarks::call),
    ("convert_to", convert::call),
    ("fields", forms::call),
    ("insert_pages", insert::call),
    ("render", render::call),
    ("search", search::call),
    ("sign", sign::call),
    ("signatures", signatures::call),
    ("text", text::call),
];

/// Each permission's name.
const PERMISSIONS: [(Permission, &str); 7] = [
    (Permission::Annotate, "Annotate"),
    (Permission::Assemble, "Assemble"),
    (Permission::Copy, "Copy"),
    (Permission::Edit, "Edit"),
    (Permission::FillForms, "FillForms"),
    (Permission::Print, "Print"),
    (Permission::PrintHighQuality, "PrintHighQuality"),
];

/// Each `read=` value of `draw_image` and `image`.
const READS: [&str; 12] = [
    "bits",
    "color_space",
    "decode",
    "filter",
    "icc_sha256",
    "mask_raw_sha256",
    "mask_samples_sha256",
    "mask_size",
    "matrix",
    "raw_sha256",
    "samples_sha256",
    "size",
];

/// The repository root, against which case paths resolve.
const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/..");

/// SHA-256's constants (FIPS 180-4, 4.2.2).
const ROUNDS: [u32; 64] = [
    0x428A_2F98,
    0x7137_4491,
    0xB5C0_FBCF,
    0xE9B5_DBA5,
    0x3956_C25B,
    0x59F1_11F1,
    0x923F_82A4,
    0xAB1C_5ED5,
    0xD807_AA98,
    0x1283_5B01,
    0x2431_85BE,
    0x550C_7DC3,
    0x72BE_5D74,
    0x80DE_B1FE,
    0x9BDC_06A7,
    0xC19B_F174,
    0xE49B_69C1,
    0xEFBE_4786,
    0x0FC1_9DC6,
    0x240C_A1CC,
    0x2DE9_2C6F,
    0x4A74_84AA,
    0x5CB0_A9DC,
    0x76F9_88DA,
    0x983E_5152,
    0xA831_C66D,
    0xB003_27C8,
    0xBF59_7FC7,
    0xC6E0_0BF3,
    0xD5A7_9147,
    0x06CA_6351,
    0x1429_2967,
    0x27B7_0A85,
    0x2E1B_2138,
    0x4D2C_6DFC,
    0x5338_0D13,
    0x650A_7354,
    0x766A_0ABB,
    0x81C2_C92E,
    0x9272_2C85,
    0xA2BF_E8A1,
    0xA81A_664B,
    0xC24B_8B70,
    0xC76C_51A3,
    0xD192_E819,
    0xD699_0624,
    0xF40E_3585,
    0x106A_A070,
    0x19A4_C116,
    0x1E37_6C08,
    0x2748_774C,
    0x34B0_BCB5,
    0x391C_0CB3,
    0x4ED8_AA4A,
    0x5B9C_CA4F,
    0x682E_6FF3,
    0x748F_82EE,
    0x78A5_636F,
    0x84C8_7814,
    0x8CC7_0208,
    0x90BE_FFFA,
    0xA450_6CEB,
    0xBEF9_A3F7,
    0xC671_78F2,
];

/// The positions of the cases running across the suite files' tests.
static RUNNING: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// The save options' keys, and `saved_password=`.
const SAVE: [&str; 16] = [
    "allow_loss",
    "break_signatures",
    "cancel",
    "cipher",
    "color_space",
    "image_quality",
    "image_resolution",
    "mode",
    "optimizations",
    "owner_password",
    "recipients",
    "restrictions",
    "saved_password",
    "standards",
    "user_password",
    "version",
];

/// A saved render case, passing when it expects `same`.
const SAVED_RENDER: &str =
    "render_bytes\ttests/corpus/optimize/objects.pdf\tsaved\toptimizations=ObjectStreams";

thread_local! {
    /// Whether this thread's cases open and create under a `cache_limit` of 1.
    static LIMITED: Cell<bool> = const { Cell::new(false) };

    /// The `save.tsv` case this thread runs while `STARLIGHTPDF_DIGESTS` is set: its position, arguments and saves.
    static SAVING: RefCell<Option<(String, String, u32)>> = const { RefCell::new(None) };
}

/// The `set_<entry>=` keys.
const SET_INFO: [&str; 8] = [
    "set_author",
    "set_created",
    "set_creator",
    "set_keywords",
    "set_modified",
    "set_producer",
    "set_subject",
    "set_title",
];

/// The split options' keys.
const SPLIT: [&str; 4] = ["allow_loss", "by", "count", "starts"];

/// Each `by=` value.
const SPLITS: [(SplitBy, &str); 4] = [
    (SplitBy::Bookmarks, "Bookmarks"),
    (SplitBy::Pages, "Pages"),
    (SplitBy::Ranges, "Ranges"),
    (SplitBy::Size, "Size"),
];

/// Each `standards=` value.
const STANDARDS: [(Standard, &str); 1] = [(Standard::PdfA2B, "PdfA2B")];

/// A progress callback that returns false after `allowed` calls, on more done than a known total, or, when it
/// keeps the most done, on less.
struct After {
    /// The calls let through.
    allowed: u64,
    /// The calls so far.
    calls: AtomicU64,
    /// The most done so far, kept for a save.
    most: Option<AtomicU64>,
}

impl After {
    /// A callback letting `allowed` calls through.
    const fn new(allowed: u64) -> Self {
        Self {
            allowed,
            calls: AtomicU64::new(0),
            most: None,
        }
    }

    /// A callback for a save letting `allowed` calls through, none with less done than one before.
    const fn onward(allowed: u64) -> Self {
        Self {
            allowed,
            calls: AtomicU64::new(0),
            most: Some(AtomicU64::new(0)),
        }
    }
}

impl Progress for After {
    fn update(&self, done: u64, total: u64) -> bool {
        let fell = self
            .most
            .as_ref()
            .is_some_and(|most| most.fetch_max(done, Ordering::Relaxed) > done);
        self.calls.fetch_add(1, Ordering::Relaxed) < self.allowed
            && (total == 0 || done <= total)
            && !fell
    }
}

/// A case's arguments after its path.
#[derive(Debug, Default)]
struct Case {
    /// `cancel` (0) or `cancel=N`: the progress calls let through.
    cancel: Option<u64>,
    /// `cmaps=NAME@path;...`: each name and its file's path from the repository root.
    cmaps: Vec<(String, String)>,
    /// `decode`.
    decode: bool,
    /// `x=`, `y=`, `width=`, `height=`, `ignore_orientation`, `format=`, `frame=`, `opacity=`.
    draw: DrawImageOptions,
    /// `draws=`: how many times to draw; 0 means 1.
    draws: u32,
    /// The page edits, in order.
    edits: Vec<Turn>,
    /// `find=`.
    find: Vec<u8>,
    /// `id=`, its first entry.
    id: ObjectId,
    /// `id=`, a comma list: every entry, in order.
    ids: Vec<ObjectId>,
    /// The impose options.
    impose: ImposeOptions,
    /// `index=`.
    index: u32,
    /// `set_<key>=`.
    info: SetInfoDictionaryOptions,
    /// `key=`.
    key: String,
    /// `box=`.
    kind: Boundary,
    /// `mask=`.
    mask: Option<String>,
    /// `name=`.
    name: String,
    /// `on=`.
    on: Option<String>,
    /// `page_width=`, `page_height=`.
    page: InsertBlankPageOptions,
    /// `page=`, in order.
    pages: Vec<InsertBlankPageOptions>,
    /// `part=`.
    part: Option<u32>,
    /// `password=`.
    password: String,
    /// `path=`.
    path: String,
    /// The limits, when any is given.
    policy: Option<ResourcePolicyOptions>,
    /// `prefix=`.
    prefix: Vec<u8>,
    /// `read=`.
    read: String,
    /// The save options.
    save: SaveOptions,
    /// `saved_password=`: opens what was saved, instead of `password=`; empty: without a password.
    saved_password: Option<String>,
    /// The keys given.
    seen: Vec<String>,
    /// The split options.
    split: SplitOptions,
    /// `strict`.
    strict: bool,
}

/// Why a case gives no value: a library error, whose code is the value, or a fault of the case.
#[derive(Debug)]
enum Failure {
    /// The case is wrong or the library broke a promise the runner checks.
    Case(String),
    /// The library failed.
    Pdf(PdfError),
}

impl From<PdfError> for Failure {
    fn from(error: PdfError) -> Self {
        Self::Pdf(error)
    }
}

/// An object parsed from its syntax (ISO 32000-2:2020, 7.3), as far as the runner reads it.
#[derive(Clone, Debug)]
enum Object {
    /// An array.
    Array(Vec<Self>),
    /// A dictionary's entries, keys without their slash.
    Dictionary(Vec<(String, Self)>),
    /// A name without its slash.
    Name(String),
    /// Another token: a number, string, boolean or null.
    Other(String),
    /// An indirect reference.
    Reference(ObjectId),
}

/// A family module's `call`, as [`PATHED`] lists them.
type Pathed = fn(&str, bool, &str, &[&str], &str) -> Result<String, String>;

/// A page edit of a case.
#[derive(Clone, Debug)]
enum Turn {
    /// `set_boundary=I@Kind@x,y,w,h`: sets page I's boundary.
    Bound(u32, Box<SetBoundaryOptions>),
    /// `rotate_by=I@D`: turns page I by D degrees.
    By(u32, i32),
    /// `scale_by=I@S`: scales page I by S.
    Scale(u32, ScaleByOptions),
    /// `set_rotation=I@D`: sets page I's rotation to D degrees.
    To(u32, u16),
}

/// Runs the case `line` at `position`, printing its position first; fails naming it.
///
/// # Errors
///
/// If stderr cannot be written, the line is malformed or its case fails.
fn attempt(&(ref position, line): &(String, &str)) -> Result<(), String> {
    writeln!(io::stderr(), "{position}").map_err(|err| format!("{position}: {err}"))?;
    let mut fields = line.split('\t');
    let (Some(operation), Some(expected)) = (fields.next(), fields.next_back()) else {
        return Err(format!("{position}: malformed line '{line}'"));
    };
    let args: Vec<&str> = fields.collect();
    let digests = !LIMITED.get()
        && position.starts_with("save.tsv:")
        && env::var_os("STARLIGHTPDF_DIGESTS").is_some();
    SAVING.set(digests.then(|| (position.clone(), args.join("\t"), 0)));
    check(operation, &args, expected).map_err(|error| format!("{position}: {error}"))
}

/// Each page's `MediaBox` of `document`, `;`-separated.
///
/// # Errors
///
/// The failure of the first call that fails.
fn boxes(document: &Document) -> Result<String, PdfError> {
    let mut boundary = BoundaryOptions::default();
    boundary.kind = Boundary::Media;
    let mut found = Vec::new();
    for index in 0..document.page_count()? {
        let mut page = PageOptions::default();
        page.index = index;
        found.push(rect(document.page(&page)?.boundary(&boundary)?));
    }
    Ok(found.join(";"))
}

/// Calls `operation`; only operations listed here are known.
///
/// # Errors
///
/// For an unknown operation, bad arguments, an unreadable file or a case failure; a library error is returned as its code.
fn call(operation: &str, args: &[&str], expected: &str) -> Result<String, String> {
    if operation == "header_version" {
        return Ok(
            starlightpdf::header_version(&read(operation, args)?).map_or_else(
                |error| failed(&error, expected),
                |version| format!("{}.{}", version.major, version.minor),
            ),
        );
    }
    if operation == "image_frames" {
        return images::frames(args, expected);
    }
    if matches!(
        operation,
        "add_font" | "draw_path" | "draw_text" | "edit_text" | "replace_text" | "stamp"
    ) {
        let (&relative, rest) = args
            .split_first()
            .ok_or_else(|| format!("{operation} takes a path"))?;
        return match operation {
            "add_font" => fonts::call(relative, rest, expected),
            "edit_text" => edit::call(relative, rest, expected),
            "replace_text" => replace::call(relative, rest, expected),
            "stamp" => stamp::call(relative, rest, expected),
            _ => draw::call(operation, relative, rest, expected),
        };
    }
    let unknown = || format!("unknown operation '{operation}'");
    // These read no file, so take no `_bytes` or `_file`.
    let alone = ["create", "draw_image", "insert_blank_page"];
    let (family, file) = if alone.contains(&operation) {
        (operation, false)
    } else {
        let found = match operation.strip_suffix("_bytes") {
            Some(family) => (family, false),
            None => (operation.strip_suffix("_file").ok_or_else(unknown)?, true),
        };
        if alone.contains(&found.0) {
            return Err(unknown());
        }
        found
    };
    if operation != family
        && let Some(&(_, pathed)) = PATHED.iter().find(|&&(name, _)| name == family)
    {
        let (&relative, rest) = args
            .split_first()
            .ok_or_else(|| format!("{operation} takes a path"))?;
        return pathed(operation, file, relative, rest, expected);
    }
    if matches!(family, "annotate" | "redact") && operation != family {
        let (&relative, rest) = args
            .split_first()
            .ok_or_else(|| format!("{operation} takes a path"))?;
        return redact::call(
            operation,
            family == "redact",
            file,
            relative,
            rest,
            expected,
        );
    }
    let (takes, needs) = keys(family).ok_or_else(unknown)?;
    let (&relative, rest) = args
        .split_first()
        .ok_or_else(|| format!("{operation} takes a path"))?;
    let case = parse(operation, &takes, rest)?;
    if let Some(need) = needs
        .iter()
        .find(|&&need| !case.seen.iter().any(|key| key == need))
    {
        return Err(format!("{operation} needs {need}="));
    }
    combine(operation, family, &case)?;
    let result = match family {
        "insert_blank_page" | "create" if relative != "-" => {
            return Err(format!("{operation} takes the path -"));
        }
        "insert_blank_page" => inserted(&case),
        "create" => created(&case),
        "draw_image" => drawn(relative, &case, expected),
        _ => perform(family, &case, relative, file, expected),
    };
    match result {
        Ok(value) => Ok(value),
        Err(Failure::Pdf(error)) => Ok(failed(&error, expected)),
        Err(Failure::Case(why)) => Err(format!("{operation}: {why}")),
    }
}

/// The filter `STARLIGHTPDF_CASE` gives, `file:line` or a case's path, if any.
fn case_filter() -> Option<String> {
    env::var("STARLIGHTPDF_CASE").ok()
}

/// Each case line of `suites`, or only those `only` names by `file:line` or path, without its CR, with its
/// `file:line`, comments counted but skipped.
fn cases<'text>(suites: &[(&str, &'text str)], only: Option<&str>) -> Vec<(String, &'text str)> {
    let mut found = Vec::new();
    for &(name, text) in suites {
        for (raw, number) in text.split_terminator('\n').zip(1_u32..) {
            let line = raw.strip_suffix('\r').unwrap_or(raw);
            let position = format!("{name}:{number}");
            if !line.starts_with('#')
                && only.is_none_or(|case| case == position || line.split('\t').nth(1) == Some(case))
            {
                found.push((position, line));
            }
        }
    }
    found
}

/// Fails unless `operation` on `args` gives `expected`.
///
/// # Errors
///
/// If the call fails or gives other than `expected`.
fn check(operation: &str, args: &[&str], expected: &str) -> Result<(), String> {
    let actual = call(operation, args, expected)?;
    if actual == expected {
        Ok(())
    } else {
        Err(format!(
            "{operation}: expected '{expected}', got '{actual}'"
        ))
    }
}

/// A `cmaps=` value's names and paths; `None` for a pair without `@`.
fn cmaps(value: &str) -> Option<Vec<(String, String)>> {
    value
        .split(';')
        .map(|pair| {
            let (name, path) = pair.split_once('@')?;
            Some((String::from(name), String::from(path)))
        })
        .collect()
}

/// The color space `value` names: `DeviceGray`, `DeviceRGB`, `DeviceCMYK`, `ICCBased N`, or
/// `Indexed <base> <hival> <lookup as hex>` (ISO 32000-2:2020, 8.6).
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure for a color space the runner cannot read.
fn color_space(document: &Document, value: Option<Object>) -> Result<String, Failure> {
    let resolved = resolve(document, value)?;
    let Object::Array(items) = resolved else {
        return text(Some(resolved));
    };
    let mut operands = items.into_iter();
    let family = text(operands.next())?;
    match family.as_str() {
        "ICCBased" => {
            let profile = resolve(document, operands.next())?;
            Ok(format!("ICCBased {}", number(entry(profile, "N"))?))
        }
        "Indexed" => {
            let (Some(base), Some(high), Some(lookup)) =
                (operands.next(), operands.next(), operands.next())
            else {
                return Err(Failure::Case(String::from("Indexed takes 3 operands")));
            };
            let bytes = match lookup {
                Object::Reference(id) => stream_bytes(document, id, true)?,
                other @ (Object::Array(_)
                | Object::Dictionary(_)
                | Object::Name(_)
                | Object::Other(_)) => string_bytes(&text(Some(other))?)?,
            };
            Ok(format!(
                "Indexed {} {} {}",
                color_space(document, Some(base))?,
                number(Some(high))?,
                hex(&bytes)
            ))
        }
        _ => Ok(family),
    }
}

/// Fails unless `case` combines its keys as `family` allows.
///
/// Save options only with `saved` or `part=`, split options only with `part=`, impose options only with `imposed`, and
/// at most one of `saved`, `part=` and `imposed`.
///
/// # Errors
///
/// When `case` combines its keys otherwise.
fn combine(operation: &str, family: &str, case: &Case) -> Result<(), String> {
    let has = |key: &str| case.seen.iter().any(|seen| seen == key);
    if !matches!(
        family,
        "save" | "split" | "impose" | "create" | "draw_image" | "insert_blank_page"
    ) {
        let saved = has("saved");
        let part = has("part");
        let imposed = has("imposed");
        let lone = |keys: &[&str]| keys.iter().any(|&key| key != "allow_loss" && has(key));
        if [saved, part, imposed]
            .iter()
            .filter(|&&given| given)
            .count()
            > 1
            || lone(&SAVE) && !saved && !part
            || lone(&SPLIT) && !part
            || lone(&IMPOSE) && !imposed
            || has("allow_loss") && !saved && !part && !imposed
        {
            return Err(format!(
                "{operation}: save options need saved or part=, split options part=, impose options imposed, and \
                 one of them at most"
            ));
        }
    }
    Ok(())
}

/// `page`'s content, its streams decoded and joined by line feeds (ISO 32000-2:2020, 7.8.2).
///
/// # Errors
///
/// The failure of the first call that fails.
fn content(document: &Document, page: Object) -> Result<String, Failure> {
    let streams = match entry(page, "Contents") {
        Some(Object::Reference(id)) => vec![id],
        Some(Object::Array(items)) => items
            .into_iter()
            .filter_map(|item| match item {
                Object::Reference(id) => Some(id),
                Object::Array(_) | Object::Dictionary(_) | Object::Name(_) | Object::Other(_) => {
                    None
                }
            })
            .collect(),
        Some(Object::Dictionary(_) | Object::Name(_) | Object::Other(_)) | None => Vec::new(),
    };
    let mut found = Vec::new();
    for id in streams {
        found.extend(stream_bytes(document, id, true)?);
        found.push(b'\n');
    }
    Ok(String::from_utf8_lossy(&found).into_owned())
}

/// Creates a document with `case`'s version, inserts its pages, with `saved` saves with its `mode=` and reopens; gives
/// its version.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure for `mode=` without `saved` or if two saves differ.
fn created(case: &Case) -> Result<String, Failure> {
    let mut options = CreateOptions::default();
    options.version = case.save.version;
    let mut document = Document::create(policy(None)?.as_ref(), &options)?;
    for page in &case.pages {
        drop(document.insert_blank_page(page)?);
    }
    if has(case, "mode") && !has(case, "saved") {
        return Err(Failure::Case(String::from("mode= needs saved")));
    }
    if has(case, "saved") {
        let mut save = SaveOptions::default();
        save.mode = case.save.mode;
        document = reopen(twice(&document, &save, None, case)?, case)?;
    }
    let version = document.version()?;
    Ok(format!("{}.{}", version.major, version.minor))
}

/// A CR LF suite passes as its LF form does.
///
/// # Errors
///
/// If the CR LF suite fails.
#[test]
fn crlf_suite_matches_lf() -> Result<(), String> {
    run(
        &[(
            "s.tsv",
            "# c\r\nheader_version\ttests/corpus/header/version-1.7.pdf\t1.7\r\n",
        )],
        None,
    )
}

/// A case's real, `-?([0-9]+(\.[0-9]*)?|\.[0-9]+)`; `None` for anything else.
pub(crate) fn decimal(text: &str) -> Option<f64> {
    let unsigned = text.strip_prefix('-').unwrap_or(text);
    let (whole, fraction) = unsigned
        .split_once('.')
        .map_or((unsigned, None), |(head, tail)| (head, Some(tail)));
    let digits = |part: &str| part.bytes().all(|byte| byte.is_ascii_digit());
    let some = !whole.is_empty() || fraction.is_some_and(|tail| !tail.is_empty());
    if !some || !digits(whole) || !fraction.is_none_or(digits) {
        return None;
    }
    text.parse().ok()
}

/// `bytes` reopened with `case`'s options and saved unencrypted, if AES encrypts them.
///
/// # Errors
///
/// The failure of the first call that fails.
fn decrypted(bytes: &[u8], case: &Case) -> Result<Option<Vec<u8>>, PdfError> {
    let document = reopen(bytes.to_vec(), case)?;
    if !matches!(
        document.encryption()?.cipher,
        Cipher::Aes128 | Cipher::Aes256
    ) {
        return Ok(None);
    }
    let mut options = SaveOptions::default();
    options.cipher = Some(Cipher::Unencrypted);
    save_bytes(&document, &options, None).map(Some)
}

/// Appends a line of the SHA-256 of `bytes` to the file `STARLIGHTPDF_DIGESTS` names.
///
/// Only for the `save.tsv` case this thread runs, as `position[#N]\targuments\tdigest` with N counting its saves from
/// the second, and unless `document` saved `bytes` with `options` encrypted by AES or as its source was.
///
/// # Errors
///
/// The failure of [`Document::encryption`], or a case failure if the file cannot be written.
pub(crate) fn digest(
    document: &Document,
    options: &SaveOptions,
    bytes: &[u8],
) -> Result<(), Failure> {
    let Some(path) = env::var_os("STARLIGHTPDF_DIGESTS") else {
        return Ok(());
    };
    if SAVING.with_borrow(Option::is_none) {
        return Ok(());
    }
    let repeats = match options.cipher {
        Some(cipher) => matches!(cipher, Cipher::Rc4 | Cipher::Unencrypted),
        None => document.encryption()?.cipher == Cipher::Unencrypted,
    };
    if !repeats {
        return Ok(());
    }
    let line = SAVING.with_borrow_mut(|saving| {
        saving.as_mut().map_or_else(
            String::new,
            |&mut (ref position, ref args, ref mut count)| {
                *count = count.wrapping_add(1);
                let at = if *count == 1 {
                    String::new()
                } else {
                    format!("#{count}")
                };
                format!("{position}{at}\t{args}\t{}\n", sha256(bytes))
            },
        )
    });
    let _held = DIGESTS.lock().unwrap_or_else(PoisonError::into_inner);
    fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .and_then(|mut file| file.write_all(line.as_bytes()))
        .map_err(|err| Failure::Case(format!("{}: {err}", path.display())))
}

/// Each of `cases` whose expected value differs from an earlier one's of the same family and arguments, by
/// `file:line`, read as bytes or from a file.
fn disagreements(cases: &[(String, &str)]) -> Vec<String> {
    let mut failures = Vec::new();
    let mut first: HashMap<String, (&str, &str)> = HashMap::new();
    for &(ref position, line) in cases {
        let mut fields = line.split('\t');
        let (Some(operation), Some(expected)) = (fields.next(), fields.next_back()) else {
            continue;
        };
        let args: Vec<&str> = fields.collect();
        let family = operation
            .strip_suffix("_bytes")
            .or_else(|| operation.strip_suffix("_file"))
            .unwrap_or(operation);
        let earlier = first
            .entry(format!("{family}\t{}", args.join("\t")))
            .or_insert((position, expected));
        if earlier.1 != expected {
            failures.push(format!(
                "{position}: expects '{expected}', {} expects '{}'",
                earlier.0, earlier.1
            ));
        }
    }
    failures
}

/// Draws `path`'s image as `case` says, `draws=` times, on page `index=` of the PDF `on=` or else on a new
/// document's one page, saves, reopens and reads `read=`; `read=render` as [`draw::read`].
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure if a file cannot be read, two saves differ or the image cannot be read.
fn drawn(path: &str, case: &Case, expected: &str) -> Result<String, Failure> {
    let (document, page) = if let Some(on) = case.on.as_deref() {
        let document = open(&from_bytes(on)?, case)?;
        turned(&document, case)?;
        let mut options = PageOptions::default();
        options.index = case.index;
        let page = document.page(&options)?;
        (document, page)
    } else {
        let policy = policy(case.policy.as_ref())?;
        let document = Document::create(policy.as_ref(), &CreateOptions::default())?;
        let page = document.insert_blank_page(&case.page)?;
        turned(&document, case)?;
        (document, page)
    };
    let read = case.read.strip_prefix("form_").unwrap_or(&case.read);
    if !READS.contains(&read) && case.read != "render" {
        return Err(Failure::Case(format!(
            "draw_image cannot read {}",
            case.read
        )));
    }
    let image = from_bytes(path)?;
    let mask = case.mask.as_deref().map(from_bytes).transpose()?;
    for _ in 0..case.draws.max(1) {
        draw::attempt(&document, expected, || {
            page.draw_image(&image, mask.as_ref(), None, &case.draw)
        })?;
    }
    if case.read == "render" {
        return draw::read(&document, case.index, "render", None, expected);
    }
    let saved = reopen(twice(&document, &SaveOptions::default(), None, case)?, case)?;
    image_read(&saved, case.index, &case.read)
}

/// A page edit's number: a decimal with an optional exponent `e` and a signed integer, or `inf`, `-inf` or `nan`.
fn edit_number(text: &str) -> Option<f64> {
    match text {
        "inf" => Some(f64::INFINITY),
        "-inf" => Some(f64::NEG_INFINITY),
        "nan" => Some(f64::NAN),
        _ => {
            let (mantissa, exponent) = text.split_once('e').unwrap_or((text, "0"));
            let _: f64 = decimal(mantissa)?;
            let _: i32 = signed(exponent)?;
            text.parse().ok()
        }
    }
}

/// The page edit keys `family` takes besides its own.
fn edited(family: &str) -> &'static [&'static str] {
    if matches!(
        family,
        "object" | "rotation" | "boundary" | "size" | "warnings" | "user_space_matrix"
    ) {
        &EDITS
    } else {
        &[]
    }
}

/// The value of `key` in `dictionary`, if it is a dictionary holding it.
fn entry(dictionary: Object, key: &str) -> Option<Object> {
    let Object::Dictionary(entries) = dictionary else {
        return None;
    };
    entries
        .into_iter()
        .find(|pair| pair.0 == key)
        .map(|pair| pair.1)
}

/// Every case, or those the filter names, gives the same result when each document is opened and created under a
/// `cache_limit` of 1, unless the case sets one.
///
/// # Errors
///
/// If a suite file cannot be read, or a case fails or disagrees with another.
#[test]
fn every_case_gives_the_same_result_under_a_cache_limit_of_1() -> Result<(), String> {
    let suites = suites()?;
    let pairs: Vec<(&str, &str)> = suites
        .iter()
        .map(|pair| (pair.0.as_str(), pair.1.as_str()))
        .collect();
    let only = case_filter();
    if only.is_some() && cases(&pairs, only.as_deref()).is_empty() {
        return Ok(());
    }
    run_cases(&pairs, only.as_deref(), true)
}

/// Every `tests/corpus/optimize/gray-*.pdf` has a saved Gray render case expecting grey or an error code.
///
/// # Errors
///
/// If a directory or suite file cannot be read, or a gray file lacks such a case.
#[test]
fn every_gray_file_has_saved_render_case() -> Result<(), String> {
    let suites = suites()?;
    let pairs: Vec<(&str, &str)> = suites
        .iter()
        .map(|pair| (pair.0.as_str(), pair.1.as_str()))
        .collect();
    let dir = format!("{ROOT}/tests/corpus/optimize");
    let mut files = Vec::new();
    for entry in fs::read_dir(&dir).map_err(|err| format!("{dir}: {err}"))? {
        let path = entry.map_err(|err| format!("{dir}: {err}"))?.path();
        if path.extension() == Some(OsStr::new("pdf"))
            && let Some(name) = path.file_name().and_then(OsStr::to_str)
            && name.starts_with("gray-")
        {
            files.push(format!("tests/corpus/optimize/{name}"));
        }
    }
    files.sort();
    let paths: Vec<&str> = files.iter().map(String::as_str).collect();
    gray_covered(&pairs, &paths)
}

/// Every suite file has its test.
///
/// # Errors
///
/// If a suite file cannot be read or the suite files and tests differ.
#[test]
fn every_suite_file_has_its_test() -> Result<(), String> {
    let found: Vec<String> = suites()?.into_iter().map(|pair| pair.0).collect();
    let mut listed: Vec<String> = suite::TESTS.iter().map(|test| suite_name(test)).collect();
    listed.sort_unstable();
    if found == listed {
        Ok(())
    } else {
        Err(format!("suite files {found:?}, tests {listed:?}"))
    }
}

/// Bytes and file expectations agree across every suite file, as each file's test checks within it.
///
/// # Errors
///
/// If a suite file cannot be read or two expectations disagree.
#[test]
fn expectations_agree_across_files() -> Result<(), String> {
    let suites = suites()?;
    let pairs: Vec<(&str, &str)> = suites
        .iter()
        .map(|pair| (pair.0.as_str(), pair.1.as_str()))
        .collect();
    let failures = disagreements(&cases(&pairs, None));
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n"))
    }
}

/// A case's real as [`decimal`] reads it, or `inf`, `-inf` or `nan`; `None` for anything else.
fn extended(text: &str) -> Option<f64> {
    match text {
        "inf" => Some(f64::INFINITY),
        "-inf" => Some(f64::NEG_INFINITY),
        "nan" => Some(f64::NAN),
        _ => decimal(text),
    }
}

/// `error`'s code, followed by its known ` object=N` and ` offset=O` when `expected` gives either.
fn failed(error: &PdfError, expected: &str) -> String {
    let code = error.code().name();
    if !expected.split_once(' ').is_some_and(|(_, details)| {
        details.starts_with("object=") || details.starts_with("offset=")
    }) {
        return String::from(code);
    }
    let object = error
        .object_number()
        .map_or_else(String::new, |number| format!(" object={number}"));
    let offset = error
        .offset()
        .map_or_else(String::new, |offset| format!(" offset={offset}"));
    format!("{code}{object}{offset}")
}

/// The `Filter` names space-separated, or `none` (ISO 32000-2:2020, 7.4).
///
/// # Errors
///
/// A case failure for a filter that is not a name.
fn filter(value: Option<Object>) -> Result<String, Failure> {
    match value {
        None => Ok(String::from("none")),
        Some(Object::Array(names)) => Ok(names
            .into_iter()
            .map(|item| text(Some(item)))
            .collect::<Result<Vec<String>, Failure>>()?
            .join(" ")),
        Some(
            other @ (Object::Dictionary(_)
            | Object::Name(_)
            | Object::Other(_)
            | Object::Reference(_)),
        ) => text(Some(other)),
    }
}

/// A filter names a case; one naming none fails here, as each file's test passes a filter naming none of its cases.
///
/// # Errors
///
/// If a suite file cannot be read or the filter names no case.
#[test]
fn filter_names_a_case() -> Result<(), String> {
    let Some(case) = case_filter() else {
        return Ok(());
    };
    let suites = suites()?;
    let pairs: Vec<(&str, &str)> = suites
        .iter()
        .map(|pair| (pair.0.as_str(), pair.1.as_str()))
        .collect();
    if cases(&pairs, Some(&case)).is_empty() {
        Err(format!("no case matches {case}"))
    } else {
        Ok(())
    }
}

/// A filter runs only its case, or every case of its path; one matching no case fails.
///
/// # Errors
///
/// If the filtered run fails, a path runs other cases, or one matching no case does not fail so.
#[test]
fn filter_runs_only_its_case() -> Result<(), String> {
    let suite = [(
        "s.tsv",
        "# c\nheader_version\ttests/corpus/header/version-2.9.pdf\t1.7\nheader_version\ttests/corpus/header/version-1.7.pdf\t1.7\n",
    )];
    run(&suite, Some("s.tsv:3"))?;
    match run(&suite, Some("s.tsv:1")) {
        Err(error) if error == "no case matches s.tsv:1" => {}
        other => return Err(format!("{other:?}")),
    }
    // Every case fails, so the failures name exactly the cases run.
    let paths = [(
        "p.tsv",
        "header_version\ttests/corpus/header/version-2.9.pdf\t1.7\nopen_bytes\ttests/corpus/header/version-1.7.pdf\tInvalidHeader\nheader_version\ttests/corpus/header/version-1.7.pdf\t2.0\ndraw_image\ttests/corpus/images/baseline-rgb.jpg\ton=tests/corpus/header/version-1.7.pdf\tread=size\tNope\n",
    )];
    let ran: Vec<String> = run(&paths, Some("tests/corpus/header/version-1.7.pdf")).map_or_else(
        |error| {
            error
                .lines()
                .map(|line| String::from(line.split_once(": ").map_or(line, |pair| pair.0)))
                .collect()
        },
        |()| Vec::new(),
    );
    if ran != ["p.tsv:2", "p.tsv:3"] {
        return Err(format!("{ran:?}"));
    }
    match run(&paths, Some("tests/corpus/header/empty.pdf")) {
        Err(error) if error == "no case matches tests/corpus/header/empty.pdf" => Ok(()),
        other => Err(format!("{other:?}")),
    }
}

/// A source over the bytes of the file at `path`.
///
/// # Errors
///
/// A case failure when the file cannot be read.
fn from_bytes(path: &str) -> Result<Source, Failure> {
    let file = format!("{ROOT}/{path}");
    let mut options = BytesSourceOptions::default();
    options.bytes =
        Arc::new(fs::read(&file).map_err(|err| Failure::Case(format!("{file}: {err}")))?);
    Ok(Source::from_bytes(&options)?)
}

/// Fails naming each of `files` that no saved Gray render case in `suites` covers expecting grey or an error code
/// (ISO 32000-2:2020, 10.4.2.2), or, of [`GRAY_KEPT`], expecting `same` or `same~T`.
///
/// # Errors
///
/// When one of `files` is not covered.
fn gray_covered(suites: &[(&str, &str)], files: &[&str]) -> Result<(), String> {
    let mut covered = BTreeSet::new();
    for &(_, text) in suites {
        for raw in text.split_terminator('\n') {
            let fields: Vec<&str> = raw.strip_suffix('\r').unwrap_or(raw).split('\t').collect();
            if let &[operation, path, ref args @ .., expected] = fields.as_slice()
                && matches!(operation, "render_bytes" | "render_file")
                && args.contains(&"saved")
                && args.contains(&"color_space=Gray")
                && if GRAY_KEPT.contains(&path) {
                    expected == "same" || within(expected, "same")
                } else {
                    within(expected, "grey")
                        || expected.starts_with(|character: char| character.is_ascii_uppercase())
                            && expected.bytes().all(|byte| byte.is_ascii_alphanumeric())
                }
            {
                let _new: bool = covered.insert(path);
            }
        }
    }
    let missing: Vec<&str> = files
        .iter()
        .copied()
        .filter(|file| !covered.contains(file))
        .collect();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "no saved Gray render case expecting grey or a code: {}",
            missing.join(" ")
        ))
    }
}

/// A Gray file whose only saved Gray render case expects `same`, or whose Gray render is not saved, fails coverage.
///
/// # Errors
///
/// If the covered files fail or the uncovered one is not named alone.
#[test]
fn gray_file_without_saved_render_case_fails() -> Result<(), String> {
    let files = [
        "tests/corpus/optimize/gray-a.pdf",
        "tests/corpus/optimize/gray-b.pdf",
        "tests/corpus/optimize/gray-c.pdf",
    ];
    let suite = [(
        "render.tsv",
        "render_bytes\ttests/corpus/optimize/gray-a.pdf\tsaved\tcolor_space=Gray\tgrey~2\nrender_file\ttests/corpus/optimize/gray-b.pdf\tsaved\tcolor_space=Gray\tLimitExceeded\nrender_bytes\ttests/corpus/optimize/gray-c.pdf\tsaved\tcolor_space=Gray\tsame\nrender_bytes\ttests/corpus/optimize/gray-c.pdf\tcolor_space=Gray\tgrey~2\n",
    )];
    gray_covered(&suite, &files[..2])?;
    match gray_covered(&suite, &files) {
        Err(error)
            if error.contains("gray-c.pdf")
                && !error.contains("gray-a.pdf")
                && !error.contains("gray-b.pdf") =>
        {
            Ok(())
        }
        other => Err(format!("{other:?}")),
    }
}

/// Whether `case` gives `key`.
fn has(case: &Case, key: &str) -> bool {
    case.seen.iter().any(|seen| seen == key)
}

/// `bytes` as lowercase hex.
fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .try_fold(String::new(), |mut text, byte| {
            write!(text, "{byte:02x}").map(|()| text)
        })
        .unwrap_or_default()
}

/// The ICC profile `value`'s color space holds, directly or as an `Indexed` base, if any.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure if `value` is missing or an object cannot be parsed.
fn icc(document: &Document, value: Option<Object>) -> Result<Option<ObjectId>, Failure> {
    let Object::Array(items) = resolve(document, value)? else {
        return Ok(None);
    };
    let mut operands = items.into_iter();
    let family = operands.next().map(|item| text(Some(item))).transpose()?;
    match (family.as_deref(), operands.next()) {
        (Some("ICCBased"), Some(Object::Reference(id))) => Ok(Some(id)),
        (Some("Indexed"), base) => icc(document, base),
        _ => Ok(None),
    }
}

/// `id=`'s comma list of object numbers and generations; `None` when bad.
fn ids(value: &str) -> Option<Vec<ObjectId>> {
    value
        .split(',')
        .map(|entry| {
            let (number, generation) = entry.split_once(' ')?;
            let mut id = ObjectId::default();
            id.number = integer(number)?;
            id.generation = integer(generation)?;
            Some(id)
        })
        .collect()
}

/// What `read` gives of the image the last `Do` paints on kid `index` of `document`'s root page tree node; `form_` and a
/// read, what [`images::form`] gives of the form it paints.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure if the page paints no image the runner can read.
fn image_read(document: &Document, index: u32, read: &str) -> Result<String, Failure> {
    let page = kid(document, index)?;
    let paints = painted(&content(document, page.clone())?, IDENTITY)?;
    let Some(&(ref label, ctm)) = paints.last() else {
        return Err(Failure::Case(String::from("no Do in the page's content")));
    };
    let id = xobject(document, page, label)?;
    if let Some(way) = read.strip_prefix("form_") {
        return images::form(document, id, way, ctm);
    }
    let ctms: Vec<String> = paints.iter().map(|paint| shown(paint.1)).collect();
    image_value(document, id, read, Some(&ctms.join(";")))
}

/// What `read` gives of the image `id`; `matrix` is `ctm`, which only a drawn image has.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure if `id` is not an image `XObject` or a needed entry is missing or of the wrong type.
fn image_value(
    document: &Document,
    id: ObjectId,
    read: &str,
    ctm: Option<&str>,
) -> Result<String, Failure> {
    let image = object_at(document, id)?;
    if !matches!(entry(image.clone(), "Subtype"), Some(Object::Name(subtype)) if subtype == "Image")
    {
        return Err(Failure::Case(format!(
            "{} {} is not an image XObject",
            id.number, id.generation
        )));
    }
    let field = |key: &str| entry(image.clone(), key);
    let digest = |found: Option<Object>, decode: bool| -> Result<String, Failure> {
        match found {
            Some(Object::Reference(at)) => Ok(sha256(&stream_bytes(document, at, decode)?)),
            Some(Object::Array(_) | Object::Dictionary(_) | Object::Name(_) | Object::Other(_))
            | None => Ok(String::from("none")),
        }
    };
    match read {
        "matrix" => ctm
            .map(String::from)
            .ok_or_else(|| Failure::Case(String::from("only a drawn image reads matrix"))),
        "decode" => match field("Decode") {
            Some(Object::Array(items)) => Ok(items
                .into_iter()
                .map(|item| number(Some(item)))
                .collect::<Result<Vec<String>, Failure>>()?
                .join(" ")),
            Some(
                Object::Dictionary(_) | Object::Name(_) | Object::Other(_) | Object::Reference(_),
            ) => Err(Failure::Case(String::from("Decode is not an array"))),
            None => Ok(String::from("none")),
        },
        "size" => Ok(format!(
            "{} {}",
            number(field("Width"))?,
            number(field("Height"))?
        )),
        "bits" => number(field("BitsPerComponent")),
        "color_space" => color_space(document, field("ColorSpace")),
        "filter" => filter(field("Filter")),
        "raw_sha256" => Ok(sha256(&stream_bytes(document, id, false)?)),
        "samples_sha256" => Ok(sha256(&stream_bytes(document, id, true)?)),
        "mask_samples_sha256" => digest(field("SMask"), true),
        "mask_raw_sha256" => digest(field("SMask"), false),
        "mask_size" => match field("SMask") {
            Some(Object::Reference(at)) => {
                let mask = object_at(document, at)?;
                Ok(format!(
                    "{} {}",
                    number(entry(mask.clone(), "Width"))?,
                    number(entry(mask, "Height"))?
                ))
            }
            Some(Object::Array(_) | Object::Dictionary(_) | Object::Name(_) | Object::Other(_))
            | None => Ok(String::from("none")),
        },
        _ => digest(
            icc(document, field("ColorSpace"))?.map(Object::Reference),
            true,
        ),
    }
}

/// `document` imposed as `case` says, letting `cancel=` progress calls through when given; gives each sheet's
/// `MediaBox` as [`sheets`] reads them.
///
/// # Errors
///
/// As [`sheets`].
fn imposed(document: &Document, case: &Case) -> Result<String, Failure> {
    let counted = case.cancel.map(After::new);
    let stop = counted.as_ref().map(|after| -> &dyn Progress { after });
    Ok(boxes(&sheets(document, case, stop)?)?)
}

/// Creates a document, inserts `case`'s pages, saves, reopens and gives each page's `MediaBox`.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure if two saves differ.
fn inserted(case: &Case) -> Result<String, Failure> {
    let document = Document::create(policy(None)?.as_ref(), &CreateOptions::default())?;
    for options in &case.pages {
        drop(document.insert_blank_page(options)?);
    }
    let saved = reopen(twice(&document, &SaveOptions::default(), None, case)?, case)?;
    Ok(boxes(&saved)?)
}

/// Reads `family`'s value of `document`; with `closed`, closes it right before the read call.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure if `case` is wrong for `family` or the runner cannot read the value.
fn inspect(family: &str, case: &Case, document: &Document) -> Result<String, Failure> {
    if case.ids.len() > 1 && !matches!(family, "warnings" | "dropped_warnings") {
        return Err(Failure::Case(format!("{family} takes one id=")));
    }
    if matches!(
        family,
        "page" | "page_id" | "boundary" | "rotation" | "size" | "user_space_matrix"
    ) {
        return paged(family, case, document);
    }
    // `warnings` and `dropped_warnings` close after their reads, `object` and `stream_data` after reaching the object.
    if matches!(
        family,
        "page_count" | "catalog" | "version" | "has_changes" | "encryption" | "info" | "close"
    ) {
        shut(case, document)?;
    }
    match family {
        "page_count" => Ok(document.page_count()?.to_string()),
        "catalog" => {
            let id = document.catalog()?;
            Ok(format!("{} {}", id.number, id.generation))
        }
        "version" => {
            let version = document.version()?;
            Ok(format!("{}.{}", version.major, version.minor))
        }
        "has_changes" => Ok(document.has_changes()?.to_string()),
        "close" => {
            document.close(&CloseOptions::default())?;
            Ok(String::from("ok"))
        }
        "object" => {
            let mut options = object(case);
            match (has(case, "id"), has(case, "path")) {
                (true, false) => {}
                (false, true) => options.id = reached(document, &case.path)?,
                (true, true) | (false, false) => {
                    return Err(Failure::Case(String::from("object takes id= or path=")));
                }
            }
            shut(case, document)?;
            Ok(document.object(&options)?)
        }
        "stream_data" => streamed(document, case),
        "image" => {
            if !READS.contains(&case.read.as_str()) {
                return Err(Failure::Case(format!("image cannot read {}", case.read)));
            }
            let id = match (has(case, "name"), has(case, "path")) {
                (true, false) => xobject(document, kid(document, case.index)?, &case.name)?,
                (false, true) => reached(document, &case.path)?,
                (true, true) | (false, false) => {
                    return Err(Failure::Case(String::from("image takes name= or path=")));
                }
            };
            image_value(document, id, &case.read, None)
        }
        "encryption" => {
            let encryption = document.encryption()?;
            let denied: Vec<&str> = encryption
                .restrictions
                .iter()
                .map(|&permission| name(&PERMISSIONS, permission))
                .collect();
            Ok(format!(
                "{} {} {}",
                name(&CIPHERS, encryption.cipher),
                encryption.certificate,
                if denied.is_empty() {
                    String::from("none")
                } else {
                    denied.join(",")
                }
            ))
        }
        "info" => {
            let info = document.info_dictionary()?;
            let value = match case.key.as_str() {
                "author" => info.author,
                "created" => info.created,
                "creator" => info.creator,
                "keywords" => info.keywords,
                "modified" => info.modified,
                "producer" => info.producer,
                "subject" => info.subject,
                _ => info.title,
            };
            Ok(if value.is_empty() {
                String::from("none")
            } else {
                value
            })
        }
        "warnings" | "dropped_warnings" => warnings(family, case, document),
        // `open`.
        _ => Ok(String::from("ok")),
    }
}

/// A case's integer, `[0-9]+` up to 2^53 - 1, which every runner's language holds exactly.
///
/// `None` for anything else or outside `T`, the type the core takes, so that no runner passes the core a value it
/// cannot hold.
pub(crate) fn integer<T>(text: &str) -> Option<T>
where
    T: TryFrom<u64>,
{
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let value: u64 = text.parse().ok()?;
    T::try_from(value)
        .ok()
        .filter(|_fits| value < 1_u64 << 53_u32)
}

/// The keys `family` takes, then those it needs; `None` for an unknown family.
fn keys(family: &str) -> Option<(Vec<&'static str>, &'static [&'static str])> {
    let (own, needs): (&[&str], &[&str]) = match family {
        "open" => (&[], &[]),
        "page_count" | "catalog" | "encryption" | "version" | "close" => (&["closed"], &[]),
        "has_changes" => {
            return Some((
                [
                    OPEN.as_slice(),
                    &SET_INFO,
                    &["closed", "saved", "part"],
                    &SAVE,
                    &SPLIT,
                ]
                .concat(),
                &[],
            ));
        }
        "object" => (&["closed", "id", "path"], &[]),
        "stream_data" => (
            &[
                "closed",
                "id",
                "decode",
                "filter",
                "find",
                "inflate",
                "path",
                "prefix",
                "sfnt_checksums",
                "sha256",
                "unlzw",
            ],
            &[],
        ),
        "image" => (&["index", "name", "path", "read"], &["read"]),
        "page" | "page_id" | "rotation" | "user_space_matrix" => {
            (&["index", "closed", "counted"], &["index"])
        }
        "boundary" => (&["index", "box", "closed", "counted"], &["index", "box"]),
        "size" => (
            &["index", "closed", "counted", "details", "read"],
            &["index"],
        ),
        "warnings" => (&["id", "closed", "decode", "details"], &[]),
        "dropped_warnings" => (&["id", "closed"], &[]),
        "info" => {
            return Some((
                [
                    OPEN.as_slice(),
                    &["key", "closed", "saved", "part"],
                    &SET_INFO,
                    &SAVE,
                    &SPLIT,
                ]
                .concat(),
                &["key"],
            ));
        }
        "save" => {
            return Some((
                [
                    OPEN.as_slice(),
                    &SAVE,
                    &SET_INFO,
                    &EDITS,
                    &["closed", "read"],
                ]
                .concat(),
                &[],
            ));
        }
        "split" => return Some(([OPEN.as_slice(), &SPLIT, &["closed"]].concat(), &[])),
        "impose" => return Some(([OPEN.as_slice(), &IMPOSE, &["cancel"]].concat(), &[])),
        "insert_blank_page" => return Some((vec!["page"], &[])),
        "create" => return Some((vec!["mode", "page", "saved", "version"], &[])),
        "draw_image" => return Some((DRAW.into_iter().chain(EDITS).collect(), &["read"])),
        _ => return None,
    };
    Some((
        [
            OPEN.as_slice(),
            own,
            &["saved", "part"],
            &SAVE,
            &SPLIT,
            edited(family),
            &IMPOSED,
        ]
        .concat(),
        needs,
    ))
}

/// Kid `index` of `document`'s root page tree node.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure if the kid or an entry on the way is missing or an object cannot be parsed.
fn kid(document: &Document, index: u32) -> Result<Object, Failure> {
    let catalog = object_at(document, document.catalog()?)?;
    let pages = resolve(document, entry(catalog, "Pages"))?;
    let kid = match resolve(document, entry(pages, "Kids"))? {
        Object::Array(items) => items
            .into_iter()
            .nth(usize::try_from(index).unwrap_or(usize::MAX)),
        Object::Dictionary(_) | Object::Name(_) | Object::Other(_) | Object::Reference(_) => None,
    };
    resolve(document, kid)
}

/// The value `names` gives `text`.
fn lookup<T>(names: &[(T, &str)], text: &str) -> Option<T>
where
    T: Copy,
{
    names.iter().find(|pair| pair.1 == text).map(|pair| pair.0)
}

/// The values `names` gives the comma-separated `text`; empty for empty text.
fn lookups<T>(names: &[(T, &str)], text: &str) -> Option<Vec<T>>
where
    T: Copy,
{
    if text.is_empty() {
        return Some(Vec::new());
    }
    text.split(',').map(|item| lookup(names, item)).collect()
}

/// The value `names` gives `value`, or `unknown`.
fn name<T>(names: &[(T, &'static str)], value: T) -> &'static str
where
    T: Copy + PartialEq,
{
    names
        .iter()
        .find(|pair| pair.0 == value)
        .map_or("unknown", |pair| pair.1)
}

/// Fails unless `result` is an error naming exactly `positions`.
///
/// # Errors
///
/// If `result` is `Ok` or names other positions.
fn names(result: Result<(), String>, positions: &[&str]) -> Result<(), String> {
    let error = result.err().ok_or("accepted")?;
    let named: BTreeSet<&str> = error
        .split(|character: char| !(character.is_alphanumeric() || "._-:".contains(character)))
        .map(|token| token.trim_end_matches(':'))
        .filter(|token| {
            token.rsplit_once(':').is_some_and(|(file, line)| {
                Path::new(file).extension() == Some(OsStr::new("tsv"))
                    && !line.is_empty()
                    && line.bytes().all(|byte| byte.is_ascii_digit())
            })
        })
        .collect();
    if named == positions.iter().copied().collect() {
        Ok(())
    } else {
        Err(format!("named {named:?}, not {positions:?}, in: {error}"))
    }
}

/// Each failing case is named by its suite file and line, comments counted.
///
/// # Errors
///
/// If the run's error does not name exactly the failing cases.
#[test]
fn names_every_failing_case() -> Result<(), String> {
    names(
        run(
            &[
                (
                    "a.tsv",
                    "# c\nheader_version\ttests/corpus/header/version-1.7.pdf\t1.7\nheader_version\ttests/corpus/header/version-2.9.pdf\t1.7\n",
                ),
                ("b.tsv", "open_bytes\ttests/corpus/header/empty.pdf\tok\n"),
            ],
            None,
        ),
        &["a.tsv:3", "b.tsv:1"],
    )
}

/// The number `value` holds, as the shortest decimal that round-trips.
///
/// # Errors
///
/// A case failure if `value` is not a number.
fn number(value: Option<Object>) -> Result<String, Failure> {
    let token = text(value)?;
    token
        .parse::<f64>()
        .map(|parsed| parsed.to_string())
        .map_err(|_err| Failure::Case(format!("not a number: {token}")))
}

/// Options for reading `case`'s object.
fn object(case: &Case) -> ObjectOptions {
    let mut options = ObjectOptions::default();
    options.id = case.id;
    options
}

/// The object `id`, parsed.
///
/// # Errors
///
/// The failure of [`Document::object`], or a case failure if its syntax cannot be parsed.
fn object_at(document: &Document, id: ObjectId) -> Result<Object, Failure> {
    let mut options = ObjectOptions::default();
    options.id = id;
    let syntax = document.object(&options)?;
    let words = tokens(&syntax);
    let refs: Vec<&str> = words.iter().map(String::as_str).collect();
    parse_object(&refs)
        .map(|pair| pair.0)
        .ok_or_else(|| Failure::Case(format!("cannot parse {syntax}")))
}

/// Opens `source` with `case`'s options.
///
/// # Errors
///
/// [`ErrorCode::InvalidArgument`] for a limit of 0 or a `depth_limit` over 1,024; else as [`Document::open`]: [`ErrorCode::InvalidHeader`], [`ErrorCode::InvalidPassword`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::Unsupported`].
fn open(source: &Source, case: &Case) -> Result<Document, PdfError> {
    open_with(source, case, &case.password)
}

/// Opens `source` with `case`'s options but `password`.
///
/// # Errors
///
/// As [`open`].
fn open_with(source: &Source, case: &Case, password: &str) -> Result<Document, PdfError> {
    let policy = policy(case.policy.as_ref())?;
    let mut options = OpenOptions::default();
    for pair in &case.cmaps {
        let mut file = FileSourceOptions::default();
        file.file = PathBuf::from(format!("{ROOT}/{}", pair.1));
        options.cmap_names.push(pair.0.clone());
        options.cmaps.push(Source::from_file(&file)?);
    }
    options.password = String::from(password);
    options.strict = case.strict;
    Document::open(source, policy.as_ref(), &options)
}

/// Reads the page family `family`'s value of page `index=` of `document`, with `counted` after counting its pages; with
/// `closed`, closes it right before the read call, after getting the page but for `page`.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure if `size` cannot read `case`'s `read=`.
fn paged(family: &str, case: &Case, document: &Document) -> Result<String, Failure> {
    if has(case, "counted") {
        let _: u32 = document.page_count()?;
    }
    let mut options = PageOptions::default();
    options.index = case.index;
    if family == "page" {
        shut(case, document)?;
        return Ok(document.page(&options).map(|_page| String::from("ok"))?);
    }
    let page = document.page(&options)?;
    shut(case, document)?;
    match family {
        "page_id" => {
            let id = page.id()?;
            Ok(format!("{} {}", id.number, id.generation))
        }
        "boundary" => {
            let mut boundary = BoundaryOptions::default();
            boundary.kind = case.kind;
            Ok(rect(page.boundary(&boundary)?))
        }
        "size" => {
            let listed = case.read == "warnings";
            if !listed && (has(case, "read") || has(case, "details")) {
                return Err(Failure::Case(String::from(
                    "size takes read=warnings, and details only with it",
                )));
            }
            let size = page.size()?;
            if listed {
                return warnings("warnings", case, document);
            }
            Ok(format!("{} {}", size.width, size.height))
        }
        "user_space_matrix" => {
            let matrix = page.user_space_matrix()?;
            Ok([
                matrix.m11, matrix.m12, matrix.m21, matrix.m22, matrix.dx, matrix.dy,
            ]
            .map(round)
            .join(" "))
        }
        // `rotation`.
        _ => Ok(page.rotation()?.to_string()),
    }
}

/// The name each `Do` in `content` paints and the CTM in effect at it, which starts as `current`.
///
/// The CTM is the product of every `cm` in effect (ISO 32000-2:2020, 8.3.4, 8.4.4).
///
/// # Errors
///
/// A case failure for a bad `cm` or `Do`, or no `Do`.
fn painted(content: &str, mut current: [f64; 6]) -> Result<Vec<(String, [f64; 6])>, Failure> {
    let mut states: Vec<[f64; 6]> = Vec::new();
    let mut operands: Vec<String> = Vec::new();
    let mut found = Vec::new();
    for token in tokens(content) {
        match token.as_str() {
            "q" => states.push(current),
            "Q" => current = states.pop().unwrap_or(current),
            "cm" => current = within_ctm(&operands, current)?,
            "Do" => {
                let label = operands
                    .last()
                    .and_then(|operand| operand.strip_prefix('/'))
                    .ok_or_else(|| Failure::Case(String::from("Do takes a name")))?;
                found.push((String::from(label), current));
            }
            _ => {}
        }
        let first = token.chars().next().unwrap_or(' ');
        if first.is_ascii_alphabetic() || first == '\'' || first == '"' {
            operands.clear();
        } else {
            operands.push(token);
        }
    }
    if found.is_empty() {
        return Err(Failure::Case(String::from("no Do in the content")));
    }
    Ok(found)
}

/// Parses `args`, accepting only the keys in `takes`, each once but `page=` and the page edits.
///
/// # Errors
///
/// For a key not in `takes`, a flag with a value or another key without one, a repeated key or a bad value.
fn parse(operation: &str, takes: &[&str], args: &[&str]) -> Result<Case, String> {
    let mut case = Case::default();
    for &arg in args {
        let (key, value) = arg.split_once('=').unwrap_or((arg, ""));
        let bad = || format!("{operation}: bad argument '{arg}'");
        // `cancel=N` is `cancel` letting N progress calls through.
        let counted =
            key == "cancel" && !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit());
        if !takes.contains(&key)
            || FLAGS.contains(&key) == arg.contains('=') && !counted
            || key != "page" && !EDITS.contains(&key) && case.seen.iter().any(|seen| seen == key)
        {
            return Err(bad());
        }
        case.seen.push(String::from(key));
        set(&mut case, key, value).ok_or_else(bad)?;
    }
    Ok(case)
}

/// The first object of `tokens` and the tokens after it.
fn parse_object<'tokens>(
    tokens: &'tokens [&'tokens str],
) -> Option<(Object, &'tokens [&'tokens str])> {
    let (&first, mut rest) = tokens.split_first()?;
    match first {
        "<<" => {
            let mut entries = Vec::new();
            loop {
                let (&key, after) = rest.split_first()?;
                if key == ">>" {
                    return Some((Object::Dictionary(entries), after));
                }
                let (value, next) = parse_object(after)?;
                entries.push((String::from(key.strip_prefix('/')?), value));
                rest = next;
            }
        }
        "[" => {
            let mut items = Vec::new();
            loop {
                if let Some((&"]", after)) = rest.split_first() {
                    return Some((Object::Array(items), after));
                }
                let (value, next) = parse_object(rest)?;
                items.push(value);
                rest = next;
            }
        }
        _ => {
            if let Some(name) = first.strip_prefix('/') {
                return Some((Object::Name(String::from(name)), rest));
            }
            if let Some((&generation, tail)) = rest.split_first()
                && let Some((&"R", after)) = tail.split_first()
                && let (Some(number), Some(parsed)) = (integer(first), integer(generation))
            {
                let mut id = ObjectId::default();
                id.number = number;
                id.generation = parsed;
                return Some((Object::Reference(id), after));
            }
            Some((Object::Other(String::from(first)), rest))
        }
    }
}

/// The one argument, a path from the repository root, resolved.
///
/// # Errors
///
/// Unless there is one argument.
fn path(operation: &str, args: &[&str]) -> Result<String, String> {
    let [relative] = *args else {
        return Err(format!("{operation} takes 1 argument, got {}", args.len()));
    };
    Ok(format!("{ROOT}/{relative}"))
}

/// Opens the file at `relative`, with `file` as a file source, and performs `family` on it.
///
/// It opens with `case`'s options, edits, and performs `family`, after `saved` or `part=` on the document saved with its
/// save options, after `imposed` on [`sheets`]; with `closed`, a save or split closes it first.
///
/// Without rendering, a save that needs it must fail `CapabilityMissing` with the document unchanged, and gives
/// `expected`.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure if `case` is wrong for `family` or a check of the runner fails.
fn perform(
    family: &str,
    case: &Case,
    relative: &str,
    file: bool,
    expected: &str,
) -> Result<String, Failure> {
    let found = source(relative, file).map_err(Failure::Case)??;
    let document = open(&found, case)?;
    if case.seen.iter().any(|key| SET_INFO.contains(&key.as_str())) {
        document.set_info_dictionary(&case.info)?;
    }
    turned(&document, case)?;
    let saving = family == "save" || has(case, "saved") || has(case, "part");
    if saving && !cfg!(feature = "rendering") && optimize::needs_rendering(&case.save) {
        return optimize::without_rendering(&document, &case.save, expected);
    }
    if matches!(family, "save" | "split") {
        shut(case, &document)?;
    }
    match family {
        "save" if has(case, "read") => {
            return match case.read.as_str() {
                "size" => optimize::size(&document, &case.save, case.cancel, expected),
                "layout" => optimize::layout(&twice(&document, &case.save, case.cancel, case)?),
                "update" => {
                    let path = format!("{ROOT}/{relative}");
                    let before =
                        fs::read(&path).map_err(|err| Failure::Case(format!("{path}: {err}")))?;
                    optimize::update(&before, &twice(&document, &case.save, case.cancel, case)?)
                }
                "warnings" => {
                    render::within_render(&document, &open(&found, case)?, case, expected)
                }
                other => Err(Failure::Case(format!("save cannot read {other}"))),
            };
        }
        "save" => {
            let sink = Sink::in_memory(&MemorySinkOptions::default())?;
            let counted = case.cancel.map(After::onward);
            let stop = counted.as_ref().map(|after| -> &dyn Progress { after });
            let report = document.save(&sink, stop, &case.save)?;
            digest(&document, &case.save, &sink.take_bytes()?)?;
            return Ok(if report.broken_signatures.is_empty() {
                String::from("ok")
            } else {
                report.broken_signatures.join(",")
            });
        }
        "impose" => return imposed(&document, case),
        "split" => {
            let parts = document.split(&case.split)?;
            let mut counts = Vec::new();
            while let Some(part) = parts.next()? {
                counts.push(part.page_count()?.to_string());
            }
            return Ok(if counts.is_empty() {
                String::from("none")
            } else {
                counts.join(" ")
            });
        }
        _ => {}
    }
    if has(case, "saved") {
        let bytes = twice(&document, &case.save, case.cancel, case)?;
        return inspect(family, case, &reopen(bytes, case)?);
    }
    if has(case, "imposed") {
        return inspect(family, case, &sheets(&document, case, None)?);
    }
    if let Some(index) = case.part {
        let part = picked(&document, case, index)?;
        let mut options = case.save.clone();
        // There it is the split's.
        options.allow_loss = false;
        let bytes = twice(&part, &options, case.cancel, case)?;
        return inspect(family, case, &reopen(bytes, case)?);
    }
    inspect(family, case, &document)
}

/// Part `index` of `document` split as `case` says.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure if there is no part `index`.
fn picked(document: &Document, case: &Case, index: u32) -> Result<Document, Failure> {
    let parts = document.split(&case.split)?;
    let missing = || Failure::Case(format!("no part {index}"));
    for _ in 0..index {
        drop(parts.next()?.ok_or_else(missing)?);
    }
    parts.next()?.ok_or_else(missing)
}

/// The resource policy of the options `given`; while [`LIMITED`] with a `cache_limit` of 1 unless they set one.
///
/// # Errors
///
/// As [`ResourcePolicy::new`].
pub(crate) fn policy(
    given: Option<&ResourcePolicyOptions>,
) -> Result<Option<ResourcePolicy>, PdfError> {
    let mut options = given.cloned();
    if LIMITED.get() {
        let limits = options.get_or_insert_default();
        limits.cache_limit = limits.cache_limit.or(Some(1));
    }
    options.as_ref().map(ResourcePolicy::new).transpose()
}

/// The object `path`, `/`-separated keys and array indices, reaches from the catalog through
/// the references on the way.
///
/// Its last step must be a reference, followed through references to references (7.3.10) eight at most.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure if a step is missing or the path does not end at a reference.
fn reached(document: &Document, path: &str) -> Result<ObjectId, Failure> {
    let missing = |step: &str| Failure::Case(format!("path {path}: no {step}"));
    let mut value = Object::Reference(document.catalog()?);
    for step in path.split('/') {
        value = match resolve(document, Some(value))? {
            Object::Array(items) => integer::<usize>(step).and_then(|at| items.into_iter().nth(at)),
            dictionary @ Object::Dictionary(_) => entry(dictionary, step),
            Object::Name(_) | Object::Other(_) | Object::Reference(_) => None,
        }
        .ok_or_else(|| missing(step))?;
    }
    let Object::Reference(mut id) = value else {
        return Err(missing("reference at its end"));
    };
    for _hop in 0_u8..8_u8 {
        let Object::Reference(next) = object_at(document, id)? else {
            break;
        };
        id = next;
    }
    Ok(id)
}

/// The bytes of the file the one argument names.
///
/// # Errors
///
/// Unless there is one argument, naming a file that can be read.
fn read(operation: &str, args: &[&str]) -> Result<Vec<u8>, String> {
    let file = path(operation, args)?;
    fs::read(&file).map_err(|err| format!("{file}: {err}"))
}

/// `rect` as `x y width height`.
fn rect(rect: Rect) -> String {
    format!("{} {} {} {}", rect.x, rect.y, rect.width, rect.height)
}

/// A successful redaction case whose mark misses a `SECRET` word fails (ISO 32000-2:2020, 12.5.6.23).
///
/// # Errors
///
/// Unless the case fails and is the only one named.
#[cfg(feature = "rendering")]
#[test]
fn redaction_leaving_secret_outside_marks_fails() -> Result<(), String> {
    let case = "redact_bytes\ttests/corpus/redact/text-embedded.pdf\tmarks=0@10,10,20,20";
    names(
        run(
            &[(
                "s.tsv",
                &format!("{case}\tread=text\tbytes=53454352455442\tpresent\n"),
            )],
            None,
        ),
        &["s.tsv:1"],
    )
}

/// Succeeds only when `suite` fails.
///
/// # Errors
///
/// When `suite` passes.
fn rejects(suite: &str) -> Result<(), String> {
    match run(&[("s.tsv", suite)], None) {
        Ok(()) => Err(format!("accepted {suite}")),
        Err(_) => Ok(()),
    }
}

/// Bytes and file expectations for one corpus file must agree; both lines are named.
///
/// # Errors
///
/// Unless the run fails naming exactly the four lines.
#[test]
fn rejects_expectations_that_differ_by_source() -> Result<(), String> {
    names(
        run(
            &[
                (
                    "open.tsv",
                    "open_bytes\ttests/corpus/header/version-1.7.pdf\tok\nopen_file\ttests/corpus/header/version-1.7.pdf\tInvalidHeader\n",
                ),
                (
                    "page_count.tsv",
                    "page_count_bytes\ttests/corpus/page-count/one-page.pdf\t1\npage_count_file\ttests/corpus/page-count/one-page.pdf\t2\n",
                ),
            ],
            None,
        ),
        &[
            "open.tsv:1",
            "open.tsv:2",
            "page_count.tsv:1",
            "page_count.tsv:2",
        ],
    )
}

/// Opens the saved `bytes` with `case`'s options and `saved_password=`, else `password=`.
///
/// # Errors
///
/// [`ErrorCode::InvalidArgument`] for a limit of 0 or a `depth_limit` over 1,024; else as [`Document::open`]: [`ErrorCode::InvalidHeader`], [`ErrorCode::InvalidPassword`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::Unsupported`].
fn reopen(bytes: Vec<u8>, case: &Case) -> Result<Document, PdfError> {
    let mut options = BytesSourceOptions::default();
    options.bytes = Arc::new(bytes);
    open_with(
        &Source::from_bytes(&options)?,
        case,
        case.saved_password.as_ref().unwrap_or(&case.password),
    )
}

/// The object `value` is, read when it is a reference.
///
/// # Errors
///
/// The failure of [`Document::object`] for a reference, or a case failure if `value` is missing or the object cannot be parsed.
fn resolve(document: &Document, value: Option<Object>) -> Result<Object, Failure> {
    match value {
        Some(Object::Reference(id)) => object_at(document, id),
        Some(
            other @ (Object::Array(_) | Object::Dictionary(_) | Object::Name(_) | Object::Other(_)),
        ) => Ok(other),
        None => Err(Failure::Case(String::from("a needed entry is missing"))),
    }
}

/// `value` rounded to 4 fraction digits, trailing zeros and point dropped, -0 as 0.
fn round(value: f64) -> String {
    let fixed = format!("{value:.4}");
    let trimmed = fixed.trim_end_matches('0').trim_end_matches('.');
    if trimmed == "-0" {
        String::from("0")
    } else {
        String::from(trimmed)
    }
}

/// Runs every case, or only those `only` names by `file:line` or path, printing each position first;
/// fails naming each bad case and each disagreeing pair by `file:line`.
///
/// # Errors
///
/// When no case is chosen, a case fails or panics, or two cases disagree.
fn run(suites: &[(&str, &str)], only: Option<&str>) -> Result<(), String> {
    run_cases(suites, only, false)
}

/// As [`run`]; when `limited`, every document is opened and created under a `cache_limit` of 1 unless its case sets one.
///
/// # Errors
///
/// As [`run`].
fn run_cases(suites: &[(&str, &str)], only: Option<&str>, limited: bool) -> Result<(), String> {
    let chosen = cases(suites, only);
    if chosen.is_empty() {
        return Err(only.map_or_else(
            || String::from("no cases"),
            |case| format!("no case matches {case}"),
        ));
    }
    let mut failures = disagreements(&chosen);
    // Cases in turn across workers, a render file's taking most of the suite's time.
    let cores = thread::available_parallelism().map_or(1, NonZero::get);
    let workers = cores.min(chosen.len());
    let mut found: Vec<(usize, String)> = thread::scope(|scope| {
        // All spawned before any is joined.
        let mut handles = Vec::new();
        for worker in 0..workers {
            let mine = chosen.iter().enumerate().skip(worker).step_by(workers);
            handles.push(scope.spawn(move || {
                LIMITED.set(limited);
                mine.filter_map(|(at, pair)| {
                    slot(cores, &pair.0, || attempt(pair))
                        .unwrap_or_else(|_panic| Err(format!("{}: panicked", pair.0)))
                        .err()
                        .map(|why| (at, why))
                })
                .collect::<Vec<(usize, String)>>()
            }));
        }
        handles
            .into_iter()
            .flat_map(|handle| {
                handle
                    .join()
                    .unwrap_or_else(|_panic| vec![(usize::MAX, String::from("a worker panicked"))])
            })
            .collect()
    });
    found.sort_unstable();
    failures.extend(found.into_iter().map(|pair| pair.1));
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n"))
    }
}

/// Runs the suite file of the test `own`: every case, or those the filter names; nothing when it names none of them.
///
/// # Errors
///
/// If the suite file cannot be read, has no case to run, or a case fails or disagrees with another.
fn run_file(own: &str) -> Result<(), String> {
    let name = suite_name(own);
    let file = format!("{ROOT}/tests/conformance/{name}");
    let text = fs::read_to_string(&file).map_err(|err| format!("{file}: {err}"))?;
    let suite = [(name.as_str(), text.as_str())];
    let only = case_filter();
    if only.is_some() && cases(&suite, only.as_deref()).is_empty() {
        return Ok(());
    }
    run(&suite, only.as_deref())
}

/// Saves `document` to memory with `options`, letting `cancel` progress calls through when given.
///
/// # Errors
///
/// As [`Document::save`]: [`ErrorCode::BudgetExceeded`], [`ErrorCode::Cancelled`] when the progress callback stops it, [`ErrorCode::CapabilityMissing`], [`ErrorCode::DocumentClosed`], [`ErrorCode::IncrementalRefused`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::NotImplemented`], [`ErrorCode::SignaturesWouldBreak`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
fn save_bytes(
    document: &Document,
    options: &SaveOptions,
    cancel: Option<u64>,
) -> Result<Vec<u8>, PdfError> {
    let sink = Sink::in_memory(&MemorySinkOptions::default())?;
    let counted = cancel.map(After::onward);
    let stop = counted.as_ref().map(|after| -> &dyn Progress { after });
    drop(document.save(&sink, stop, options)?);
    sink.take_bytes()
}

/// A saved render case expecting an error code fails when the save succeeds, as the same case expecting `same` shows;
/// without rendering every render case passes on `CapabilityMissing`.
///
/// # Errors
///
/// If the case expecting `same` fails or the one expecting a code passes.
#[cfg(feature = "rendering")]
#[test]
fn saved_render_expecting_a_code_fails() -> Result<(), String> {
    run(&[("s.tsv", &format!("{SAVED_RENDER}\tsame\n"))], None)?;
    rejects(&format!("{SAVED_RENDER}\tLimitExceeded\n"))
}

/// A saved render case with a malformed expected value fails, as the same case expecting `same` shows.
///
/// # Errors
///
/// If the case expecting `same` fails or the one with a bad value passes.
#[test]
fn saved_render_with_a_bad_expected_value_fails() -> Result<(), String> {
    run(&[("s.tsv", &format!("{SAVED_RENDER}\tsame\n"))], None)?;
    rejects(&format!("{SAVED_RENDER}\tsmae\n"))
}

/// Sets `key`'s `value` in `case`; `None` when the value is bad.
fn set(case: &mut Case, key: &str, value: &str) -> Option<()> {
    let text = || Some(String::from(value));
    let real = || decimal(value);
    match key {
        "strict" => case.strict = true,
        "decode" => case.decode = true,
        "password" => case.password = String::from(value),
        "saved_password" => case.saved_password = text(),
        "cmaps" => case.cmaps = cmaps(value)?,
        "cache_limit" | "decoded_limit" | "depth_limit" | "memory_budget" | "object_limit"
        | "warning_limit" => {
            set_limit(case.policy.get_or_insert_default(), key, value)?;
        }
        "id" => {
            case.ids = ids(value)?;
            case.id = *case.ids.first()?;
        }
        "index" => case.index = integer(value)?,
        "path" => case.path = String::from(value),
        "box" => case.kind = BOXES.iter().find(|pair| pair.0 == value)?.1,
        "key" => {
            [
                "author", "created", "creator", "keywords", "modified", "producer", "subject",
                "title",
            ]
            .contains(&value)
            .then_some(())?;
            case.key = String::from(value);
        }
        "set_author" => case.info.author = text(),
        "set_created" => case.info.created = text(),
        "set_creator" => case.info.creator = text(),
        "set_keywords" => case.info.keywords = text(),
        "set_modified" => case.info.modified = text(),
        "set_producer" => case.info.producer = text(),
        "set_subject" => case.info.subject = text(),
        "set_title" => case.info.title = text(),
        "rotate_by" | "scale_by" | "set_boundary" | "set_rotation" => turn(case, key, value)?,
        "allow_loss" => {
            case.save.allow_loss = true;
            case.split.allow_loss = true;
            case.impose.allow_loss = true;
        }
        "by" => case.split.by = lookup(&SPLITS, value)?,
        "count" => case.split.count = integer(value)?,
        "starts" => {
            case.split.starts = if value.is_empty() {
                Vec::new()
            } else {
                value
                    .split(',')
                    .map(integer)
                    .collect::<Option<Vec<u32>>>()?
            };
        }
        "part" => case.part = Some(integer(value)?),
        "columns" => case.impose.columns = Some(integer(value)?),
        "rows" => case.impose.rows = Some(integer(value)?),
        "margin" => case.impose.margin = extended(value)?,
        "sheet_width" => case.impose.sheet_width = Some(extended(value)?),
        "sheet_height" => case.impose.sheet_height = Some(extended(value)?),
        "kind" => case.impose.kind = value.parse::<Imposition>().ok()?,
        "page" => case.pages.push(sheet(value)?),
        "page_width" => case.page.width = Some(real()?),
        "page_height" => case.page.height = Some(real()?),
        "x" => case.draw.x = real()?,
        "y" => case.draw.y = real()?,
        "width" => case.draw.width = Some(real()?),
        "height" => case.draw.height = Some(real()?),
        "opacity" => case.draw.opacity = Some(draw::number(value)?),
        "ignore_orientation" => case.draw.ignore_orientation = true,
        "format" => case.draw.format = Some(lookup(&FORMATS, value)?),
        "frame" => case.draw.frame = integer(value)?,
        "draws" => case.draws = integer(value)?,
        "mask" => case.mask = text(),
        "on" => case.on = text(),
        "read" => {
            (READS.contains(&value.strip_prefix("form_").unwrap_or(value))
                || matches!(value, "layout" | "render" | "size" | "update" | "warnings"))
            .then_some(())?;
            case.read = String::from(value);
        }
        "name" => case.name = String::from(value),
        "find" | "prefix" => {
            let pairs = !value.is_empty() && value.len().is_multiple_of(2);
            let bytes = unhex(value)
                .filter(|_found| pairs && value.bytes().all(|byte| byte.is_ascii_hexdigit()))?;
            if key == "find" {
                case.find = bytes;
            } else {
                case.prefix = bytes;
            }
        }
        "cancel" if value.is_empty() => case.cancel = Some(0),
        "cancel" => case.cancel = Some(integer(value)?),
        // Their presence in `seen`.
        "closed" | "counted" | "details" | "saved" | "imposed" | "filter" | "inflate"
        | "reading_order" | "sfnt_checksums" | "sha256" | "unlzw" => {}
        _ => set_save(&mut case.save, key, value)?,
    }
    Some(())
}

/// Sets the limit `key`'s `value` in `policy`; `None` when the value is bad.
fn set_limit(policy: &mut ResourcePolicyOptions, key: &str, value: &str) -> Option<()> {
    match key {
        "cache_limit" => policy.cache_limit = Some(integer(value)?),
        "decoded_limit" => policy.decoded_limit = Some(integer(value)?),
        "depth_limit" => policy.depth_limit = Some(integer(value)?),
        "memory_budget" => policy.memory_budget = Some(integer(value)?),
        "object_limit" => policy.object_limit = Some(integer(value)?),
        _ => policy.warning_limit = Some(integer(value)?),
    }
    Some(())
}

/// Sets the save option `key`'s `value`; `None` when the key or value is bad.
fn set_save(save: &mut SaveOptions, key: &str, value: &str) -> Option<()> {
    match key {
        "break_signatures" => save.break_signatures = true,
        "cipher" => save.cipher = Some(lookup(&CIPHERS, value)?),
        "color_space" => save.color_space = Some(lookup(&COLOR_SPACES, value)?),
        "image_quality" => save.image_quality = Some(integer(value)?),
        "image_resolution" => save.image_resolution = Some(integer(value)?),
        "mode" => save.mode = lookup(&MODES, value)?,
        "optimizations" => save.optimizations = lookups(&OPTIMIZATIONS, value)?,
        "owner_password" => save.owner_password = String::from(value),
        "recipients" => {
            (value.len().is_multiple_of(2) && value.bytes().all(|byte| byte.is_ascii_hexdigit()))
                .then_some(())?;
            save.recipients = unhex(value)?;
        }
        "restrictions" => save.restrictions = lookups(&PERMISSIONS, value)?,
        "standards" => save.standards = lookups(&STANDARDS, value)?,
        "user_password" => save.user_password = String::from(value),
        "version" => {
            let (major, minor) = value.split_once('.')?;
            let mut version = Version::default();
            version.major = integer(major)?;
            version.minor = integer(minor)?;
            save.version = Some(version);
        }
        _ => return None,
    }
    Some(())
}

/// SHA-256 of `data` as lowercase hex (FIPS 180-4, 6.2).
fn sha256(data: &[u8]) -> String {
    let bits = u64::try_from(data.len())
        .unwrap_or(u64::MAX)
        .wrapping_mul(8);
    let mut message = data.to_vec();
    message.push(0x80);
    while !message.len().wrapping_add(8).is_multiple_of(64) {
        message.push(0);
    }
    message.extend(
        (0_u32..8)
            .rev()
            .map(|at| u8::try_from(bits.wrapping_shr(at.wrapping_mul(8)) & 0xFF).unwrap_or(0)),
    );
    let mut hash = INITIAL;
    for block in message.as_chunks::<64>().0 {
        let mut schedule: Vec<u32> = block
            .as_chunks::<4>()
            .0
            .iter()
            .map(|word| {
                word.iter()
                    .fold(0, |acc: u32, &byte| acc.wrapping_shl(8) | u32::from(byte))
            })
            .collect();
        while schedule.len() < 64 {
            let back = |distance: usize| {
                schedule
                    .len()
                    .checked_sub(distance)
                    .and_then(|at| schedule.get(at))
                    .copied()
                    .unwrap_or(0)
            };
            let (two, fifteen) = (back(2), back(15));
            let next = (two.rotate_right(17) ^ two.rotate_right(19) ^ two.wrapping_shr(10))
                .wrapping_add(back(7))
                .wrapping_add(
                    fifteen.rotate_right(7) ^ fifteen.rotate_right(18) ^ fifteen.wrapping_shr(3),
                )
                .wrapping_add(back(16));
            schedule.push(next);
        }
        let mut state = hash;
        for (&constant, &word) in ROUNDS.iter().zip(&schedule) {
            let [va, vb, vc, vd, ve, vf, vg, vh] = state;
            let first = vh
                .wrapping_add(ve.rotate_right(6) ^ ve.rotate_right(11) ^ ve.rotate_right(25))
                .wrapping_add((ve & vf) ^ (!ve & vg))
                .wrapping_add(constant)
                .wrapping_add(word);
            let second = (va.rotate_right(2) ^ va.rotate_right(13) ^ va.rotate_right(22))
                .wrapping_add((va & vb) ^ (va & vc) ^ (vb & vc));
            state = [
                first.wrapping_add(second),
                va,
                vb,
                vc,
                vd.wrapping_add(first),
                ve,
                vf,
                vg,
            ];
        }
        for (value, add) in hash.iter_mut().zip(state) {
            *value = value.wrapping_add(add);
        }
    }
    hash.iter()
        .try_fold(String::new(), |mut text, word| {
            write!(text, "{word:08x}").map(|()| text)
        })
        .unwrap_or_default()
}

/// The insertion `page=` gives: `[WxH][@I]`, A4 and the end when left out.
fn sheet(value: &str) -> Option<InsertBlankPageOptions> {
    let (size, index) = value.split_once('@').unwrap_or((value, ""));
    let mut options = InsertBlankPageOptions::default();
    if !size.is_empty() {
        let (width, height) = size.split_once('x')?;
        options.width = Some(decimal(width)?);
        options.height = Some(decimal(height)?);
    }
    if !index.is_empty() || value.contains('@') {
        options.index = Some(integer(index)?);
    }
    Some(options)
}

/// `document` imposed as `case` says with `progress`, saved twice and opened again strict, its sheets read without a
/// warning.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure if imposing changed `document`, two saves differ or
/// the result warns.
pub(crate) fn sheets(
    document: &Document,
    case: &Case,
    progress: Option<&dyn Progress>,
) -> Result<Document, Failure> {
    let state = |source: &Document| -> Result<(bool, u32), PdfError> {
        Ok((source.has_changes()?, source.page_count()?))
    };
    let before = state(document)?;
    let outcome = document.impose(progress, &case.impose);
    if state(document)? != before {
        return Err(Failure::Case(String::from("imposing changed the source")));
    }
    let bytes = twice(&outcome?, &SaveOptions::default(), None, case)?;
    let policy = policy(case.policy.as_ref())?;
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(bytes);
    let mut options = OpenOptions::default();
    options.password.clone_from(&case.password);
    options.strict = true;
    let result = Document::open(&Source::from_bytes(&source)?, policy.as_ref(), &options)?;
    drop(boxes(&result)?);
    if let Some(deviation) = result.warnings()?.next()? {
        return Err(Failure::Case(format!(
            "the imposed document warns: {}",
            deviation.clause
        )));
    }
    Ok(result)
}

/// `ctm` as its six numbers, each as [`round`] gives it.
fn shown(ctm: [f64; 6]) -> String {
    ctm.map(round).join(" ")
}

/// Closes `document` when `case` gives `closed`.
///
/// # Errors
///
/// None.
fn shut(case: &Case, document: &Document) -> Result<(), PdfError> {
    if has(case, "closed") {
        document.close(&CloseOptions::default())
    } else {
        Ok(())
    }
}

/// A case's signed integer, `-?[0-9]+`, its magnitude up to 2^53 - 1; `None` for anything else or outside `T`.
fn signed<T>(text: &str) -> Option<T>
where
    T: TryFrom<i64>,
{
    let (negative, digits) = text
        .strip_prefix('-')
        .map_or((false, text), |rest| (true, rest));
    let magnitude: i64 = integer(digits)?;
    T::try_from(if negative {
        magnitude.checked_neg()?
    } else {
        magnitude
    })
    .ok()
}

/// Runs `work`, the case at `position`, once fewer than `limit` cases run across the suite files' tests, which libtest
/// runs in parallel; its panic as an error.
///
/// # Errors
///
/// The panic of `work`, if it panics.
fn slot<T>(limit: usize, position: &str, work: impl FnOnce() -> T) -> thread::Result<T> {
    let mut running = RUNNING.lock().unwrap_or_else(PoisonError::into_inner);
    while running.len() >= limit {
        running = FREED.wait(running).unwrap_or_else(PoisonError::into_inner);
    }
    running.push(String::from(position));
    drop(running);
    let done = panic::catch_unwind(AssertUnwindSafe(work));
    let mut left = RUNNING.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(at) = left.iter().position(|held| held == position) {
        drop(left.swap_remove(at));
    }
    drop(left);
    FREED.notify_one();
    done
}

/// A source over the file at `relative`: its path when `file`, else its bytes.
///
/// # Errors
///
/// When the bytes cannot be read; the inner result is [`ErrorCode::Io`] when the file cannot be opened.
fn source(relative: &str, file: bool) -> Result<Result<Source, PdfError>, String> {
    let file_path = format!("{ROOT}/{relative}");
    Ok(if file {
        let mut options = FileSourceOptions::default();
        options.file = PathBuf::from(file_path);
        Source::from_file(&options)
    } else {
        let mut options = BytesSourceOptions::default();
        options.bytes =
            Arc::new(fs::read(&file_path).map_err(|err| format!("{file_path}: {err}"))?);
        Source::from_bytes(&options)
    })
}

/// The data of the stream `id`, decoded when `decode`.
///
/// # Errors
///
/// As [`Document::stream_data`]: [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`] when the object is missing or not a stream, [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
fn stream_bytes(document: &Document, id: ObjectId, decode: bool) -> Result<Vec<u8>, PdfError> {
    let sink = Sink::in_memory(&MemorySinkOptions::default())?;
    let mut options = StreamDataOptions::default();
    options.decode = decode;
    options.id = id;
    document.stream_data(&sink, &options)?;
    sink.take_bytes()
}

/// What `stream_data` gives of the stream `id=` or `path=` reaches.
///
/// Its `Filter` names with `filter`; else its stored data, decoded by the library with `decode`, inflated by the runner
/// with `inflate` (RFC 1950, RFC 1951) or LZW-decoded by it with `unlzw` (ISO 32000-2:2020, 7.4.4.2), as hex, with
/// `sha256` its SHA-256 as hex, with `sfnt_checksums` whether its checksums balance, or with `find=` `present` or
/// `absent` as it holds those bytes or not, with `prefix=` as it begins with them; with `closed`, closing the document
/// after reaching the stream.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure for keys that do not go together or data the runner cannot decode.
fn streamed(document: &Document, case: &Case) -> Result<String, Failure> {
    let id = match (has(case, "id"), has(case, "path")) {
        (true, false) => case.id,
        (false, true) => reached(document, &case.path)?,
        (true, true) | (false, false) => {
            return Err(Failure::Case(String::from(
                "stream_data takes id= or path=",
            )));
        }
    };
    shut(case, document)?;
    let inflate = has(case, "inflate");
    let unlzw = has(case, "unlzw");
    if has(case, "filter") {
        if case.decode
            || inflate
            || unlzw
            || has(case, "find")
            || has(case, "prefix")
            || has(case, "sfnt_checksums")
            || has(case, "sha256")
        {
            return Err(Failure::Case(String::from("filter reads no data")));
        }
        return filter(entry(object_at(document, id)?, "Filter"));
    }
    if [case.decode, inflate, unlzw]
        .iter()
        .filter(|&&given| given)
        .count()
        > 1
    {
        return Err(Failure::Case(String::from(
            "one of decode, inflate and unlzw",
        )));
    }
    let stored = stream_bytes(document, id, case.decode)?;
    let bytes = if inflate {
        decode::inflate(&stored).map_err(|why| Failure::Case(format!("inflate: {why}")))?
    } else if unlzw {
        lzw::unlzw(&stored).map_err(|why| Failure::Case(format!("unlzw: {why}")))?
    } else {
        stored
    };
    let ways = ["find", "prefix", "sha256"]
        .iter()
        .filter(|&&way| has(case, way))
        .count();
    if has(case, "sfnt_checksums") {
        if ways > 0 {
            return Err(Failure::Case(String::from(
                "sfnt_checksums reads no other way",
            )));
        }
        return Ok(sfnt::checksums(&bytes));
    }
    if ways > 1 {
        return Err(Failure::Case(String::from(
            "one of find, prefix and sha256",
        )));
    }
    if has(case, "sha256") {
        return Ok(sha256(&bytes));
    }
    let found = if has(case, "find") {
        Some(
            bytes
                .windows(case.find.len())
                .any(|window| window == case.find.as_slice()),
        )
    } else if has(case, "prefix") {
        Some(bytes.starts_with(&case.prefix))
    } else {
        None
    };
    if let Some(present) = found {
        return Ok(String::from(if present { "present" } else { "absent" }));
    }
    Ok(if bytes.is_empty() {
        String::from("empty")
    } else {
        hex(&bytes)
    })
}

/// The bytes of a string token: hexadecimal or literal (ISO 32000-2:2020, 7.3.4).
///
/// # Errors
///
/// A case failure if `token` is not a string.
fn string_bytes(token: &str) -> Result<Vec<u8>, Failure> {
    let bad = || Failure::Case(format!("not a string: {token}"));
    if let Some(inner) = token
        .strip_prefix('<')
        .and_then(|rest| rest.strip_suffix('>'))
    {
        let mut digits: Vec<u8> = inner
            .chars()
            .filter(|&character| !character.is_ascii_whitespace() && character != '\0')
            .map(|character| u8::try_from(character.to_digit(16)?).ok())
            .collect::<Option<Vec<u8>>>()
            .ok_or_else(bad)?;
        if !digits.len().is_multiple_of(2) {
            digits.push(0);
        }
        return Ok(digits
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| {
                pair.iter()
                    .fold(0_u8, |acc, &digit| acc.wrapping_shl(4) | digit)
            })
            .collect());
    }
    let inner = token
        .strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
        .ok_or_else(bad)?;
    let mut bytes = Vec::new();
    let mut characters = inner.chars().peekable();
    while let Some(character) = characters.next() {
        if character != '\\' {
            if let Ok(byte) = u8::try_from(character) {
                bytes.push(byte);
            } else {
                let mut buffer = [0; 4];
                bytes.extend_from_slice(character.encode_utf8(&mut buffer).as_bytes());
            }
            continue;
        }
        let Some(escaped) = characters.next() else {
            break;
        };
        match escaped {
            'n' => bytes.push(b'\n'),
            'r' => bytes.push(b'\r'),
            't' => bytes.push(b'\t'),
            'b' => bytes.push(0x08),
            'f' => bytes.push(0x0C),
            '\r' => {
                let _: Option<char> = characters.next_if_eq(&'\n');
            }
            '\n' => {}
            '0'..='7' => {
                let mut octal = escaped.to_digit(8).unwrap_or(0);
                for _ in 0_u8..2 {
                    let Some(digit) = characters.peek().and_then(|next| next.to_digit(8)) else {
                        break;
                    };
                    octal = octal.wrapping_mul(8).wrapping_add(digit);
                    let _: Option<char> = characters.next();
                }
                bytes.push(u8::try_from(octal & 0xFF).unwrap_or(0));
            }
            other => {
                let mut buffer = [0; 4];
                bytes.extend_from_slice(other.encode_utf8(&mut buffer).as_bytes());
            }
        }
    }
    Ok(bytes)
}

/// The suite file the test `test` runs: `boundary.tsv` for `boundary_tsv`.
fn suite_name(test: &str) -> String {
    format!("{}.tsv", test.strip_suffix("_tsv").unwrap_or(test))
}

/// A suite with only a comment fails.
///
/// # Errors
///
/// If the suite passes.
#[test]
fn suite_without_cases_fails() -> Result<(), String> {
    rejects("# operation\targuments\texpected\n")
}

/// Every suite file's name and text, by name.
///
/// # Errors
///
/// When the directory or a suite file cannot be read, or a name is not UTF-8.
fn suites() -> Result<Vec<(String, String)>, String> {
    let dir = format!("{ROOT}/tests/conformance");
    let mut paths = Vec::new();
    for entry in fs::read_dir(&dir).map_err(|err| format!("{dir}: {err}"))? {
        let path = entry.map_err(|err| format!("{dir}: {err}"))?.path();
        if path.extension() == Some(OsStr::new("tsv")) {
            paths.push(path);
        }
    }
    paths.sort();
    let mut suites = Vec::new();
    for path in &paths {
        let text = fs::read_to_string(path).map_err(|err| format!("{}: {err}", path.display()))?;
        let name = path
            .file_name()
            .and_then(OsStr::to_str)
            .ok_or_else(|| format!("{}: no file name", path.display()))?;
        suites.push((String::from(name), text));
    }
    Ok(suites)
}

/// The token `value` is, when it is a name or another token.
///
/// # Errors
///
/// A case failure if `value` is missing or neither a name nor another token.
fn text(value: Option<Object>) -> Result<String, Failure> {
    match value {
        Some(Object::Name(token) | Object::Other(token)) => Ok(token),
        Some(Object::Array(_) | Object::Dictionary(_) | Object::Reference(_)) | None => Err(
            Failure::Case(String::from("a needed name or number is missing")),
        ),
    }
}

/// PDF syntax split into tokens (ISO 32000-2:2020, 7.2): delimiters, names, strings whole, comments dropped.
fn tokens(syntax: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut current = String::new();
    let mut characters = syntax.chars().peekable();
    while let Some(character) = characters.next() {
        let delimiter = "()<>[]{}/%".contains(character);
        if (character.is_ascii_whitespace() || character == '\0' || delimiter)
            && !current.is_empty()
        {
            found.push(mem::take(&mut current));
        }
        match character {
            '(' => {
                let mut depth = 1_u32;
                let mut string = String::from('(');
                while let Some(next) = characters.next() {
                    string.push(next);
                    match next {
                        '\\' => {
                            if let Some(escaped) = characters.next() {
                                string.push(escaped);
                            }
                        }
                        '(' => depth = depth.saturating_add(1),
                        ')' => {
                            depth = depth.saturating_sub(1);
                            if depth == 0 {
                                break;
                            }
                        }
                        _ => {}
                    }
                }
                found.push(string);
            }
            '<' | '>' if characters.next_if_eq(&character).is_some() => {
                found.push(format!("{character}{character}"));
            }
            '<' => {
                let mut string = String::from('<');
                for next in characters.by_ref() {
                    string.push(next);
                    if next == '>' {
                        break;
                    }
                }
                found.push(string);
            }
            '%' => {
                while characters
                    .next_if(|&next| next != '\r' && next != '\n')
                    .is_some()
                {}
            }
            '/' => current.push('/'),
            '[' | ']' | '{' | '}' | '>' | ')' => found.push(String::from(character)),
            _ if character.is_ascii_whitespace() || character == '\0' => {}
            _ => current.push(character),
        }
    }
    if !current.is_empty() {
        found.push(current);
    }
    found
}

/// Adds `case`'s page edit `key=value`; `None` when the value is bad.
fn turn(case: &mut Case, key: &str, value: &str) -> Option<()> {
    let (page, rest) = value.split_once('@')?;
    let index = integer(page)?;
    let edit = match key {
        "rotate_by" => Turn::By(index, signed(rest)?),
        "set_rotation" => Turn::To(index, integer(rest)?),
        "scale_by" => {
            let mut options = ScaleByOptions::default();
            options.scale = edit_number(rest)?;
            Turn::Scale(index, options)
        }
        _ => {
            let (kind, numbers) = rest.split_once('@')?;
            let values = numbers
                .split(',')
                .map(edit_number)
                .collect::<Option<Vec<f64>>>()?;
            let [x, y, width, height] = *values.as_slice() else {
                return None;
            };
            let mut options = SetBoundaryOptions::default();
            options.kind = BOXES.iter().find(|pair| pair.0 == kind)?.1;
            options.x = x;
            options.y = y;
            options.width = width;
            options.height = height;
            Turn::Bound(index, Box::new(options))
        }
    };
    case.edits.push(edit);
    Some(())
}

/// Applies `case`'s page edits, in order, to `document`.
///
/// # Errors
///
/// The failure of an edit, or a case failure if a failed edit changed the document or one that succeeded left its page
/// another object.
pub(crate) fn turned(document: &Document, case: &Case) -> Result<(), Failure> {
    for edit in &case.edits {
        let before = document.has_changes()?;
        let mut at = PageOptions::default();
        at.index = match *edit {
            Turn::By(index, _)
            | Turn::To(index, _)
            | Turn::Bound(index, _)
            | Turn::Scale(index, _) => index,
        };
        let page = document.page(&at)?;
        let outcome = match *edit {
            Turn::By(_, degrees) => {
                let mut options = RotateByOptions::default();
                options.degrees = degrees;
                page.rotate_by(&options)
            }
            Turn::To(_, degrees) => {
                let mut options = SetRotationOptions::default();
                options.degrees = degrees;
                page.set_rotation(&options)
            }
            Turn::Bound(_, ref options) => page.set_boundary(options),
            Turn::Scale(_, options) => page.scale_by(&options),
        };
        if let Err(error) = outcome {
            if document.has_changes()? != before {
                return Err(Failure::Case(format!(
                    "failing with {}, the edit changed the document",
                    error.code().name()
                )));
            }
            return Err(Failure::Pdf(error));
        }
        if page.id()? != document.page(&at)?.id()? {
            return Err(Failure::Case(String::from(
                "the edit left its page another object",
            )));
        }
    }
    Ok(())
}

/// Saves `document` twice to memory; the bytes, or a failure unless both saves give the same.
///
/// AES output differs by its random initialization vectors (ISO 32000-2:2020, 7.6.3), so it need only give the same
/// once reopened with `case`'s options and saved unencrypted.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure if the two differ.
fn twice(
    document: &Document,
    options: &SaveOptions,
    cancel: Option<u64>,
    case: &Case,
) -> Result<Vec<u8>, Failure> {
    let first = save_bytes(document, options, cancel)?;
    let second = save_bytes(document, options, cancel)?;
    digest(document, options, &first)?;
    digest(document, options, &second)?;
    if first != second {
        let plain = decrypted(&first, case)?;
        if plain.is_none() || plain != decrypted(&second, case)? {
            return Err(Failure::Case(String::from(
                "two saves give different bytes",
            )));
        }
    }
    Ok(first)
}

/// The bytes of hexadecimal `text`.
fn unhex(text: &str) -> Option<Vec<u8>> {
    string_bytes(&format!("<{text}>")).ok()
}

/// A case with an unknown argument fails.
///
/// # Errors
///
/// If the case passes.
#[test]
fn unknown_argument_fails() -> Result<(), String> {
    rejects("open_bytes\ttests/corpus/header/version-1.7.pdf\tnope\tok\n")
}

/// A case with an unknown operation fails.
///
/// # Errors
///
/// If the case passes.
#[test]
fn unknown_operation_fails() -> Result<(), String> {
    rejects("nope\tx\ty\n")
}

/// A value off the case grammar fails, an integer outside the core's type among them, and an operation reading no
/// file with `_bytes` or `_file`, where the plain case passes.
///
/// # Errors
///
/// If a value on the grammar fails or one off it passes.
#[test]
fn values_off_the_grammar_fail() -> Result<(), String> {
    let pairs = [
        (
            "page_bytes\ttests/corpus/pages/pages-direct.pdf\tindex=1\tok",
            "page_bytes\ttests/corpus/pages/pages-direct.pdf\tindex=+1\tok",
        ),
        (
            "page_bytes\ttests/corpus/pages/pages-direct.pdf\tindex=4294967295\tInvalidArgument",
            "page_bytes\ttests/corpus/pages/pages-direct.pdf\tindex=4294967296\tInvalidArgument",
        ),
        (
            "object_bytes\ttests/corpus/objects/objects.pdf\tid=4 65535\tnull",
            "object_bytes\ttests/corpus/objects/objects.pdf\tid=4 65536\tnull",
        ),
        (
            "open_bytes\ttests/corpus/page-count/one-page.pdf\tdecoded_limit=9007199254740991\tok",
            "open_bytes\ttests/corpus/page-count/one-page.pdf\tdecoded_limit=9007199254740992\tok",
        ),
        (
            "insert_blank_page\t-\tpage=200x100\t0 0 200 100",
            "insert_blank_page\t-\tpage=2e2x100\t0 0 200 100",
        ),
        (
            "insert_blank_page\t-\tpage=200x100\t0 0 200 100",
            "insert_blank_page_bytes\t-\tpage=200x100\t0 0 200 100",
        ),
        (
            "save_bytes\ttests/corpus/page-count/one-page.pdf\trecipients=\tok",
            "save_bytes\ttests/corpus/page-count/one-page.pdf\trecipients=abc\tok",
        ),
    ];
    for (good, bad) in pairs {
        run(&[("s.tsv", &format!("{good}\n"))], None)?;
        rejects(&format!("{bad}\n"))?;
    }
    Ok(())
}

/// The warnings, with `details` each one's known object, offset and page, or their dropped count.
///
/// They are taken after counting the pages and, with `id=`, reading each object it lists and any stream data, in order,
/// decoded with `decode`; with `closed`, closing then.
///
/// # Errors
///
/// The failure of the first call that fails.
fn warnings(family: &str, case: &Case, document: &Document) -> Result<String, Failure> {
    let _: u32 = document.page_count()?;
    for &id in &case.ids {
        let mut options = ObjectOptions::default();
        options.id = id;
        drop(document.object(&options)?);
        match stream_bytes(document, id, case.decode) {
            Err(error) if error.code() == ErrorCode::InvalidArgument => {}
            read => drop(read?),
        }
    }
    shut(case, document)?;
    if family == "dropped_warnings" {
        return Ok(document.dropped_warnings()?.to_string());
    }
    let found = document.warnings()?;
    let mut clauses = Vec::new();
    while let Some(deviation) = found.next()? {
        let mut clause = deviation.clause;
        if has(case, "details") {
            let known = [
                ("object", deviation.object_number.map(u64::from)),
                ("offset", deviation.offset),
                ("page", deviation.page.map(u64::from)),
            ];
            for (label, value) in known {
                if let Some(number) = value {
                    write!(clause, " {label}={number}")
                        .map_err(|err| Failure::Case(err.to_string()))?;
                }
            }
        }
        clauses.push(clause);
    }
    Ok(if clauses.is_empty() {
        String::from("none")
    } else {
        clauses.join(";")
    })
}

/// Whether `expected` is `word~T` of a tolerance T.
fn within(expected: &str, word: &str) -> bool {
    expected.strip_prefix(word).is_some_and(|rest| {
        rest.strip_prefix('~').is_some_and(|tolerance| {
            !tolerance.is_empty() && tolerance.bytes().all(|byte| byte.is_ascii_digit())
        })
    })
}

/// The matrix the last six of `operands` are, concatenated to `ctm` (ISO 32000-2:2020, 8.3.4).
///
/// # Errors
///
/// A case failure unless there are six, all numbers.
fn within_ctm(operands: &[String], ctm: [f64; 6]) -> Result<[f64; 6], Failure> {
    let values: Vec<f64> = operands
        .iter()
        .rev()
        .take(6)
        .rev()
        .filter_map(|operand| operand.parse().ok())
        .collect();
    let [ma, mb, mc, md, me, mf] = *values.as_slice() else {
        return Err(Failure::Case(String::from("a matrix takes 6 numbers")));
    };
    let [ca, cb, cc, cd, ce, cf] = ctm;
    Ok([
        ma.mul_add(ca, mb.mul_add(cc, 0.0)),
        ma.mul_add(cb, mb.mul_add(cd, 0.0)),
        mc.mul_add(ca, md.mul_add(cc, 0.0)),
        mc.mul_add(cb, md.mul_add(cd, 0.0)),
        me.mul_add(ca, mf.mul_add(cc, ce)),
        me.mul_add(cb, mf.mul_add(cd, cf)),
    ])
}

/// The `XObject` `label` names in `page`'s resources.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure if the page names no `XObject` `label` by reference.
fn xobject(document: &Document, page: Object, label: &str) -> Result<ObjectId, Failure> {
    let resources = resolve(document, entry(page, "Resources"))?;
    match entry(resolve(document, entry(resources, "XObject"))?, label) {
        Some(Object::Reference(id)) => Ok(id),
        Some(Object::Array(_) | Object::Dictionary(_) | Object::Name(_) | Object::Other(_))
        | None => Err(Failure::Case(format!("no XObject /{label} on the page"))),
    }
}
