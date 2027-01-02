//! Saving documents and splitting them. Expectations come from the output bytes, read here without
//! the library; saved output has no object streams (ISO 32000-2:2020, 7.5.7).

extern crate alloc;

#[path = "conformance/inflate.rs"]
mod inflate;
#[path = "support/pdf.rs"]
pub mod pdf;
#[path = "support/syntax.rs"]
mod syntax;

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::sync::Arc;
use core::fmt::Write as _;
use core::mem::take;
use core::ops::{Deref, Range};
use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::fs;
use std::io::{self, ErrorKind};
#[cfg(unix)]
use std::os::unix::fs::{PermissionsExt as _, symlink};
#[cfg(windows)]
use std::os::windows::fs::symlink_file as symlink;
use std::path::{Path, PathBuf};
use std::process;
use std::sync::{Mutex, PoisonError};
#[cfg(feature = "rendering")]
use std::thread;

use starlightpdf::annotations::DeleteAnnotationOptions;
#[cfg(feature = "rendering")]
use starlightpdf::annotations::{AddAnnotationOptions, AnnotationKind};
use starlightpdf::arrange::{InsertBlankPageOptions, InsertPagesOptions, SplitBy, SplitOptions};
use starlightpdf::compliance::Standard;
use starlightpdf::document::{
    CreateOptions, Document, OpenOptions, Optimization, PageOptions, SaveMode, SaveOptions,
    SaveReport,
};
#[cfg(feature = "rendering")]
use starlightpdf::edit::ApplyRedactionsOptions;
use starlightpdf::input::{
    BytesSourceOptions, FileSourceOptions, ReadAt, ReadAtSourceOptions, Source,
};
#[cfg(feature = "rendering")]
use starlightpdf::limits::{ResourcePolicy, ResourcePolicyOptions};
use starlightpdf::metadata::SetInfoDictionaryOptions;
use starlightpdf::navigation::AddBookmarkOptions;
use starlightpdf::objects::{ObjectId, ObjectOptions, StreamDataOptions};
use starlightpdf::output::{Append, AppendSinkOptions, FileSinkOptions, MemorySinkOptions, Sink};
use starlightpdf::page::RotateByOptions;
use starlightpdf::progress::Progress;
use starlightpdf::rendering::ColorSpace;
use starlightpdf::security::{Cipher, Permission};
use starlightpdf::{ErrorCode, PdfError, Version};

/// An AESV2 file whose content, shown "Not encrypted" eight times, the `Identity` crypt filter
/// leaves plain before `ASCIIHexDecode` (ISO 32000-2:2020, 7.6.6).
const CHAINED: &str = "encryption/r4-aes-128-crypt-filter-chained.pdf";

/// The corpus directory.
const CORPUS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/corpus");

/// An AESV2 file to edit (ISO 32000-2:2020, 7.6.3).
///
/// It draws an RGB image of 64 by 64 over 72 by 72 points, one of the two glyphs of an embedded
/// TrueType font, two equal forms, and SECRET and Public in Helvetica.
const EDITED: &str = "encryption/r4-aes-128-image-font.pdf";

/// Standard security handler files: path, user and owner passwords, and cipher; each's Info title
/// is "Secret title" (ISO 32000-2:2020, 7.6.4).
const ENCRYPTED: [(&str, &str, &str, Cipher); 8] = [
    ("encryption/r2-rc4-40.pdf", "user", "owner", Cipher::Rc4),
    ("encryption/r3-rc4-128.pdf", "user", "owner", Cipher::Rc4),
    ("encryption/r4-rc4-128.pdf", "user", "owner", Cipher::Rc4),
    ("encryption/r4-aes-128.pdf", "user", "owner", Cipher::Aes128),
    ("encryption/r5-aes-256.pdf", "user", "owner", Cipher::Aes256),
    ("encryption/r6-aes-256.pdf", "user", "owner", Cipher::Aes256),
    (
        "encryption/r3-empty-user-password.pdf",
        "",
        "owner",
        Cipher::Rc4,
    ),
    (
        "encryption/r6-empty-user-password.pdf",
        "",
        "owner",
        Cipher::Aes256,
    ),
];

/// The content of the plain page inserted into an encrypted document.
const INSERTED: &[u8] = b"BT /F1 12 Tf 72 72 Td (Inserted) Tj ET";

/// MD5 rotations per step (RFC 1321, 3.4).
const MD5_SHIFTS: [u32; 64] = [
    7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9,
    14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10, 15,
    21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
];

/// MD5 constants, the integer part of 2^32 × |sin(i)| (RFC 1321, 3.4).
const MD5_SINES: [u32; 64] = [
    0xd76a_a478,
    0xe8c7_b756,
    0x2420_70db,
    0xc1bd_ceee,
    0xf57c_0faf,
    0x4787_c62a,
    0xa830_4613,
    0xfd46_9501,
    0x6980_98d8,
    0x8b44_f7af,
    0xffff_5bb1,
    0x895c_d7be,
    0x6b90_1122,
    0xfd98_7193,
    0xa679_438e,
    0x49b4_0821,
    0xf61e_2562,
    0xc040_b340,
    0x265e_5a51,
    0xe9b6_c7aa,
    0xd62f_105d,
    0x0244_1453,
    0xd8a1_e681,
    0xe7d3_fbc8,
    0x21e1_cde6,
    0xc337_07d6,
    0xf4d5_0d87,
    0x455a_14ed,
    0xa9e3_e905,
    0xfcef_a3f8,
    0x676f_02d9,
    0x8d2a_4c8a,
    0xfffa_3942,
    0x8771_f681,
    0x6d9d_6122,
    0xfde5_380c,
    0xa4be_ea44,
    0x4bde_cfa9,
    0xf6bb_4b60,
    0xbebf_bc70,
    0x289b_7ec6,
    0xeaa1_27fa,
    0xd4ef_3085,
    0x0488_1d05,
    0xd9d4_d039,
    0xe6db_99e5,
    0x1fa2_7cf8,
    0xc4ac_5665,
    0xf429_2244,
    0x432a_ff97,
    0xab94_23a7,
    0xfc93_a039,
    0x655b_59c3,
    0x8f0c_cc92,
    0xffef_f47d,
    0x8584_5dd1,
    0x6fa8_7e4f,
    0xfe2c_e6e0,
    0xa301_4314,
    0x4e08_11a1,
    0xf753_7e82,
    0xbd3a_f235,
    0x2ad7_d2bb,
    0xeb86_d391,
];

/// The mode `restrict` gives a file: neither a default nor a temporary file's (POSIX `chmod`).
#[cfg(unix)]
const MODE: u32 = 0o640;

/// Plain files to protect: signature fields and values; Info strings, an output intent's profile and
/// layers; XMP metadata and a file identifier; embedded files.
const PLAIN: [&str; 4] = [
    "save/signed.pdf",
    "split/info-intents-layers.pdf",
    "optimize/metadata.pdf",
    "split/attachments.pdf",
];

/// Cancels at its second call, the first after bytes are written, noting the bytes its
/// directory's other files then hold.
struct Cancel {
    /// Calls so far.
    calls: AtomicU32,
    /// The directory written into.
    dir: PathBuf,
    /// Bytes of the files other than the previous one at the second call.
    written: Mutex<u64>,
}

impl Progress for Cancel {
    fn update(&self, _done: u64, _total: u64) -> bool {
        if self.calls.fetch_add(1, Ordering::Relaxed) < 1 {
            return true;
        }
        let others: u64 = fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| entry.file_name() != "previous.pdf")
            // `DirEntry::metadata` on Windows gives the directory's size, stale while open.
            .filter_map(|entry| fs::metadata(entry.path()).ok())
            .map(|metadata| metadata.len())
            .sum();
        *self.written.lock().unwrap_or_else(PoisonError::into_inner) = others;
        false
    }
}

/// Checks what an edit changed.
type Check = fn(&Saved) -> Result<(), String>;

/// Collects what a save appends.
struct Collected(Mutex<Vec<u8>>);

impl Append for Collected {
    fn append(&self, bytes: &[u8]) -> io::Result<()> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(bytes);
        Ok(())
    }
}

/// A file's bytes, summing the bytes served.
struct Counting {
    /// The file.
    bytes: Vec<u8>,
    /// Bytes served.
    served: AtomicU64,
}

impl ReadAt for Counting {
    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> io::Result<usize> {
        let rest = usize::try_from(offset)
            .ok()
            .and_then(|start| self.bytes.get(start..))
            .unwrap_or_default();
        let count = rest.len().min(buffer.len());
        buffer
            .get_mut(..count)
            .unwrap_or_default()
            .copy_from_slice(rest.get(..count).unwrap_or_default());
        let _before = self.served.fetch_add(
            u64::try_from(count).map_err(io::Error::other)?,
            Ordering::Relaxed,
        );
        Ok(count)
    }

    fn size(&self) -> io::Result<u64> {
        u64::try_from(self.bytes.len()).map_err(io::Error::other)
    }
}

/// A dictionary's entries.
type Dictionary = BTreeMap<Vec<u8>, Value>;

/// An edit; gives the options to save it with.
type Edit = fn(&Document) -> Result<SaveOptions, PdfError>;

/// A file read here: its objects, a later definition replacing an earlier (7.5.6), and trailer.
struct File {
    /// Indirect objects by number.
    objects: BTreeMap<u32, Object>,
    /// The trailer dictionary.
    trailer: Dictionary,
}

impl File {
    /// Annotation `index` of the page object `page` (12.5.2).
    ///
    /// # Errors
    ///
    /// When the page or annotation `index` is missing or not a dictionary.
    fn annotation(&self, page: u32, index: usize) -> Result<Dictionary, String> {
        let annotations = self
            .get(&self.dictionary(Value::Reference(page))?, "Annots")
            .array()
            .ok_or("no annotations")?;
        self.dictionary(
            annotations
                .get(index)
                .cloned()
                .ok_or("no such annotation")?,
        )
    }

    /// The stored bytes of the normal appearance of `annotation` (12.5.5).
    fn appearance(&self, annotation: &Dictionary) -> Option<Vec<u8>> {
        self.data(
            self.dictionary(self.get(annotation, "AP"))
                .ok()?
                .get(b"N".as_slice())?,
        )
    }

    /// The stored bytes of the stream `value` refers to.
    fn data(&self, value: &Value) -> Option<Vec<u8>> {
        let Value::Reference(number) = *value else {
            return None;
        };
        self.objects.get(&number)?.data.clone()
    }

    /// `value`, resolved, as a dictionary.
    ///
    /// # Errors
    ///
    /// When `value` does not resolve to a dictionary.
    fn dictionary(&self, value: Value) -> Result<Dictionary, String> {
        self.resolve(value)
            .dictionary()
            .ok_or_else(|| String::from("not a dictionary"))
    }

    /// `key` of `dictionary`, resolved; `Null` when missing.
    fn get(&self, dictionary: &Dictionary, key: &str) -> Value {
        dictionary
            .get(key.as_bytes())
            .cloned()
            .map_or(Value::Null, |value| self.resolve(value))
    }

    /// The number of page objects (7.7.3.3).
    fn page_objects(&self) -> usize {
        self.objects
            .values()
            .filter(|object| {
                object.value.dictionary().is_some_and(|dictionary| {
                    dictionary.get(b"Type".as_slice()) == Some(&name("Page"))
                })
            })
            .count()
    }

    /// The pages in order (7.7.3).
    ///
    /// # Errors
    ///
    /// When the catalog or page tree is missing or malformed.
    fn pages(&self) -> Result<Vec<Page>, String> {
        let mut pages = Vec::new();
        self.walk(
            self.root()?
                .get(b"Pages".as_slice())
                .cloned()
                .ok_or("no page tree")?,
            None,
            0,
            &mut pages,
        )?;
        Ok(pages)
    }

    /// The objects `value` reaches, and the stored bytes of the streams among them; a `Parent`
    /// entry is followed only when `parents`.
    fn reach(
        &self,
        value: &Value,
        parents: bool,
        seen: &mut BTreeSet<u32>,
        streams: &mut BTreeSet<Vec<u8>>,
    ) {
        match value.clone() {
            Value::Reference(number) => {
                if seen.insert(number)
                    && let Some(object) = self.objects.get(&number)
                {
                    if let Some(data) = object.data.as_ref() {
                        let _new = streams.insert(data.clone());
                    }
                    self.reach(&object.value, parents, seen, streams);
                }
            }
            Value::Array(items) => {
                for item in &items {
                    self.reach(item, parents, seen, streams);
                }
            }
            Value::Dictionary(entries) => {
                for (key, item) in &entries {
                    if parents || key.as_slice() != b"Parent" {
                        self.reach(item, parents, seen, streams);
                    }
                }
            }
            Value::Bool(_) | Value::Name(_) | Value::Null | Value::Number(_) | Value::String(_) => {
            }
        }
    }

    /// `value`, references followed.
    fn resolve(&self, value: Value) -> Value {
        let mut current = value;
        for _ in 0..32_u8 {
            let Value::Reference(number) = current else {
                break;
            };
            current = self
                .objects
                .get(&number)
                .map_or(Value::Null, |object| object.value.clone());
        }
        current
    }

    /// The catalog (7.7.2).
    ///
    /// # Errors
    ///
    /// When the trailer's `Root` is not a dictionary.
    fn root(&self) -> Result<Dictionary, String> {
        self.dictionary(self.get(&self.trailer, "Root"))
    }

    /// The stored bytes of every stream.
    fn streams(&self) -> BTreeSet<Vec<u8>> {
        self.objects
            .values()
            .filter_map(|object| object.data.clone())
            .collect()
    }

    /// Appends the pages under `node`, inheriting `resources` (7.7.3.4).
    ///
    /// # Errors
    ///
    /// When a node is not a referenced dictionary or over 32 deep, `Kids` is missing or a content not a stream.
    fn walk(
        &self,
        node: Value,
        inherited: Option<Value>,
        depth: u8,
        pages: &mut Vec<Page>,
    ) -> Result<(), String> {
        let Value::Reference(number) = node else {
            return Err(String::from("page tree node not a reference"));
        };
        if depth > 32 {
            return Err(String::from("page tree too deep"));
        }
        let dictionary = self.dictionary(node)?;
        let resources = dictionary
            .get(b"Resources".as_slice())
            .cloned()
            .or(inherited);
        if self.get(&dictionary, "Type") == name("Pages") {
            for kid in self.get(&dictionary, "Kids").array().ok_or("no kids")? {
                self.walk(kid, resources.clone(), depth.saturating_add(1), pages)?;
            }
            return Ok(());
        }
        let stored = dictionary
            .get(b"Contents".as_slice())
            .cloned()
            .unwrap_or(Value::Null);
        let parts = self
            .resolve(stored.clone())
            .array()
            .unwrap_or_else(|| vec![stored]);
        let contents = parts
            .iter()
            .map(|part| self.data(part).ok_or("content not a stream"))
            .collect::<Result<_, _>>()?;
        let mut streams = BTreeSet::new();
        if let Some(value) = resources.as_ref() {
            self.reach(value, false, &mut BTreeSet::new(), &mut streams);
        }
        pages.push(Page {
            contents,
            number,
            resources: streams,
        });
        Ok(())
    }
}

/// Reads tokens (7.2, 7.3).
struct Lexer<'data> {
    /// The next byte's offset.
    at: usize,
    /// The file.
    bytes: &'data [u8],
}

impl Lexer<'_> {
    /// Moves past the next byte.
    const fn bump(&mut self) {
        self.at = self.at.saturating_add(1);
    }

    /// The next byte.
    fn byte(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    /// A hexadecimal string's bytes, after its `<` (7.3.4.3).
    fn hex(&mut self) -> Vec<u8> {
        let mut digits = Vec::new();
        while let Some(byte) = self.byte() {
            self.bump();
            if byte == b'>' {
                break;
            }
            if let Some(digit) = char::from(byte).to_digit(16) {
                digits.push(u8::try_from(digit).unwrap_or_default());
            }
        }
        if digits.len() & 1 == 1 {
            digits.push(0);
        }
        digits
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&[high, low]| (high << 4_u8) | low)
            .collect()
    }

    /// A literal string's bytes, after its `(` (7.3.4.2).
    fn literal(&mut self) -> Vec<u8> {
        let (string, rest) = syntax::literal(self.bytes.get(self.at..).unwrap_or_default());
        self.at = self.bytes.len().saturating_sub(rest.len());
        string
    }

    /// A name's bytes, after its `/` (7.3.5).
    fn name(&mut self) -> Vec<u8> {
        let mut out = Vec::new();
        while let Some(byte) = self.byte()
            && regular(byte)
        {
            self.bump();
            let escaped = self
                .bytes
                .get(self.at..self.at.saturating_add(2))
                .filter(|_pair| byte == b'#')
                .and_then(|pair| str::from_utf8(pair).ok())
                .and_then(|pair| u8::from_str_radix(pair, 16).ok());
            if let Some(decoded) = escaped {
                self.at = self.at.saturating_add(2);
                out.push(decoded);
            } else {
                out.push(byte);
            }
        }
        out
    }

    /// Moves past white space and comments (7.2.3, 7.2.4).
    fn skip(&mut self) {
        while let Some(byte) = self.byte() {
            if byte == b'%' {
                while let Some(next) = self.byte()
                    && next != b'\n'
                    && next != b'\r'
                {
                    self.bump();
                }
            } else if b"\0\t\n\x0c\r ".contains(&byte) {
                self.bump();
            } else {
                break;
            }
        }
    }

    /// A stream's bytes up to `endstream`, after its `stream` keyword (7.3.8.1).
    ///
    /// # Errors
    ///
    /// When no `endstream` follows.
    fn stream(&mut self) -> Result<Vec<u8>, String> {
        if self.byte() == Some(b'\r') {
            self.bump();
        }
        if self.byte() == Some(b'\n') {
            self.bump();
        }
        let start = self.at;
        let rest = self.bytes.get(start..).unwrap_or_default();
        let length = rest
            .windows(9)
            .position(|window| window == b"endstream")
            .ok_or("no endstream")?;
        self.at = start.saturating_add(length).saturating_add(9);
        Ok(rest.get(..length).unwrap_or_default().to_vec())
    }

    /// The next token, if any.
    fn token(&mut self) -> Option<Token> {
        self.skip();
        let start = self.at;
        let first = self.byte()?;
        self.bump();
        Some(match first {
            b'[' => Token::ArrayStart,
            b']' => Token::ArrayEnd,
            b'<' if self.byte() == Some(b'<') => {
                self.bump();
                Token::DictionaryStart
            }
            b'>' if self.byte() == Some(b'>') => {
                self.bump();
                Token::DictionaryEnd
            }
            b'<' => Token::String(self.hex()),
            b'(' => Token::String(self.literal()),
            b'/' => Token::Name(self.name()),
            _ => {
                while let Some(byte) = self.byte()
                    && regular(byte)
                    && regular(first)
                {
                    self.bump();
                }
                let word = self.bytes.get(start..self.at).unwrap_or_default();
                if word.iter().any(u8::is_ascii_digit)
                    && word.iter().all(|byte| b"+-.0123456789".contains(byte))
                {
                    Token::Number(normalize(word))
                } else {
                    Token::Keyword(word.to_vec())
                }
            }
        })
    }

    /// The object that begins with `token` (7.3).
    ///
    /// # Errors
    ///
    /// When the object is malformed or a dictionary repeats a key.
    fn value(&mut self, token: Token) -> Result<Value, String> {
        Ok(match token {
            Token::ArrayStart => {
                let mut items = Vec::new();
                loop {
                    match self.token().ok_or("unterminated array")? {
                        Token::ArrayEnd => break,
                        item @ (Token::ArrayStart
                        | Token::DictionaryEnd
                        | Token::DictionaryStart
                        | Token::Keyword(_)
                        | Token::Name(_)
                        | Token::Number(_)
                        | Token::String(_)) => items.push(self.value(item)?),
                    }
                }
                Value::Array(items)
            }
            Token::DictionaryStart => {
                let mut entries = Dictionary::new();
                loop {
                    match self.token().ok_or("unterminated dictionary")? {
                        Token::DictionaryEnd => break,
                        Token::Name(key) => {
                            let next = self.token().ok_or("dictionary without value")?;
                            // No key twice (7.3.7).
                            if entries.insert(key, self.value(next)?).is_some() {
                                return Err(String::from("dictionary key repeated"));
                            }
                        }
                        Token::ArrayEnd
                        | Token::ArrayStart
                        | Token::DictionaryStart
                        | Token::Keyword(_)
                        | Token::Number(_)
                        | Token::String(_) => {
                            return Err(String::from("dictionary key not a name"));
                        }
                    }
                }
                Value::Dictionary(entries)
            }
            Token::Number(text) => {
                let saved = self.at;
                if !text.contains(['.', '-'])
                    && let Some(Token::Number(generation)) = self.token()
                    && !generation.contains(['.', '-'])
                    && let Some(Token::Keyword(word)) = self.token()
                    && word == b"R"
                {
                    return text
                        .parse()
                        .map(Value::Reference)
                        .map_err(|_err| String::from("bad object number"));
                }
                self.at = saved;
                Value::Number(text)
            }
            Token::Keyword(word) => match word.as_slice() {
                b"true" => Value::Bool(true),
                b"false" => Value::Bool(false),
                b"null" => Value::Null,
                _ => return Err(String::from("unexpected keyword")),
            },
            Token::Name(bytes) => Value::Name(bytes),
            Token::String(bytes) => Value::String(bytes),
            Token::ArrayEnd | Token::DictionaryEnd => {
                return Err(String::from("unexpected delimiter"));
            }
        })
    }
}

/// An indirect object.
#[derive(Eq, PartialEq)]
struct Object {
    /// A stream's stored bytes (7.3.8).
    data: Option<Vec<u8>>,
    /// The object, or a stream's dictionary.
    value: Value,
}

/// A page, read through its tree with inheritance (7.7.3.4).
struct Page {
    /// Its content streams' stored bytes, in order (7.7.3.3).
    contents: Vec<Vec<u8>>,
    /// Its object number.
    number: u32,
    /// The stored bytes of every stream its resources reach.
    resources: BTreeSet<Vec<u8>>,
}

/// An edited document saved encrypted, reopened with its user password and saved decrypted.
struct Saved {
    /// The decrypted save.
    #[cfg(feature = "rendering")]
    decrypted: Vec<u8>,
    /// The encrypted save.
    encrypted: Vec<u8>,
    /// The decrypted save, read here.
    file: File,
    /// The strings the first page's content holds, decoded by the library.
    shown: Vec<Vec<u8>>,
}

/// A directory removed when dropped.
struct Scratch(PathBuf);

impl Deref for Scratch {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _removed = fs::remove_dir_all(&self.0);
    }
}

/// A cross-reference table read here, and its trailer (ISO 32000-2:2020, 7.5.4, 7.5.5).
struct Section {
    /// By object number: the offset, or the next free object's number; the generation; whether
    /// in use.
    entries: BTreeMap<u32, (u64, u16, bool)>,
    /// The trailer dictionary.
    trailer: Dictionary,
}

/// Sets a save option.
type Setting = fn(&mut SaveOptions);

/// A token (7.2.3).
enum Token {
    /// `]`.
    ArrayEnd,
    /// `[`.
    ArrayStart,
    /// `>>`.
    DictionaryEnd,
    /// `<<`.
    DictionaryStart,
    /// A keyword or other regular characters.
    Keyword(Vec<u8>),
    /// A name, `#` escapes decoded.
    Name(Vec<u8>),
    /// A number, normalized.
    Number(String),
    /// A string's bytes.
    String(Vec<u8>),
}

/// An object (7.3); numbers are compared by normalized text, references by object number.
#[derive(Clone, Eq, PartialEq)]
enum Value {
    /// An array.
    Array(Vec<Self>),
    /// A boolean.
    Bool(bool),
    /// A dictionary.
    Dictionary(Dictionary),
    /// A name.
    Name(Vec<u8>),
    /// Null, or a missing entry.
    Null,
    /// A number without sign on zero, leading or trailing zeros.
    Number(String),
    /// An indirect reference's object number.
    Reference(u32),
    /// A string.
    String(Vec<u8>),
}

impl Value {
    /// The items, when an array.
    fn array(&self) -> Option<Vec<Self>> {
        if let Self::Array(items) = self.clone() {
            Some(items)
        } else {
            None
        }
    }

    /// The entries, when a dictionary.
    fn dictionary(&self) -> Option<Dictionary> {
        if let Self::Dictionary(entries) = self.clone() {
            Some(entries)
        } else {
            None
        }
    }

    /// Appends every string but a signature's `Contents`, which stays plain (7.6.2).
    fn strings(&self, found: &mut Vec<Vec<u8>>) {
        match self.clone() {
            Self::Array(items) => {
                for item in &items {
                    item.strings(found);
                }
            }
            Self::Dictionary(entries) => {
                let signature = entries.contains_key(b"ByteRange".as_slice());
                for (key, item) in &entries {
                    if !signature || key.as_slice() != b"Contents" {
                        item.strings(found);
                    }
                }
            }
            Self::String(bytes) => found.push(bytes),
            Self::Bool(_) | Self::Name(_) | Self::Null | Self::Number(_) | Self::Reference(_) => {}
        }
    }
}

/// A bookmark to a name only the catalog's `Dests` holds, not the `Dests` name tree, is written as
/// that name (ISO 32000-2:2020, 7.3.10 and 12.3.2.4).
///
/// # Errors
///
/// If a call fails or a `Dest` is not the name `/Chap1`.
#[test]
fn a_bookmark_to_a_name_only_the_catalog_dests_holds_is_written_as_a_name() -> Result<(), String> {
    for catalog in [
        "<< /Type /Catalog /Pages 2 0 R /Dests << /Chap1 [3 0 R /Fit] >> >>",
        "<< /Type /Catalog /Pages 2 0 R /Dests 5 0 R >>",
        // Read from memory: the first bookmark changed the catalog.
        "<< /Type /Catalog /Pages 2 0 R /Dests 1 0 R /Chap1 [3 0 R /Fit] >>",
    ] {
        ensure(
            named_dest(catalog)? == name("Chap1"),
            &format!("{catalog}: Dest not /Chap1"),
        )?;
    }
    Ok(())
}

/// A bookmark to a name the `Dests` name tree holds, even if the catalog's `Dests` holds it too,
/// or that neither holds, is written as a string (ISO 32000-2:2020, 12.3.2.4).
///
/// # Errors
///
/// If a call fails or a `Dest` is not the string `(Chap1)`.
#[test]
fn a_bookmark_to_a_name_the_dests_tree_holds_or_nothing_holds_is_written_as_a_string()
-> Result<(), String> {
    for catalog in [
        "<< /Type /Catalog /Pages 2 0 R /Dests << /Chap1 [3 0 R /Fit] >> /Names << /Dests << /Names [(Chap1) [3 0 R /Fit]] >> >> >>",
        "<< /Type /Catalog /Pages 2 0 R /Dests << /Chap2 [3 0 R /Fit] >> /Names << /Dests << /Names [(Chap2) [3 0 R /Fit]] >> >> >>",
        // A stream is no dictionary (7.3.8).
        "<< /Type /Catalog /Pages 2 0 R /Dests 4 0 R >>",
    ] {
        ensure(
            named_dest(catalog)? == Value::String(b"Chap1".to_vec()),
            &format!("{catalog}: Dest not (Chap1)"),
        )?;
    }
    Ok(())
}

/// Outside strict, a bookmark with a view is added on a page whose `MediaBox` is no rectangle.
///
/// Positions are measured as on a page without one, from US Letter's top-left, with a warning,
/// and the target reads back (ISO 32000-2:2020, 7.7.3.3, 12.3.2.2).
///
/// # Errors
///
/// If a call fails, no 7.7.3.3 warning is listed or the target does not read back.
#[test]
fn a_bookmark_with_a_view_is_added_on_a_page_with_a_malformed_box() -> Result<(), String> {
    const TARGET: &str = "#page=1&zoom=0,10,642";
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200] >>",
    ];
    let document =
        opened(pdf::file("2.0", "\r\n", &objects), "").map_err(|error| failure(&error))?;
    let mut options = AddBookmarkOptions::default();
    options.title = String::from("A");
    options.target = String::from(TARGET);
    drop(
        document
            .add_bookmark(None, &options)
            .map_err(|error| failure(&error))?,
    );
    let warnings = document.warnings().map_err(|error| failure(&error))?;
    let mut clauses = Vec::new();
    while let Some(deviation) = warnings.next().map_err(|error| failure(&error))? {
        clauses.push(deviation.clause);
    }
    ensure(
        clauses
            .iter()
            .any(|clause| clause == "ISO 32000-2:2020, 7.7.3.3"),
        &format!("warnings {}", clauses.join("; ")),
    )?;
    let target = opened(save(&document)?, "")
        .and_then(|reopened| reopened.bookmarks())
        .and_then(|bookmarks| bookmarks.next())
        .map_err(|error| failure(&error))?
        .ok_or("no bookmark")?
        .info()
        .map_err(|error| failure(&error))?
        .target;
    ensure(target == TARGET, &format!("target {target}"))
}

/// An `Info` the trailer holds directly, against Table 15, is encrypted by a save with new
/// passwords (ISO 32000-2:2020, 7.5.5, 7.6.2).
///
/// So for a split part; it reads back the same with the password.
///
/// # Errors
///
/// If a call fails, a string of it can be read or it reads back otherwise.
#[test]
fn a_direct_info_is_encrypted_when_saved() -> Result<(), String> {
    let path = "save/info-direct.pdf";
    let source = open(&corpus(path))?;
    let part = source
        .split(&by_pages(1))
        .and_then(|parts| parts.next())
        .map_err(|error| failure(&error))?
        .ok_or("no part")?;
    let file = parse(&read(&corpus(path))?)?;
    let info = file.get(&file.trailer, "Info");
    let mut secrets = Vec::new();
    info.strings(&mut secrets);
    let ciphers = [Cipher::Rc4, Cipher::Aes128, Cipher::Aes256];
    for (cipher, document) in ciphers
        .map(|cipher| [(cipher, &source), (cipher, &part)])
        .concat()
    {
        for optimizations in [vec![], vec![Optimization::ObjectStreams]] {
            let checked = || -> Result<(), String> {
                let mut options = protected(Some(cipher), ("user", ""), &[]);
                options.optimizations.clone_from(&optimizations);
                let written = saved(document, &options)?;
                let reread = opened(written.clone(), "user").map_err(|error| failure(&error))?;
                let again = parse(&plain(&reread)?)?;
                ensure(
                    secrets.len() == 2 && again.get(&again.trailer, "Info") == info,
                    "Info differs",
                )?;
                ensure_unreadable(written, &secrets)
            };
            checked().map_err(|error| format!("{}, {optimizations:?}: {error}", cipher.name()))?;
        }
    }
    Ok(())
}

/// A document opened with the user password alone saves to a file that opens with the source's
/// passwords (ISO 32000-2:2020, 7.6.4.3).
///
/// Unless the user password is empty, it opens with no other.
///
/// # Errors
///
/// If a call fails, the saved file does not open so or its title does not read back.
#[test]
fn a_document_opened_with_the_user_password_saves_with_both() -> Result<(), String> {
    keeps_both_passwords(false)
}

/// A Gray save of a page drawing 200 forms deepest first, each drawing the next, fits 240 KiB of
/// stack: about twice what it takes, and half what it took recursing once per form (ISO
/// 32000-2:2020, 8.10).
///
/// # Errors
///
/// If a call fails.
#[cfg(feature = "rendering")]
#[test]
fn a_gray_save_of_chained_forms_fits_a_small_stack() -> Result<(), String> {
    let document = open(&corpus("optimize/gray-forms-chain.pdf"))?;
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    let sink = Sink::in_memory(&MemorySinkOptions::default()).map_err(|error| failure(&error))?;
    let saved = thread::Builder::new()
        .stack_size(0x3_C000)
        .spawn(move || document.save(&sink, None, &options).map(drop))
        .map_err(|error| error.to_string())?
        .join()
        .map_err(|_panic| String::from("the save panicked"))?;
    saved.map_err(|error| failure(&error))
}

/// A Gray save that also downsamples images is refused where its content takes more work than
/// allowed.
///
/// A page lists 4,000 times a widget of 1,000 numbers without an appearance
/// (ISO 32000-2:2020, 12.5.5).
///
/// # Errors
///
/// If a call fails or the save ends otherwise.
#[cfg(feature = "rendering")]
#[test]
fn a_gray_save_past_its_work_is_refused() -> Result<(), String> {
    let objects = [
        String::from("<< /Type /Catalog /Pages 2 0 R >>"),
        String::from("<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 9 9] >>"),
        format!(
            "<< /Type /Page /Parent 2 0 R /Annots [{}] >>",
            "4 0 R ".repeat(4_000)
        ),
        format!(
            "<< /Subtype /Widget /Rect [0 0 9 9] /Numbers [{}] >>",
            "0 ".repeat(1_000)
        ),
    ];
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(pdf::file("1.7", " \n", &objects));
    let mut limits = ResourcePolicyOptions::default();
    limits.decoded_limit = Some(0x10_0000);
    let document = Source::from_bytes(&source)
        .and_then(|found| {
            let policy = ResourcePolicy::new(&limits)?;
            Document::open(&found, Some(&policy), &OpenOptions::default())
        })
        .map_err(|error| failure(&error))?;
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    options.image_resolution = Some(1);
    let sink = Sink::in_memory(&MemorySinkOptions::default()).map_err(|error| failure(&error))?;
    let got = document
        .save(&sink, None, &options)
        .map_or_else(|error| error.code().name(), |_report| "ok");
    ensure(got == ErrorCode::LimitExceeded.name(), got)
}

/// A document opened with the owner password saves by default to a file that opens with the
/// source's passwords (ISO 32000-2:2020, 7.6.4.3).
///
/// Unless the user password is empty, it opens with no other.
///
/// # Errors
///
/// If a call fails, the saved file does not open so or its title does not read back.
#[test]
fn a_kept_encryption_opens_with_the_sources_passwords() -> Result<(), String> {
    keeps_both_passwords(true)
}

/// A Gray save of a mesh whose `Function` is null, its colours on a line whose grey bends, writes
/// a grey function, its key once (ISO 32000-2:2020, 7.3.7, 8.7.4.5.5).
///
/// # Errors
///
/// If a call fails or the saved mesh is not grey, lacks its function or names it twice.
#[cfg(feature = "rendering")]
#[test]
fn a_mesh_greyed_along_a_line_names_its_function_once() -> Result<(), String> {
    let document = open(&corpus("optimize/gray-mesh-line-null.pdf"))?;
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    let sink = Sink::in_memory(&MemorySinkOptions::default()).map_err(|error| failure(&error))?;
    let _report = document
        .save(&sink, None, &options)
        .map_err(|error| failure(&error))?;
    let file = parse(&sink.take_bytes().map_err(|error| failure(&error))?)?;
    let resources = file.dictionary(file.get(&first_page(&file)?, "Resources"))?;
    let shadings = file.dictionary(file.get(&resources, "Shading"))?;
    let mesh = file.dictionary(file.get(&shadings, "Sh0"))?;
    ensure(
        file.get(&mesh, "ColorSpace") == name("DeviceGray"),
        "the mesh is not grey",
    )?;
    ensure(
        file.get(&mesh, "Function") != Value::Null,
        "no grey function",
    )
}

/// No string or stream of a source can be read in it saved with a password, not in an object stream
/// inflated either (ISO 32000-2:2020, 7.6.2).
///
/// A signature's `Contents`, the cross-reference stream (7.5.8.2) and the file identifier (14.4) may
/// stay plain.
///
/// # Errors
///
/// If a call fails or a string or stream of the source can be read.
#[test]
fn a_protected_save_leaves_no_source_data_readable() -> Result<(), String> {
    for path in PLAIN {
        let bytes = read(&corpus(path))?;
        let source = parse(&bytes)?;
        let mut secrets: Vec<Vec<u8>> = source.streams().into_iter().collect();
        for object in source.objects.values() {
            object.value.strings(&mut secrets);
        }
        ensure(
            !secrets.is_empty() && secrets.iter().all(|secret| secret.len() > 4),
            &format!("{path}: nothing to look for, or too short"),
        )?;
        let document = opened(bytes, "").map_err(|error| failure(&error))?;
        for cipher in [Cipher::Rc4, Cipher::Aes128, Cipher::Aes256] {
            for optimizations in [vec![], vec![Optimization::ObjectStreams]] {
                let case = format!("{path}, {}, {optimizations:?}", cipher.name());
                let mut options = protected(Some(cipher), ("secret", ""), &[]);
                options.optimizations = optimizations;
                let written =
                    saved(&document, &options).map_err(|error| format!("{case}: {error}"))?;
                ensure_unreadable(written, &secrets).map_err(|error| format!("{case}: {error}"))?;
            }
        }
    }
    Ok(())
}

/// A save whose protection is refused writes nothing (ISO 32000-2:2020, 7.6.4).
///
/// So for a password or restriction without a cipher, a cipher without a password, an RC4 or
/// AES-128 password `PDFDocEncoding` lacks a character of (7.6.4.3.2), and an AES-256 one with a code
/// point RFC 3454 prohibits (C.7) or leaves unassigned (A.1), as RFC 4013 tells for stored strings.
///
/// # Errors
///
/// If a call fails, a save does not fail with `InvalidArgument` or one writes a byte.
#[test]
fn a_refused_protection_writes_nothing() -> Result<(), String> {
    let document = open(&corpus("page-count/one-page.pdf"))?;
    let mut refused = Vec::new();
    for cipher in [None, Some(Cipher::Unencrypted)] {
        refused.extend([
            (cipher, ("secret", ""), vec![]),
            (cipher, ("", "secret"), vec![]),
            (cipher, ("", ""), vec![Permission::Print]),
        ]);
    }
    for cipher in [Cipher::Rc4, Cipher::Aes128, Cipher::Aes256] {
        refused.push((Some(cipher), ("", ""), vec![]));
    }
    for passwords in [("cafe\u{301}", ""), ("user", "\u{416}")] {
        refused.push((Some(Cipher::Rc4), passwords, vec![]));
        refused.push((Some(Cipher::Aes128), passwords, vec![]));
    }
    for passwords in [("a\u{2FF0}b", ""), ("user", "smile\u{1F600}")] {
        refused.push((Some(Cipher::Aes256), passwords, vec![]));
    }
    for (cipher, passwords, restrictions) in refused {
        let collected = Arc::new(Collected(Mutex::new(Vec::new())));
        let append: Arc<dyn Append> = Arc::<Collected>::clone(&collected);
        let sink = Sink::from_append(&append, &AppendSinkOptions::default())
            .map_err(|error| failure(&error))?;
        let code = document
            .save(&sink, None, &protected(cipher, passwords, &restrictions))
            .err()
            .map(|error| error.code().name());
        let written = collected
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len();
        ensure(
            code == Some(ErrorCode::InvalidArgument.name()) && written == 0,
            &format!(
                "{:?}, {passwords:?}, {restrictions:?}: {code:?} with {written} bytes written",
                cipher.map(Cipher::name)
            ),
        )?;
    }
    Ok(())
}

/// A dictionary of tens of thousands of keys, each repeated, saves each key once with its last
/// value (ISO 32000-2:2020, 7.3.7).
///
/// # Errors
///
/// If a call fails or a key is not written once with its last value.
#[test]
fn a_repeated_key_keeps_its_last_value() -> Result<(), String> {
    const KEYS: u32 = 40_000;
    let mut text = String::from("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 10 10]");
    for pass in 0..2 {
        for key in 0..KEYS {
            write!(text, " /K{key} {}", key + pass).map_err(|error| error.to_string())?;
        }
    }
    text.push_str(" >>");
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        text.as_str(),
    ];
    let mut options = BytesSourceOptions::default();
    options.bytes = Arc::new(pdf::file("2.0", "\r\n", &objects));
    let document = Source::from_bytes(&options)
        .and_then(|source| Document::open(&source, None, &OpenOptions::default()))
        .map_err(|error| failure(&error))?;
    let saved = save(&document)?;
    let keys = saved
        .windows(3)
        .filter(|window| window.starts_with(b"/K") && window.get(2).is_some_and(u8::is_ascii_digit))
        .count();
    ensure(keys == 40_000, &format!("{keys} keys written, not {KEYS}"))?;
    let file = parse(&saved)?;
    let page = first_page(&file)?;
    ensure(
        (0..KEYS).all(|key| {
            page.get(format!("K{key}").as_bytes()) == Some(&number(&(key + 1).to_string()))
        }),
        "a key lost its last value",
    )
}

/// A save that encrypts reads a long `Filter` array many streams share once to find a `Crypt` filter
/// (ISO 32000-2:2020, 7.4.10).
///
/// It reads at most three times what an unprotected save does: two passes (14.4) and that array.
///
/// Where that array begins with `Crypt`, so that each stream would hold the rest, it fails.
///
/// # Errors
///
/// If a call fails, the save reads more or that of the array with `Crypt` does not fail.
#[test]
fn a_shared_filter_array_is_not_read_for_each_stream() -> Result<(), String> {
    let bytes = seeded("save/protect-shared-filters.pdf")?;
    let served = |options: &SaveOptions| -> Result<u64, String> {
        let counting = Arc::new(Counting {
            bytes: bytes.clone(),
            served: AtomicU64::new(0),
        });
        let read_at: Arc<dyn ReadAt> = Arc::<Counting>::clone(&counting);
        let document = Source::from_read_at(&read_at, &ReadAtSourceOptions::default())
            .and_then(|source| Document::open(&source, None, &OpenOptions::default()))
            .map_err(|error| failure(&error))?;
        let opened = counting.served.load(Ordering::Relaxed);
        let _saved = saved(&document, options)?;
        Ok(counting
            .served
            .load(Ordering::Relaxed)
            .saturating_sub(opened))
    };
    let plain = served(&SaveOptions::default())?;
    let options = protected(Some(Cipher::Rc4), ("secret", ""), &[]);
    let encrypted = served(&options)?;
    ensure(
        encrypted <= plain.saturating_mul(3),
        &format!("{encrypted} bytes read, {plain} unprotected"),
    )?;
    let names = b"[/A /A ";
    let at = bytes
        .windows(names.len())
        .position(|window| window == names)
        .ok_or("no array")?;
    let mut crypt = bytes.clone();
    let _names: Vec<u8> = crypt
        .splice(at..at.saturating_add(names.len()), *b"[/Crypt")
        .collect();
    let document = opened(crypt, "").map_err(|error| failure(&error))?;
    let sink = Sink::in_memory(&MemorySinkOptions::default()).map_err(|error| failure(&error))?;
    let code = document
        .save(&sink, None, &options)
        .err()
        .map(|error| error.code().name());
    ensure(
        code == Some(ErrorCode::LimitExceeded.name()),
        &format!("beginning with Crypt: {code:?}"),
    )
}

/// An Info added to a file whose trailer `Size` is below its objects' numbers takes no number in
/// use: the page stays a page (ISO 32000-2:2020, 7.5.4, 7.5.5, 14.3.3).
///
/// # Errors
///
/// If a call fails or the page loses its `MediaBox` or the Info its title.
#[test]
fn a_small_size_loses_no_object() -> Result<(), String> {
    let document = open(&corpus("save/small-size.pdf"))?;
    let mut options = SetInfoDictionaryOptions::default();
    options.title = Some(String::from("Small"));
    document
        .set_info_dictionary(&options)
        .map_err(|error| failure(&error))?;
    let file = parse(&save(&document)?)?;
    let page = first_page(&file)?;
    ensure(
        file.get(&page, "MediaBox") == Value::Array(["0", "0", "300", "400"].map(number).to_vec()),
        "the page lost its MediaBox",
    )?;
    let info = file.dictionary(file.get(&file.trailer, "Info"))?;
    ensure(
        file.get(&info, "Title") == Value::String(b"Small".to_vec()),
        "the Info lost its Title",
    )
}

/// A source without a file identifier, of revision 4, whose key then takes an empty first
/// element, or of 6, saves to a file that has one and opens with both passwords (ISO
/// 32000-2:2020, 7.6.4.3, 14.4).
///
/// # Errors
///
/// If a call fails, the saved file has no identifier, does not open so or its title does not
/// read back.
#[test]
fn a_source_without_an_identifier_saves_openable() -> Result<(), String> {
    for (path, cipher) in [
        ("encryption/r4-aes-128-no-id.pdf", Cipher::Aes128),
        ("encryption/r6-aes-256-no-id.pdf", Cipher::Aes256),
    ] {
        let checked = || -> Result<(), String> {
            let bytes = user_save(path)?;
            let file = parse(&bytes)?;
            ensure(
                file.get(&file.trailer, "ID")
                    .array()
                    .is_some_and(|pair| pair.len() == 2),
                "no file identifier",
            )?;
            let document = kept(&bytes, ("user", "owner"), cipher)?;
            ensure(
                title(&document)? == "Secret title",
                "the title does not read back",
            )
        };
        checked().map_err(|error| format!("{path}: {error}"))?;
    }
    Ok(())
}

/// A stream that is its own filter, which other streams name too, saves encrypted, and that saves
/// again, each reference kept: a filter is a name (ISO 32000-2:2020, 7.3.8.2, 7.4.10).
///
/// # Errors
///
/// If a call fails, or the last save holds not one such stream or no other of its filter.
#[test]
fn a_stream_that_is_its_own_filter_saves_encrypted_and_again() -> Result<(), String> {
    let document =
        opened(seeded("save/protect-filter-looped.pdf")?, "").map_err(|error| failure(&error))?;
    let options = protected(Some(Cipher::Rc4), ("user", ""), &[]);
    let encrypted = opened(saved(&document, &options)?, "user").map_err(|error| failure(&error))?;
    let file = parse(&plain(&encrypted)?)?;
    let filters: Vec<(u32, u32)> = file
        .objects
        .iter()
        .filter_map(|(&number, object)| {
            let dictionary = object.value.dictionary()?;
            if let Some(&Value::Reference(filter)) = dictionary.get(b"Filter".as_slice()) {
                Some((number, filter))
            } else {
                None
            }
        })
        .collect();
    let looped: Vec<u32> = filters
        .iter()
        .filter(|pair| pair.0 == pair.1)
        .map(|pair| pair.0)
        .collect();
    ensure(
        matches!(*looped, [own] if filters.len() > 1 && filters.iter().all(|pair| pair.1 == own)),
        &format!("streams and their filters: {filters:?}"),
    )
}

/// With `allow_loss`, a link to a page in another part keeps its rectangle and appearance and
/// loses its destination (ISO 32000-2:2020, 12.5.5, 12.5.6.5).
///
/// # Errors
///
/// If a call fails or the link changes its rectangle or appearance, or keeps a target.
#[test]
fn allow_loss_keeps_the_appearance_of_an_outside_link() -> Result<(), String> {
    let path = "split/outside-link.pdf";
    let source = parse(&read(&corpus(path))?)?;
    let source_page = source
        .pages()?
        .first()
        .map(|page| page.number)
        .ok_or("no page")?;
    let original = source.annotation(source_page, 0)?;
    let mut options = by_pages(1);
    options.allow_loss = true;
    let saved = parts(path, &options)?;
    ensure(saved.len() == 2, "not two parts")?;
    let file = parse(saved.first().ok_or("no part")?)?;
    let page = file
        .pages()?
        .first()
        .map(|page| page.number)
        .ok_or("no page")?;
    let link = file.annotation(page, 0)?;
    ensure(file.get(&link, "Subtype") == name("Link"), "not a link")?;
    ensure(
        file.get(&link, "Rect") == source.get(&original, "Rect"),
        "rectangle changed",
    )?;
    ensure(
        file.appearance(&link).is_some() && file.appearance(&link) == source.appearance(&original),
        "appearance stream bytes changed",
    )?;
    ensure(
        !link.contains_key(b"Dest".as_slice()) && !link.contains_key(b"A".as_slice()),
        "link keeps a target",
    )
}

/// With `allow_loss`, a `GoTo` action to a page in another part gives way to its next action,
/// so no part holds one without its required `D` (ISO 32000-2:2020, 12.6.2, 12.6.4.2 Table 202).
///
/// # Errors
///
/// If a call fails, the parts are not three, or one holds a `GoTo` action without `D`.
#[test]
fn allow_loss_leaves_no_goto_action_without_destination() -> Result<(), String> {
    /// Whether `value` holds a `GoTo` action without `D`.
    fn bare(value: &Value) -> bool {
        match *value {
            Value::Array(ref items) => items.iter().any(bare),
            Value::Dictionary(ref entries) => {
                entries.get(b"S".as_slice()) == Some(&name("GoTo"))
                    && !entries.contains_key(b"D".as_slice())
                    || entries.values().any(bare)
            }
            Value::Bool(_)
            | Value::Name(_)
            | Value::Null
            | Value::Number(_)
            | Value::Reference(_)
            | Value::String(_) => false,
        }
    }
    let mut options = by_pages(1);
    options.allow_loss = true;
    let saved = parts("split/outside-actions.pdf", &options)?;
    ensure(saved.len() == 3, "not three parts")?;
    for bytes in &saved {
        let file = parse(bytes)?;
        ensure(
            !file.objects.values().any(|object| bare(&object.value)),
            "a GoTo action without D",
        )?;
    }
    Ok(())
}

/// Two AES saves with the same options differ, as each initialization vector is random (ISO
/// 32000-2:2020, 7.6.3.1), and decrypt to the objects of an unencrypted save.
///
/// # Errors
///
/// If a call fails, the saves do not differ or an object does.
#[test]
fn an_aes_save_decrypts_to_the_same_objects() -> Result<(), String> {
    let decrypt = protected(Some(Cipher::Unencrypted), ("", ""), &[]);
    for path in PLAIN {
        let source = open(&corpus(path))?;
        let expected = parse(&saved(&source, &decrypt)?)?;
        for cipher in [Cipher::Aes128, Cipher::Aes256] {
            let checked = || -> Result<(), String> {
                let options = protected(Some(cipher), ("user", "owner"), &[Permission::Copy]);
                let first = saved(&source, &options)?;
                let second = saved(&source, &options)?;
                ensure(first != second, "two saves give the same bytes")?;
                for bytes in [first, second] {
                    let document = kept(&bytes, ("user", "owner"), cipher)?;
                    ensure(
                        parse(&saved(&document, &decrypt)?)?.objects == expected.objects,
                        "the objects differ",
                    )?;
                }
                Ok(())
            };
            checked().map_err(|error| format!("{path}, {}: {error}", cipher.name()))?;
        }
    }
    Ok(())
}

/// A Gray save greys an appearance that only a repair during it finds, for a widget met before.
///
/// Both pages' widget has its `AP` in object 9, past the table, and the offset of the second page or
/// of its content is wrong (ISO 32000-2:2020, 7.5.4, 10.4.2.2, 12.5.5).
///
/// # Errors
///
/// If a call fails or the appearance's red is not the grey 0.3.
#[cfg(feature = "rendering")]
#[test]
fn an_appearance_a_repair_finds_during_a_gray_save_is_greyed() -> Result<(), String> {
    let page = |content: u32| {
        format!("<< /Type /Page /Parent 2 0 R /Contents {content} 0 R /Annots [5 0 R] >>")
    };
    let objects = [
        String::from("<< /Type /Catalog /Pages 2 0 R >>"),
        String::from("<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 9 9] >>"),
        page(6),
        page(7),
        String::from("<< /Subtype /Widget /Rect [0 0 9 9] /AP 9 0 R >>"),
        String::from("<< /Length 12 >>\nstream\n0 0 9 9 re f\nendstream"),
        String::from("<< /Length 12 >>\nstream\n0 0 9 9 re f\nendstream"),
        // Object 9 follows in the same entry, so the table ends before it.
        String::from(
            "<< /Subtype /Form /BBox [0 0 9 9] /Length 21 >>\nstream\n1 0 0 rg 0 0 9 9 re f\nendstream\nendobj\n9 0 obj\n<< /N 8 0 R >>",
        ),
    ];
    let (bytes, offsets) = pdf::laid("1.7", " \n", &objects);
    let laid = String::from_utf8(bytes).map_err(|error| error.to_string())?;
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    for wrong in [4_usize, 7] {
        let offset = offsets.get(wrong - 1).ok_or("no offset")?;
        let file = laid.replace(
            &format!("{offset:010} 00000 n"),
            &format!("{:010} 00000 n", offset + 7),
        );
        let document = opened(file.into_bytes(), "").map_err(|error| failure(&error))?;
        let streams = inflated(&parse(&saved(&document, &options)?)?)?;
        ensure(
            streams.iter().any(|data| holds(data, "0.3 g"))
                && !streams.iter().any(|data| holds(data, " rg")),
            &format!("offset {wrong} wrong: the appearance is not grey"),
        )?;
    }
    Ok(())
}

/// After each edit or save option, the saved file stays encrypted and, reopened with the user
/// password, reads back the change; redacted text is gone once decrypted (ISO 32000-2:2020,
/// 7.6.3, 12.5.6.23).
///
/// # Errors
///
/// If a call fails, a saved file is not encrypted as the source or does not read back its change.
#[test]
fn an_edited_encrypted_document_saves_encrypted_and_reads_back() -> Result<(), String> {
    let edits: [(&str, Edit, Check); 6] = [
        ("rotate_by", rotated, |saved| {
            ensure(
                saved.file.get(&first_page(&saved.file)?, "Rotate") == number("90"),
                "the page is not turned",
            )
        }),
        ("add_bookmark", bookmarked, |saved| {
            let file = &saved.file;
            let outlines = file.dictionary(file.get(&file.root()?, "Outlines"))?;
            let first = file.dictionary(file.get(&outlines, "First"))?;
            ensure(
                file.get(&first, "Title") == Value::String(b"Kept".to_vec()),
                "no bookmark Kept",
            )
        }),
        ("insert_pages", inserted, |saved| {
            let pages = saved.file.pages()?;
            ensure(
                pages.len() == 2
                    && pages
                        .get(1)
                        .is_some_and(|page| page.contents == [INSERTED.to_vec()]),
                "the inserted page is not second with its content",
            )
        }),
        (
            "CompressStreams",
            |_document| Ok(optimized(Optimization::CompressStreams)),
            |saved| {
                let image = image(&saved.file)?;
                let filter = saved.file.get(&image, "Filter");
                ensure(
                    filter == name("FlateDecode")
                        || filter == Value::Array(vec![name("FlateDecode")]),
                    "the image is not compressed",
                )
            },
        ),
        (
            "Deduplicate",
            |_document| Ok(optimized(Optimization::Deduplicate)),
            |saved| {
                let file = &saved.file;
                let resources = file.dictionary(file.get(&first_page(file)?, "Resources"))?;
                let forms = file.dictionary(file.get(&resources, "XObject"))?;
                ensure(
                    forms.get(b"Fm0".as_slice()) == forms.get(b"Fm1".as_slice()),
                    "the equal forms are not one object",
                )
            },
        ),
        (
            "ObjectStreams",
            |_document| Ok(optimized(Optimization::ObjectStreams)),
            |saved| {
                ensure(
                    parse(&saved.encrypted)?.objects.values().any(|object| {
                        object.value.dictionary().is_some_and(|entries| {
                            entries.get(b"Type".as_slice()) == Some(&name("ObjStm"))
                        })
                    }),
                    "no object stream",
                )
            },
        ),
    ];
    for (edit, change, check) in edits.into_iter().chain(rendered()) {
        let checked = || -> Result<(), String> {
            let document =
                opened(read(&corpus(EDITED))?, "user").map_err(|error| failure(&error))?;
            let options = change(&document).map_err(|error| failure(&error))?;
            let encrypted = saved(&document, &options)?;
            let reopened = kept(&encrypted, ("user", "owner"), Cipher::Aes128)?;
            let decrypted = plain(&reopened)?;
            let file = parse(&decrypted)?;
            let saved = Saved {
                #[cfg(feature = "rendering")]
                decrypted,
                encrypted,
                file,
                shown: shown(&reopened)?,
            };
            ensure(
                saved.shown.iter().any(|string| string == b"Public"),
                "the content does not read back",
            )?;
            check(&saved)
        };
        checked().map_err(|error| format!("{edit}: {error}"))?;
    }
    Ok(())
}

/// An incremental save appends an update to the source's bytes (ISO 32000-2:2020, 7.5.6).
///
/// After the source's bytes come the changed page under the source's number and generation, a
/// cross-reference table locating it, a trailer whose `Prev` is the source's `startxref`, and a
/// `startxref` naming the table (7.5.4, 7.5.5).
///
/// # Errors
///
/// If a call fails or the output is not so.
#[test]
fn an_incremental_save_appends_an_update_to_the_sources_bytes() -> Result<(), String> {
    let path = corpus("page-count/one-page.pdf");
    let source = read(&path)?;
    let document = open(&path)?;
    let _options = rotated(&document).map_err(|error| failure(&error))?;
    let bytes = incremental(&document)?.1;
    let _added = update(&source, &bytes)?;
    let at = startxref(&bytes)?;
    ensure(at >= source.len(), "startxref names the source's table")?;
    let section = table(&bytes, at)?;
    let &(offset, generation, in_use) = section.entries.get(&3).ok_or("no entry for the page")?;
    ensure(
        in_use && generation == 0,
        "the page's entry is not in use, generation 0",
    )?;
    let start = usize::try_from(offset).map_err(|error| error.to_string())?;
    ensure(start >= source.len(), "the page's entry names the source")?;
    let (object, kept, page) = indirect(&bytes, start)?;
    ensure((object, kept) == (3, 0), "the entry names another object")?;
    ensure(
        page.dictionary()
            .and_then(|entries| entries.get(b"Rotate".as_slice()).cloned())
            == Some(number("90")),
        "the appended page is not turned",
    )?;
    ensure(
        section.trailer.get(b"Prev".as_slice()) == Some(&number(&startxref(&source)?.to_string())),
        "Prev is not the source's startxref",
    )?;
    ensure(
        section.trailer.get(b"Root".as_slice()) == Some(&Value::Reference(1)),
        "Root is not the source's",
    )
}

/// An incremental save encrypts with the source's key (ISO 32000-2:2020, 7.6.2, 7.6.3).
///
/// An encrypted source edited with a new string and new streams saves after its bytes; the update
/// holds neither in plain text, and the file opens with the source's passwords and reads both
/// back.
///
/// # Errors
///
/// If a call fails or a check does not hold.
#[test]
fn an_incremental_save_encrypts_with_the_sources_key() -> Result<(), String> {
    const TITLE: &str = "Appended title";
    for (path, user, owner, cipher) in ENCRYPTED {
        let checked = || -> Result<(), String> {
            let source = read(&corpus(path))?;
            let document = opened(source.clone(), user).map_err(|error| failure(&error))?;
            let mut info = SetInfoDictionaryOptions::default();
            info.title = Some(String::from(TITLE));
            document
                .set_info_dictionary(&info)
                .map_err(|error| failure(&error))?;
            let _options = inserted(&document).map_err(|error| failure(&error))?;
            let bytes = incremental(&document)?.1;
            let added = update(&source, &bytes)?;
            ensure(!holds(added, TITLE), "the new title is in plain text")?;
            ensure(
                !holds(added, "(Inserted) Tj"),
                "the new content is in plain text",
            )?;
            let reopened = kept(&bytes, (user, owner), cipher)?;
            ensure(
                title(&reopened)? == TITLE,
                "the new title does not read back",
            )?;
            let pages = parse(&plain(&reopened)?)?.pages()?;
            ensure(
                pages.len() == 2
                    && pages
                        .get(1)
                        .is_some_and(|page| page.contents == [INSERTED.to_vec()]),
                "the inserted page does not read back",
            )
        };
        checked().map_err(|error| format!("{path}: {error}"))?;
    }
    Ok(())
}

/// An object no longer reached is freed in the update (ISO 32000-2:2020, 7.5.4).
///
/// Here an annotation removed from its page (12.5.2): its entry is free with the next generation,
/// and object 0's entry heads the free list through it to the source's head; the file opens
/// strict without it.
///
/// # Errors
///
/// If a call fails or a check does not hold.
#[test]
fn an_incremental_save_frees_a_deleted_object() -> Result<(), String> {
    let path = corpus("redact/annotations.pdf");
    let source = read(&path)?;
    let annots = first_page(&parse(&source)?)?
        .get(b"Annots".as_slice())
        .and_then(Value::array)
        .ok_or("no Annots")?;
    let Some(&Value::Reference(deleted)) = annots.first() else {
        return Err(String::from("the first annotation is not indirect"));
    };
    let listed = table(&source, startxref(&source)?)?.entries;
    let &(head, _, _) = listed.get(&0).ok_or("the source has no entry 0")?;
    let &(_, generation, _) = listed
        .get(&deleted)
        .ok_or("the source has no entry for the annotation")?;
    let document = open(&path)?;
    document
        .page(&PageOptions::default())
        .and_then(|page| page.annotations())
        .and_then(|annotations| annotations.next())
        .map_err(|error| failure(&error))?
        .ok_or("no annotation")?
        .delete(&DeleteAnnotationOptions::default())
        .map_err(|error| failure(&error))?;
    let bytes = incremental(&document)?.1;
    let _added = update(&source, &bytes)?;
    let entries = table(&bytes, startxref(&bytes)?)?.entries;
    let free: Vec<u32> = entries
        .iter()
        .filter(|entry| !entry.1.2)
        .map(|entry| *entry.0)
        .collect();
    ensure(
        free == [0, deleted],
        &format!("free entries {free:?}, not 0 and {deleted}"),
    )?;
    ensure(
        entries.get(&0) == Some(&(u64::from(deleted), 0xFFFF, false)),
        "entry 0 does not head the free list at the annotation",
    )?;
    ensure(
        entries.get(&deleted) == Some(&(head, generation.saturating_add(1), false)),
        "the annotation's entry does not lead to the source's head with the next generation",
    )?;
    let reopened = strict(bytes, "")?;
    let annotations = reopened
        .page(&PageOptions::default())
        .and_then(|page| page.annotations())
        .map_err(|error| failure(&error))?;
    let mut count = 0_usize;
    while annotations
        .next()
        .map_err(|error| failure(&error))?
        .is_some()
    {
        count = count.saturating_add(1);
    }
    ensure(
        count.saturating_add(1) == annots.len(),
        &format!("{count} annotations, not one fewer than {}", annots.len()),
    )?;
    unwarned(&reopened)
}

/// An incremental save that cannot keep the source's objects fails `IncrementalRefused` with
/// nothing written (ISO 32000-2:2020, 7.5.6).
///
/// So after redaction, for a created document, a split part or a source rebuilt from damage, and
/// with each option that rewrites the source's objects.
///
/// # Errors
///
/// If a call fails, or a save does not fail so or writes bytes.
#[test]
fn an_incremental_save_is_refused_with_nothing_written() -> Result<(), String> {
    let options: [(&str, Setting); 10] = [
        ("cipher Unencrypted", |options| {
            options.cipher = Some(Cipher::Unencrypted);
        }),
        ("cipher Aes256", |options| {
            options.cipher = Some(Cipher::Aes256);
        }),
        ("optimizations", |options| {
            options.optimizations = vec![Optimization::CompressStreams];
        }),
        ("color_space", |options| {
            options.color_space = Some(ColorSpace::Gray);
        }),
        ("image_quality", |options| options.image_quality = Some(50)),
        ("image_resolution", |options| {
            options.image_resolution = Some(72);
        }),
        ("version", |options| {
            let mut version = Version::default();
            version.major = 1;
            version.minor = 7;
            options.version = Some(version);
        }),
        ("passwords", |options| {
            options.user_password = String::from("user");
            options.owner_password = String::from("owner");
        }),
        ("restrictions", |options| {
            options.restrictions = vec![Permission::Print];
        }),
        ("standards", |options| {
            options.standards = vec![Standard::PdfA2B];
        }),
    ];
    let turned = |relative: &str| -> Result<Document, String> {
        let document = open(&corpus(relative))?;
        let _options = rotated(&document).map_err(|error| failure(&error))?;
        Ok(document)
    };
    let mut incremental = SaveOptions::default();
    incremental.mode = SaveMode::Incremental;
    let created =
        Document::create(None, &CreateOptions::default()).map_err(|error| failure(&error))?;
    drop(
        created
            .insert_blank_page(&InsertBlankPageOptions::default())
            .map_err(|error| failure(&error))?,
    );
    let part = open(&corpus("split/pages.pdf"))?
        .split(&by_pages(1))
        .and_then(|parts| parts.next())
        .map_err(|error| failure(&error))?
        .ok_or("no part")?;
    // Changed, the save finds the embedded files, reading object 8, which rebuilds the table.
    let walking = opened(
        read(&corpus("encryption/r4-aes-128-eff-rebuilt-walking.pdf"))?,
        "user",
    )
    .map_err(|error| failure(&error))?;
    let _turned = rotated(&walking).map_err(|error| failure(&error))?;
    let mut cases = vec![
        ("create", created, incremental.clone()),
        ("split", part, incremental.clone()),
        (
            "rebuilt",
            turned("repair/xref-missing.pdf")?,
            incremental.clone(),
        ),
        ("rebuilt by the save", walking, incremental.clone()),
    ];
    #[cfg(feature = "rendering")]
    {
        let document = opened(read(&corpus(EDITED))?, "user").map_err(|error| failure(&error))?;
        let _options = redacted(&document).map_err(|error| failure(&error))?;
        cases.push(("apply_redactions", document, incremental.clone()));
    }
    for (name, set) in options {
        let mut chosen = incremental.clone();
        set(&mut chosen);
        cases.push((name, turned("page-count/one-page.pdf")?, chosen));
    }
    for (name, document, chosen) in cases {
        let sink =
            Sink::in_memory(&MemorySinkOptions::default()).map_err(|error| failure(&error))?;
        let got = document
            .save(&sink, None, &chosen)
            .map_or_else(|error| error.code().name(), |_report| "ok");
        ensure(
            got == ErrorCode::IncrementalRefused.name(),
            &format!("{name}: {got}, not IncrementalRefused"),
        )?;
        ensure(
            sink.take_bytes()
                .map_err(|error| failure(&error))?
                .is_empty(),
            &format!("{name}: bytes written"),
        )?;
    }
    Ok(())
}

/// A signed file, changed and saved incrementally without `break_signatures`, saves, reports no
/// broken signature, and keeps every byte each signature's `ByteRange` covers (ISO 32000-2:2020,
/// 12.8.1).
///
/// # Errors
///
/// If a call fails, a signature is reported broken or a covered byte changes.
#[test]
fn an_incremental_save_keeps_signatures() -> Result<(), String> {
    let path = corpus("save/signed.pdf");
    let source = read(&path)?;
    let ranges: Vec<Vec<Value>> = parse(&source)?
        .objects
        .values()
        .filter_map(|object| {
            object
                .value
                .dictionary()?
                .get(b"ByteRange".as_slice())?
                .array()
        })
        .collect();
    ensure(ranges.len() == 2, "the source has not two signatures")?;
    let document = open(&path)?;
    let _options = rotated(&document).map_err(|error| failure(&error))?;
    let (report, bytes) = incremental(&document)?;
    ensure(
        report.broken_signatures.is_empty(),
        &format!("broken: {}", report.broken_signatures.join(",")),
    )?;
    for range in ranges {
        let (pairs, rest) = range.as_chunks::<2>();
        ensure(rest.is_empty(), "ByteRange not of pairs")?;
        for pair in pairs {
            let [start, length] = pair.clone().map(|value| match value {
                Value::Number(text) => text.parse::<usize>().ok(),
                Value::Array(_)
                | Value::Bool(_)
                | Value::Dictionary(_)
                | Value::Name(_)
                | Value::Null
                | Value::Reference(_)
                | Value::String(_) => None,
            });
            let covered = start
                .zip(length)
                .and_then(|(from, count)| Some(from..from.checked_add(count)?))
                .ok_or("ByteRange not of whole numbers")?;
            ensure(
                source.get(covered.clone()).is_some()
                    && bytes.get(covered.clone()) == source.get(covered.clone()),
                &format!("bytes {covered:?} changed"),
            )?;
        }
    }
    Ok(())
}

/// A page turned and saved incrementally opens strict, without warnings, and reads its rotation
/// (ISO 32000-2:2020, 7.5.6, 7.7.3.3).
///
/// # Errors
///
/// If a call fails, the rotation does not read back or a warning is listed.
#[test]
fn an_incremental_save_opens_strict_and_reads_the_rotation() -> Result<(), String> {
    let document = open(&corpus("page-count/one-page.pdf"))?;
    let _options = rotated(&document).map_err(|error| failure(&error))?;
    let reopened = strict(incremental(&document)?.1, "")?;
    let rotation = reopened
        .page(&PageOptions::default())
        .and_then(|page| page.rotation())
        .map_err(|error| failure(&error))?;
    ensure(rotation == 90, &format!("rotation {rotation}, not 90"))?;
    unwarned(&reopened)
}

/// An update's cross-reference section is of the kind of the source's last (ISO 32000-2:2020,
/// 7.5.4, 7.5.8).
///
/// A table after a table, a cross-reference stream after a stream, each with `Prev` the source's
/// `startxref` (7.5.6); both open strict and read the change.
///
/// # Errors
///
/// If a call fails or a check does not hold.
#[test]
fn an_incremental_update_keeps_the_sources_cross_reference_kind() -> Result<(), String> {
    for (relative, is_table) in [
        ("page-count/one-page.pdf", true),
        ("page-count/xref-stream.pdf", false),
    ] {
        let checked = || -> Result<(), String> {
            let source = read(&corpus(relative))?;
            let document = open(&corpus(relative))?;
            let _options = rotated(&document).map_err(|error| failure(&error))?;
            let bytes = incremental(&document)?.1;
            let _added = update(&source, &bytes)?;
            let at = startxref(&bytes)?;
            ensure(at >= source.len(), "startxref names the source's section")?;
            let trailer = if is_table {
                table(&bytes, at)?.trailer
            } else {
                let dictionary = indirect(&bytes, at)?
                    .2
                    .dictionary()
                    .ok_or("the section is not a stream")?;
                ensure(
                    dictionary.get(b"Type".as_slice()) == Some(&name("XRef")),
                    "the section is not a cross-reference stream",
                )?;
                dictionary
            };
            ensure(
                trailer.get(b"Prev".as_slice()) == Some(&number(&startxref(&source)?.to_string())),
                "Prev is not the source's startxref",
            )?;
            let reopened = strict(bytes, "")?;
            let rotation = reopened
                .page(&PageOptions::default())
                .and_then(|page| page.rotation())
                .map_err(|error| failure(&error))?;
            ensure(rotation == 90, &format!("rotation {rotation}, not 90"))?;
            unwarned(&reopened)
        };
        checked().map_err(|error| format!("{relative}: {error}"))?;
    }
    Ok(())
}

/// RC4 saves of two openings with the same options have the same bytes: nothing in them is random
/// (ISO 32000-2:2020, 7.6.3.1, 7.6.4.4), the file identifier neither (14.4).
///
/// # Errors
///
/// If a call fails or two saves differ.
#[test]
fn an_rc4_save_repeats_its_bytes() -> Result<(), String> {
    let options = protected(Some(Cipher::Rc4), ("user", "owner"), &[Permission::Copy]);
    for path in PLAIN {
        ensure(
            saved(&open(&corpus(path))?, &options)? == saved(&open(&corpus(path))?, &options)?,
            &format!("{path}: saves of two openings differ"),
        )?;
    }
    Ok(())
}

/// An opened document with no change saves incrementally as its source's bytes exactly (ISO
/// 32000-2:2020, 7.5.6).
///
/// Also a source with no end-of-line after `%%EOF`, which gains one only before an update.
///
/// # Errors
///
/// If a call fails or the output differs from the source.
#[test]
fn an_unchanged_document_saves_incrementally_as_its_source() -> Result<(), String> {
    for (relative, password) in [
        ("page-count/one-page.pdf", ""),
        ("page-count/xref-stream.pdf", ""),
        ("save/signed.pdf", ""),
        ("encryption/r4-aes-128.pdf", "user"),
    ] {
        let source = read(&corpus(relative))?;
        let document = opened(source.clone(), password).map_err(|error| failure(&error))?;
        let (report, bytes) = incremental(&document)?;
        ensure(
            bytes == source && u64::try_from(source.len()) == Ok(report.length),
            &format!("{relative}: not the source's bytes"),
        )?;
    }
    let mut source = read(&corpus("page-count/one-page.pdf"))?;
    source.truncate(source.trim_ascii_end().len());
    let document = opened(source.clone(), "").map_err(|error| failure(&error))?;
    ensure(
        incremental(&document)?.1 == source,
        "no end-of-line: not the source's bytes",
    )?;
    let _options = rotated(&document).map_err(|error| failure(&error))?;
    let bytes = incremental(&document)?.1;
    ensure(
        update(&source, &bytes)?.starts_with(b"\n"),
        "no end-of-line: the update does not begin on a new line",
    )
}

/// Adds the bookmark Kept to page 1 (ISO 32000-2:2020, 12.3.3).
///
/// # Errors
///
/// When the bookmark cannot be added.
fn bookmarked(document: &Document) -> Result<SaveOptions, PdfError> {
    let mut options = AddBookmarkOptions::default();
    options.title = String::from("Kept");
    options.target = String::from("#page=1");
    drop(document.add_bookmark(None, &options)?);
    Ok(SaveOptions::default())
}

/// A split by `count` pages.
fn by_pages(count: u32) -> SplitOptions {
    let mut options = SplitOptions::default();
    options.by = SplitBy::Pages;
    options.count = count;
    options
}

/// A split at `starts`.
fn by_ranges(starts: &[u32]) -> SplitOptions {
    let mut options = SplitOptions::default();
    options.by = SplitBy::Ranges;
    options.starts = starts.to_vec();
    options
}

/// The path of a corpus file.
fn corpus(relative: &str) -> PathBuf {
    PathBuf::from(format!("{CORPUS}/{relative}"))
}

/// The data of the stream `value` refers to in `document`, decoded by the library (ISO
/// 32000-2:2020, 7.4).
///
/// # Errors
///
/// When `value` is not a reference or the call fails.
fn decoded(document: &Document, value: Option<&Value>) -> Result<Vec<u8>, String> {
    let Some(&Value::Reference(number)) = value else {
        return Err(String::from("not a reference"));
    };
    let sink = Sink::in_memory(&MemorySinkOptions::default()).map_err(|error| failure(&error))?;
    let mut stream = StreamDataOptions::default();
    stream.id = ObjectId::default();
    stream.id.number = number;
    stream.decode = true;
    document
        .stream_data(&sink, &stream)
        .map_err(|error| failure(&error))?;
    sink.take_bytes().map_err(|error| failure(&error))
}

/// Emptying the only info entry leaves no information dictionary (ISO 32000-2:2020, 14.3.3).
///
/// # Errors
///
/// If a call fails or the trailer keeps `Info`.
#[test]
fn emptied_info_is_left_out() -> Result<(), String> {
    let document = open(&corpus("info/title-only.pdf"))?;
    let mut options = SetInfoDictionaryOptions::default();
    options.title = Some(String::new());
    document
        .set_info_dictionary(&options)
        .map_err(|error| failure(&error))?;
    let file = parse(&save(&document)?)?;
    ensure(
        !file.trailer.contains_key(b"Info".as_slice()),
        "trailer keeps Info",
    )
}

/// `Encrypt` entries given by reference read the same once saved (ISO 32000-2:2020, 7.3.10,
/// 7.6.2, 7.6.4, 7.6.6).
///
/// Each file, its crypt filter entries by reference too, saved keeping its encryption, opens as
/// [`kept`] checks and reads the same content, title, plain metadata (`EncryptMetadata` false) and
/// embedded file (`EFF`) with either password.
///
/// # Errors
///
/// If a call or check fails or the content, title, metadata or embedded file does not read back.
#[test]
fn encrypt_entries_by_reference_read_the_same_once_saved() -> Result<(), String> {
    /// The generator's XMP packet (ISO 16684-1:2019, 7.3).
    const XMP: &[u8] = br#"<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?><x:xmpmeta xmlns:x="adobe:ns:meta/"/><?xpacket end="r"?>"#;
    for (path, cipher) in [
        (
            "encryption/r4-aes-128-referenced-entries.pdf",
            Cipher::Aes128,
        ),
        (
            "encryption/r6-aes-256-referenced-entries.pdf",
            Cipher::Aes256,
        ),
    ] {
        let checked = || -> Result<(), String> {
            let bytes = user_save(path)?;
            let file = parse(&bytes)?;
            let root = file.root()?;
            let names = file.dictionary(file.get(&root, "Names"))?;
            let tree = file.dictionary(file.get(&names, "EmbeddedFiles"))?;
            let leaf = file.get(&tree, "Names").array().unwrap_or_default();
            let spec = file.dictionary(leaf.get(1).cloned().unwrap_or(Value::Null))?;
            let embedded = file.dictionary(file.get(&spec, "EF"))?;
            let user = kept(&bytes, ("user", "owner"), cipher)?;
            let owner = opened(bytes, "owner").map_err(|error| failure(&error))?;
            for document in [user, owner] {
                ensure(
                    shown(&document)? == [b"Secret page".to_vec()],
                    "the content does not read back",
                )?;
                ensure(
                    title(&document)? == "Secret title",
                    "the title does not read back",
                )?;
                ensure(
                    decoded(&document, root.get(b"Metadata".as_slice()))? == XMP,
                    "the metadata does not read back",
                )?;
                ensure(
                    decoded(&document, embedded.get(b"F".as_slice()))? == b"Attached file",
                    "the embedded file does not read back",
                )?;
            }
            Ok(())
        };
        checked().map_err(|error| format!("{path}: {error}"))?;
    }
    Ok(())
}

/// Fails with `message` unless `holds`.
///
/// # Errors
///
/// When not `holds`.
fn ensure(holds: bool, message: &str) -> Result<(), String> {
    if holds {
        Ok(())
    } else {
        Err(String::from(message))
    }
}

/// Fails where one of `secrets` can be read in the saved file `written`, a string of an object or a
/// stream inflated included.
///
/// # Errors
///
/// When one can or `written` cannot be parsed.
fn ensure_unreadable(written: Vec<u8>, secrets: &[Vec<u8>]) -> Result<(), String> {
    let mut places = Vec::new();
    for object in parse(&written)?.objects.values() {
        object.value.strings(&mut places);
        if let Some(data) = object.data.as_ref()
            && let Ok((inflated, _rest)) = inflate::inflate(data, &mut (1_usize << 20_u32))
        {
            places.push(inflated);
        }
    }
    places.push(written);
    for secret in secrets {
        ensure(
            !places.iter().any(|place| {
                place
                    .windows(secret.len())
                    .any(|window| window == secret.as_slice())
            }),
            &format!("'{}' is readable", String::from_utf8_lossy(secret)),
        )?;
    }
    Ok(())
}

/// A Gray save at 16 pixels an inch writes each image it holds at 16 x 16.
///
/// Here an RGB image of 64 x 64 is drawn over 1 in on 2 pages, the second under a `CalRGB`
/// `DefaultRGB`, and the one that page draws is grey otherwise too (ISO 32000-2:2020, 8.6.5.6,
/// 8.9.5.1, 10.4.2.2).
///
/// # Errors
///
/// If a call fails or the images are not two of 16 x 16.
#[cfg(feature = "rendering")]
#[test]
fn every_grey_image_is_downsampled() -> Result<(), String> {
    let document = open(&corpus("optimize/images-gray-copy.pdf"))?;
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    options.image_resolution = Some(16);
    let sink = Sink::in_memory(&MemorySinkOptions::default()).map_err(|error| failure(&error))?;
    let _report = document
        .save(&sink, None, &options)
        .map_err(|error| failure(&error))?;
    let file = parse(&sink.take_bytes().map_err(|error| failure(&error))?)?;
    let sizes: Vec<[Value; 2]> = file
        .objects
        .values()
        .filter_map(|object| object.value.dictionary())
        .filter(|entries| file.get(entries, "Subtype") == name("Image"))
        .map(|entries| [file.get(&entries, "Width"), file.get(&entries, "Height")])
        .collect();
    ensure(sizes.len() == 2, "not an image for each page")?;
    ensure(
        sizes
            .iter()
            .all(|size| *size == [number("16"), number("16")]),
        "an image is not 16 x 16",
    )
}

/// A save that fails, refused (ISO 32000-2:2020, 12.8) or cancelled after writing, leaves the
/// file it would replace and no temporary file.
///
/// # Errors
///
/// If a call fails, a save ends otherwise, changes the previous file or leaves one, or cancels before writing.
#[test]
fn failed_save_keeps_the_previous_file() -> Result<(), String> {
    let dir = scratch("failed")?;
    let target = dir.join("previous.pdf");
    let previous = b"previous bytes".to_vec();
    let stop = Cancel {
        calls: AtomicU32::new(0),
        dir: dir.to_path_buf(),
        written: Mutex::new(0),
    };
    let cancel: &dyn Progress = &stop;
    for (relative, progress, code) in [
        ("save/signed.pdf", None, ErrorCode::SignaturesWouldBreak),
        ("split/pages.pdf", Some(cancel), ErrorCode::Cancelled),
    ] {
        fs::write(&target, &previous).map_err(|error| error.to_string())?;
        let document = open(&corpus(relative))?;
        let sink = file_sink(&target)?;
        let saved = document.save(&sink, progress, &SaveOptions::default());
        drop(sink);
        let got = saved.map_or_else(|error| error.code().name(), |_report| "ok");
        ensure(
            got == code.name(),
            &format!("{relative}: {got}, not {}", code.name()),
        )?;
        ensure(
            read(&target)? == previous,
            &format!("{relative}: previous file changed"),
        )?;
        ensure(
            listing(&dir)? == ["previous.pdf"],
            &format!("{relative}: files left"),
        )?;
    }
    ensure(
        *stop.written.lock().unwrap_or_else(PoisonError::into_inner) > 0,
        "cancelled before writing",
    )
}

/// An error's code and message.
fn failure(error: &PdfError) -> String {
    format!("{}: {error}", error.code().name())
}

/// The file identifier is the MD5 of the bytes before the trailer; a source's first element is
/// kept (ISO 32000-2:2020, 14.4; RFC 1321).
///
/// # Errors
///
/// If a call fails or an identifier element is neither the digest nor the source's kept one.
#[test]
fn file_identifier_derives_from_content() -> Result<(), String> {
    let ([first, second], plain) = identifier(&save(&open(&corpus("save/unreachable.pdf"))?)?)?;
    ensure(
        first == Value::String(plain.clone()) && second == first,
        "a new identifier is not the digest twice",
    )?;
    let ([kept, changed], derived) = identifier(&save(&open(&corpus("save/streams.pdf"))?)?)?;
    ensure(
        kept == Value::String(vec![
            0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xAA, 0xBB, 0xCC, 0xDD,
            0xEE, 0xFF,
        ]),
        "source's first element not kept",
    )?;
    ensure(
        changed == Value::String(derived.clone()),
        "second element not the digest",
    )?;
    ensure(derived != plain, "different content, same identifier")?;
    let part = parts("save/streams.pdf", &by_pages(1))?;
    let ([own, again], digest) = identifier(part.first().ok_or("no part")?)?;
    ensure(
        own == Value::String(digest) && again == own,
        "a part's identifier is not the digest twice",
    )
}

/// A sink over the file `path`.
///
/// # Errors
///
/// When `path` is empty or cannot be resolved.
fn file_sink(path: &Path) -> Result<Sink, String> {
    let mut options = FileSinkOptions::default();
    options.file = path.to_path_buf();
    Sink::from_file(&options).map_err(|error| failure(&error))
}

/// The first kid of `file`'s page tree root, a page here (7.7.3).
///
/// # Errors
///
/// When the catalog, page tree or its first kid is missing or not a dictionary.
fn first_page(file: &File) -> Result<Dictionary, String> {
    let tree = file.dictionary(file.get(&file.root()?, "Pages"))?;
    let kid = file
        .get(&tree, "Kids")
        .array()
        .and_then(|kids| kids.first().cloned())
        .ok_or("no kid")?;
    file.dictionary(kid)
}

/// Whether `bytes` holds `marker`.
fn holds(bytes: &[u8], marker: &str) -> bool {
    bytes
        .windows(marker.len())
        .any(|window| window == marker.as_bytes())
}

/// The file identifier's two elements and the MD5 of the bytes before the trailer (14.4).
///
/// # Errors
///
/// When `bytes` do not parse or have no trailer or `ID` pair.
fn identifier(bytes: &[u8]) -> Result<([Value; 2], Vec<u8>), String> {
    let at = bytes
        .windows(7)
        .rposition(|window| window == b"trailer")
        .ok_or("no trailer")?;
    let digest = md5(bytes.get(..at).unwrap_or_default()).to_vec();
    let file = parse(bytes)?;
    let elements = file.get(&file.trailer, "ID").array().ok_or("no ID")?;
    let pair = <[Value; 2]>::try_from(elements).map_err(|_items| String::from("ID not a pair"))?;
    Ok((pair, digest))
}

/// A string and a stream whose crypt filter is `Identity` are stored unencrypted (ISO
/// 32000-2:2020, 7.6.6).
///
/// The Identity stream stays so when compressed and keeps the filters after it (7.4.10). A stream
/// naming another crypt filter and an embedded file encrypted by `EFF`, each here RC4 under AESV2
/// streams, read back.
///
/// # Errors
///
/// If a call fails, the Identity data is not stored plain, the content does not read back, or the
/// embedded file does not read back.
#[test]
fn identity_and_embedded_file_crypt_filters_survive_a_save() -> Result<(), String> {
    for (options, filter) in [
        (SaveOptions::default(), "ASCIIHexDecode"),
        (optimized(Optimization::CompressStreams), "FlateDecode"),
    ] {
        let source = opened(read(&corpus(CHAINED))?, "user").map_err(|error| failure(&error))?;
        let bytes = saved(&source, &options)?;
        let file = parse(&bytes)?;
        let contents = file.get(&first_page(&file)?, "Contents").array();
        let content = file.dictionary(
            contents
                .and_then(|parts| parts.first().cloned())
                .ok_or("no contents")?,
        )?;
        ensure(
            file.get(&content, "Filter") == Value::Array(vec![name("Crypt"), name(filter)]),
            &format!("the Identity stream is not Crypt then {filter}"),
        )?;
        let mut expected = vec![b"Not encrypted".to_vec(); 8];
        expected.push(b"Named filter".to_vec());
        ensure(
            shown(&opened(bytes, "user").map_err(|error| failure(&error))?)? == expected,
            &format!("the content, then {filter}, does not read back"),
        )?;
    }
    let identity = user_save("encryption/r4-aes-128-crypt-filter.pdf")?;
    let decrypted = plain(&kept(&identity, ("user", "owner"), Cipher::Aes128)?)?;
    for (file, how) in [
        (parse(&identity)?, "stored plain"),
        (parse(&decrypted)?, "read back"),
    ] {
        let info = file.dictionary(file.get(&file.trailer, "Info"))?;
        ensure(
            file.get(&info, "Title") == Value::String(b"Secret title".to_vec()),
            &format!("the Identity string is not {how}"),
        )?;
        ensure(
            file.pages()?.first().is_some_and(|page| {
                page.contents
                    .contains(&b"BT /F1 24 Tf 72 700 Td (Not encrypted) Tj ET".to_vec())
            }),
            &format!("the Identity stream is not {how}"),
        )?;
    }
    let bytes = user_save("encryption/r4-aes-128-embedded-file-named.pdf")?;
    let file = parse(&plain(&kept(&bytes, ("user", "owner"), Cipher::Aes128)?)?)?;
    let names = file.dictionary(file.get(&file.root()?, "Names"))?;
    let tree = file.dictionary(file.get(&names, "EmbeddedFiles"))?;
    let spec = file
        .get(&tree, "Names")
        .array()
        .and_then(|pairs| pairs.get(1).cloned())
        .ok_or("no file specification")?;
    let embedded = file.dictionary(file.get(&file.dictionary(spec)?, "EF"))?;
    ensure(
        embedded
            .get(b"F".as_slice())
            .and_then(|stream| file.data(stream))
            == Some(b"Attached file".to_vec()),
        "the embedded file does not read back",
    )
}

/// The dictionary of the image in `file`.
///
/// # Errors
///
/// When `file` holds no image.
fn image(file: &File) -> Result<Dictionary, String> {
    file.objects
        .values()
        .filter_map(|object| object.value.dictionary())
        .find(|entries| file.get(entries, "Subtype") == name("Image"))
        .ok_or_else(|| String::from("no image"))
}

/// `document` saved incrementally to memory: the report and the bytes (ISO 32000-2:2020, 7.5.6).
///
/// # Errors
///
/// When the save fails.
fn incremental(document: &Document) -> Result<(SaveReport, Vec<u8>), String> {
    let mut options = SaveOptions::default();
    options.mode = SaveMode::Incremental;
    let sink = Sink::in_memory(&MemorySinkOptions::default()).map_err(|error| failure(&error))?;
    let report = document
        .save(&sink, None, &options)
        .map_err(|error| failure(&error))?;
    Ok((report, sink.take_bytes().map_err(|error| failure(&error))?))
}

/// The indirect object whose `n g obj` begins exactly at `at` in `bytes`: its number,
/// generation and value, or a stream's dictionary (ISO 32000-2:2020, 7.3.10).
///
/// # Errors
///
/// When no object begins there.
fn indirect(bytes: &[u8], at: usize) -> Result<(u32, u16, Value), String> {
    ensure(
        bytes.get(at).is_some_and(u8::is_ascii_digit),
        &format!("no object at {at}"),
    )?;
    let mut lexer = Lexer { at, bytes };
    let (Some(Token::Number(number)), Some(Token::Number(generation)), Some(Token::Keyword(word))) =
        (lexer.token(), lexer.token(), lexer.token())
    else {
        return Err(format!("no object at {at}"));
    };
    ensure(word == b"obj", &format!("no object at {at}"))?;
    let next = lexer.token().ok_or("empty object")?;
    Ok((
        number
            .parse()
            .map_err(|_err| String::from("bad object number"))?,
        generation
            .parse()
            .map_err(|_err| String::from("bad generation"))?,
        lexer.value(next)?,
    ))
}

/// The data of each stream in `file`, inflated when its filter is `FlateDecode` (RFC 1950).
///
/// # Errors
///
/// When a `FlateDecode` stream does not inflate.
#[cfg(feature = "rendering")]
fn inflated(file: &File) -> Result<Vec<Vec<u8>>, String> {
    let flate = [name("FlateDecode"), Value::Array(vec![name("FlateDecode")])];
    let mut out = Vec::new();
    // Far above any stream here.
    let mut left = 1_usize << 30_u32;
    for object in file.objects.values() {
        let Some(data) = object.data.clone() else {
            continue;
        };
        let filter = object
            .value
            .dictionary()
            .map_or(Value::Null, |entries| file.get(&entries, "Filter"));
        out.push(if flate.contains(&filter) {
            inflate::inflate(&data, &mut left)
                .map(|(inflated, _rest)| inflated)
                .map_err(String::from)?
        } else {
            data
        });
    }
    Ok(out)
}

/// An info dictionary set where `Info` names another generation of an object in use, here the
/// page, takes a number of its own: the page stays in its tree (ISO 32000-2:2020, 7.3.10, 14.3.3).
///
/// # Errors
///
/// If a call fails or the page leaves its tree.
#[test]
fn info_set_over_another_generation_keeps_that_object() -> Result<(), String> {
    let document = open(&corpus("info/info-generation.pdf"))?;
    let mut options = SetInfoDictionaryOptions::default();
    options.title = Some(String::from("T"));
    document
        .set_info_dictionary(&options)
        .map_err(|error| failure(&error))?;
    let file = parse(&save(&document)?)?;
    let page = first_page(&file)?;
    ensure(
        page.get(b"Type".as_slice()) == Some(&name("Page")),
        "the page left its tree",
    )
}

/// Inserts a plain page of content `INSERTED` after the last (ISO 32000-2:2020, 7.7.3).
///
/// # Errors
///
/// When the plain file cannot be opened or its page inserted.
fn inserted(document: &Document) -> Result<SaveOptions, PdfError> {
    let objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> >> >>".to_vec(),
        pdf::stream("", INSERTED),
    ];
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(pdf::file("1.7", "\r\n", &objects));
    let plain = Document::open(&Source::from_bytes(&source)?, None, &OpenOptions::default())?;
    document.insert_pages(&plain, &InsertPagesOptions::default())?;
    Ok(SaveOptions::default())
}

/// The output intent's condition and profile bytes (14.11.5).
///
/// # Errors
///
/// When the catalog or its first output intent is missing or not a dictionary.
fn intent(file: &File) -> Result<(Value, Option<Vec<u8>>), String> {
    let first = file
        .get(&file.root()?, "OutputIntents")
        .array()
        .and_then(|intents| intents.into_iter().next())
        .ok_or("no output intent")?;
    let intent = file.dictionary(first)?;
    Ok((
        file.get(&intent, "OutputConditionIdentifier"),
        intent
            .get(b"DestOutputProfile".as_slice())
            .and_then(|profile| file.data(profile)),
    ))
}

/// Saves each of `ENCRYPTED`, opened with its owner password when `owner`, else its user password,
/// and checks the saved file as [`kept`] does and that its title reads back.
///
/// # Errors
///
/// When a call or check fails.
fn keeps_both_passwords(owner: bool) -> Result<(), String> {
    for (path, user, owners, cipher) in ENCRYPTED {
        let checked = || -> Result<(), String> {
            let password = if owner { owners } else { user };
            let source = opened(read(&corpus(path))?, password).map_err(|error| failure(&error))?;
            let document = kept(&save(&source)?, (user, owners), cipher)?;
            ensure(
                title(&document)? == "Secret title",
                "the title does not read back",
            )
        };
        checked().map_err(|error| format!("{path}: {error}"))?;
    }
    Ok(())
}

/// The saved `bytes` of a source of `cipher` and the `passwords` user and owner, opened with the
/// user password (ISO 32000-2:2020, 7.6.4.3).
///
/// Both passwords must open them, `encryption` report `cipher`, and no password fail with
/// `InvalidPassword` unless the user password is empty.
///
/// # Errors
///
/// When a check fails.
fn kept(bytes: &[u8], passwords: (&str, &str), cipher: Cipher) -> Result<Document, String> {
    let (user, owner) = passwords;
    if !user.is_empty() {
        let code = opened(bytes.to_vec(), "").err().map(|error| error.code());
        ensure(
            code == Some(ErrorCode::InvalidPassword),
            &format!(
                "without a password: {:?}, not InvalidPassword",
                code.map(ErrorCode::name)
            ),
        )?;
    }
    let mut document = None;
    for (role, password) in [("owner", owner), ("user", user)] {
        let opening = opened(bytes.to_vec(), password)
            .map_err(|error| format!("with the {role} password: {}", failure(&error)))?;
        let found = opening
            .encryption()
            .map_err(|error| failure(&error))?
            .cipher;
        ensure(
            found == cipher,
            &format!(
                "with the {role} password: {} reported, not {}",
                found.name(),
                cipher.name()
            ),
        )?;
        document = Some(opening);
    }
    document.ok_or_else(|| String::from("not opened"))
}

/// The names of the entries of `dir`, sorted.
///
/// # Errors
///
/// When `dir` cannot be read.
fn listing(dir: &Path) -> Result<Vec<String>, String> {
    let mut names = Vec::new();
    for found in fs::read_dir(dir).map_err(|error| error.to_string())? {
        let entry = found.map_err(|error| error.to_string())?;
        names.push(entry.file_name().to_string_lossy().into_owned());
    }
    names.sort();
    Ok(names)
}

/// The MD5 digest of `data` (RFC 1321).
fn md5(data: &[u8]) -> [u8; 16] {
    let mut message = data.to_vec();
    let mut bits = u64::try_from(data.len())
        .unwrap_or_default()
        .wrapping_mul(8);
    message.push(0x80);
    while message.len() & 63 != 56 {
        message.push(0);
    }
    for _ in 0..8_u8 {
        message.push(u8::try_from(bits & 0xFF).unwrap_or_default());
        bits >>= 8_u8;
    }
    let mut state = [0x6745_2301_u32, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476];
    for block in message.as_chunks::<64>().0 {
        let words: Vec<u32> = block
            .as_chunks::<4>()
            .0
            .iter()
            .map(|bytes| {
                bytes
                    .iter()
                    .rev()
                    .fold(0, |word, &byte| (word << 8_u8) | u32::from(byte))
            })
            .collect();
        let [mut first, mut second, mut third, mut fourth] = state;
        for (step, (&sine, &shift)) in MD5_SINES.iter().zip(MD5_SHIFTS.iter()).enumerate() {
            let (mixed, word) = match step {
                0..=15 => ((second & third) | (!second & fourth), step),
                16..=31 => (
                    (second & fourth) | (third & !fourth),
                    step.wrapping_mul(5).wrapping_add(1) & 15,
                ),
                32..=47 => (
                    second ^ third ^ fourth,
                    step.wrapping_mul(3).wrapping_add(5) & 15,
                ),
                _ => (third ^ (second | !fourth), step.wrapping_mul(7) & 15),
            };
            let sum = mixed
                .wrapping_add(first)
                .wrapping_add(sine)
                .wrapping_add(words.get(word).copied().unwrap_or_default());
            first = fourth;
            fourth = third;
            third = second;
            second = second.wrapping_add(sum.rotate_left(shift));
        }
        let [was_first, was_second, was_third, was_fourth] = state;
        state = [
            was_first.wrapping_add(first),
            was_second.wrapping_add(second),
            was_third.wrapping_add(third),
            was_fourth.wrapping_add(fourth),
        ];
    }
    let mut digest = [0; 16];
    let bytes = state.iter().flat_map(|&word| {
        [0_u32, 8, 16, 24]
            .map(|shift| u8::try_from(word.wrapping_shr(shift) & 0xFF).unwrap_or_default())
    });
    for (out, byte) in digest.iter_mut().zip(bytes) {
        *out = byte;
    }
    digest
}

/// The mode bits of `path`.
///
/// # Errors
///
/// When the metadata of `path` cannot be read.
#[cfg(unix)]
fn mode(path: &Path) -> io::Result<u32> {
    fs::metadata(path).map(|metadata| metadata.permissions().mode() & 0o777)
}

/// Whether `path` is read-only: Windows has no mode bits, and std reads no access control list.
///
/// # Errors
///
/// When the metadata of `path` cannot be read.
#[cfg(windows)]
fn mode(path: &Path) -> io::Result<u32> {
    fs::metadata(path).map(|metadata| u32::from(metadata.permissions().readonly()))
}

/// The name `text`.
fn name(text: &str) -> Value {
    Value::Name(text.as_bytes().to_vec())
}

/// The `Dest` both of two bookmarks to `#nameddest=Chap1` hold (ISO 32000-2:2020, 12.3.3).
///
/// Added to the one page of a file whose catalog is `catalog`, object 4 a stream whose dictionary
/// holds `Chap1` and object 5 a dictionary that does.
///
/// # Errors
///
/// When a call fails, the saved file has no bookmark or the two `Dest`s differ.
fn named_dest(catalog: &str) -> Result<Value, String> {
    let objects = [
        catalog,
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] >>",
        "<< /Length 0 /Chap1 [3 0 R /Fit] >>\nstream\n\nendstream",
        "<< /Chap1 [3 0 R /Fit] >>",
    ];
    let document =
        opened(pdf::file("2.0", "\r\n", &objects), "").map_err(|error| failure(&error))?;
    let mut options = AddBookmarkOptions::default();
    options.title = String::from("A");
    options.target = String::from("#nameddest=Chap1");
    for _ in 0_u8..2 {
        drop(
            document
                .add_bookmark(None, &options)
                .map_err(|error| failure(&error))?,
        );
    }
    let file = parse(&save(&document)?)?;
    let outlines = file.dictionary(file.get(&file.root()?, "Outlines"))?;
    let first = file.dictionary(file.get(&outlines, "First"))?;
    let last = file.dictionary(file.get(&outlines, "Last"))?;
    let dest = file.get(&last, "Dest");
    if file.get(&first, "Dest") != dest {
        return Err(String::from("bookmark Dests differ"));
    }
    Ok(dest)
}

/// A number's text without sign on zero, leading or trailing zeros.
fn normalize(word: &[u8]) -> String {
    let text = String::from_utf8_lossy(word);
    let (negative, unsigned) = text.strip_prefix('-').map_or_else(
        || (false, text.strip_prefix('+').unwrap_or(&text)),
        |rest| (true, rest),
    );
    let (whole, fraction) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    let integral = whole.trim_start_matches('0');
    let fractional = fraction.trim_end_matches('0');
    let mut out = String::new();
    if negative && (!integral.is_empty() || !fractional.is_empty()) {
        out.push('-');
    }
    out.push_str(if integral.is_empty() { "0" } else { integral });
    if !fractional.is_empty() {
        out.push('.');
        out.push_str(fractional);
    }
    out
}

/// The number `text`.
fn number(text: &str) -> Value {
    Value::Number(normalize(text.as_bytes()))
}

/// Opens the file at `path`.
///
/// # Errors
///
/// When the file cannot be read or opened.
fn open(path: &Path) -> Result<Document, String> {
    let mut options = FileSourceOptions::default();
    options.file = path.to_path_buf();
    Source::from_file(&options)
        .and_then(|source| Document::open(&source, None, &OpenOptions::default()))
        .map_err(|error| failure(&error))
}

/// Opens `bytes` with `password`.
///
/// # Errors
///
/// When the file cannot be opened.
fn opened(bytes: Vec<u8>, password: &str) -> Result<Document, PdfError> {
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(bytes);
    let mut options = OpenOptions::default();
    options.password = String::from(password);
    Document::open(&Source::from_bytes(&source)?, None, &options)
}

/// Save options of `optimization` alone.
fn optimized(optimization: Optimization) -> SaveOptions {
    let mut options = SaveOptions::default();
    options.optimizations = vec![optimization];
    options
}

/// Reads `bytes`: every indirect object, stream bytes cut to `Length` (7.3.8.2), and the last
/// trailer, or a cross-reference stream's dictionary (7.5.8).
///
/// # Errors
///
/// When `bytes` hold a malformed object or stream, or no trailer.
fn parse(bytes: &[u8]) -> Result<File, String> {
    let mut lexer = Lexer { at: 0, bytes };
    let mut objects = BTreeMap::new();
    let mut trailer = None;
    let mut numbers: [Option<String>; 2] = [None, None];
    while let Some(token) = lexer.token() {
        let [before, last] = take(&mut numbers);
        match token {
            Token::Number(text) => numbers = [last, Some(text)],
            Token::Keyword(word) if word == b"trailer" => {
                let next = lexer.token().ok_or("empty trailer")?;
                trailer = lexer.value(next)?.dictionary();
            }
            Token::Keyword(word) if word == b"obj" => {
                let number = before
                    .and_then(|text| text.parse().ok())
                    .ok_or("object without number")?;
                let next = lexer.token().ok_or("empty object")?;
                let value = lexer.value(next)?;
                let saved = lexer.at;
                let data = if let Some(Token::Keyword(keyword)) = lexer.token()
                    && keyword == b"stream"
                {
                    Some(lexer.stream()?)
                } else {
                    lexer.at = saved;
                    None
                };
                let _old = objects.insert(number, Object { data, value });
            }
            Token::ArrayEnd
            | Token::ArrayStart
            | Token::DictionaryEnd
            | Token::DictionaryStart
            | Token::Keyword(_)
            | Token::Name(_)
            | Token::String(_) => {}
        }
    }
    let mut file = File {
        objects,
        trailer: Dictionary::new(),
    };
    let lengths: BTreeMap<u32, Option<usize>> = file
        .objects
        .iter()
        .filter(|entry| entry.1.data.is_some())
        .map(|(&number, object)| {
            let length = object
                .value
                .dictionary()
                .map(|dictionary| file.get(&dictionary, "Length"))
                .and_then(|length| {
                    if let Value::Number(text) = length {
                        text.parse().ok()
                    } else {
                        None
                    }
                });
            (number, length)
        })
        .collect();
    for (number, length) in lengths {
        let data = file
            .objects
            .get_mut(&number)
            .and_then(|object| object.data.as_mut())
            .ok_or("stream vanished")?;
        if let Some(stored) = length {
            if stored > data.len() {
                return Err(format!("object {number}: Length past endstream"));
            }
            data.truncate(stored);
        } else {
            for &end in b"\n\r" {
                if data.last() == Some(&end) {
                    let _end = data.pop();
                }
            }
        }
    }
    file.trailer = if let Some(dictionary) = trailer {
        dictionary
    } else {
        let xref = file
            .objects
            .iter()
            .find(|entry| {
                entry.1.value.dictionary().is_some_and(|dictionary| {
                    dictionary.get(b"Type".as_slice()) == Some(&name("XRef"))
                })
            })
            .map(|(&number, _object)| number)
            .ok_or("no trailer")?;
        file.objects
            .remove(&xref)
            .and_then(|object| object.value.dictionary())
            .ok_or("no trailer")?
    };
    Ok(file)
}

/// Splits the corpus file `relative` with `options` and saves each part.
///
/// # Errors
///
/// When the file cannot be opened or split, or a part saved.
fn parts(relative: &str, options: &SplitOptions) -> Result<Vec<Vec<u8>>, String> {
    let documents = open(&corpus(relative))?
        .split(options)
        .map_err(|error| failure(&error))?;
    let mut saved = Vec::new();
    while let Some(part) = documents.next().map_err(|error| failure(&error))? {
        saved.push(save(&part)?);
    }
    Ok(saved)
}

/// `document` saved decrypted.
///
/// # Errors
///
/// When the save fails.
fn plain(document: &Document) -> Result<Vec<u8>, String> {
    let mut options = SaveOptions::default();
    options.cipher = Some(Cipher::Unencrypted);
    saved(document, &options)
}

/// Options that protect with `cipher`, the `passwords` user and owner, and `restrictions`, whatever
/// signatures break.
fn protected(
    cipher: Option<Cipher>,
    passwords: (&str, &str),
    restrictions: &[Permission],
) -> SaveOptions {
    let mut options = SaveOptions::default();
    options.break_signatures = true;
    options.cipher = cipher;
    options.user_password = String::from(passwords.0);
    options.owner_password = String::from(passwords.1);
    options.restrictions = restrictions.to_vec();
    options
}

/// The bytes of the file at `path`.
///
/// # Errors
///
/// When the file cannot be read.
fn read(path: &Path) -> Result<Vec<u8>, String> {
    fs::read(path).map_err(|error| format!("{}: {error}", path.display()))
}

/// Marks SECRET for redaction and applies it (ISO 32000-2:2020, 12.5.6.23).
///
/// # Errors
///
/// When the mark cannot be added or applied.
#[cfg(feature = "rendering")]
fn redacted(document: &Document) -> Result<SaveOptions, PdfError> {
    let mut options = AddAnnotationOptions::default();
    options.kind = AnnotationKind::Redact;
    // SECRET's baseline is at 700 of 792, its capitals 17 high.
    [options.x, options.y, options.width, options.height] =
        [60.0_f64, 62.0_f64, 200.0_f64, 40.0_f64];
    drop(
        document
            .page(&PageOptions::default())?
            .add_annotation(None, &options)?,
    );
    document.apply_redactions(None, &ApplyRedactionsOptions::default())?;
    Ok(SaveOptions::default())
}

/// A reference whose generation is not its object's is null (ISO 32000-2:2020, 7.3.10).
///
/// # Errors
///
/// If a call fails, a reference to another generation is kept or a matching one lost.
#[test]
fn references_to_another_generation_are_null() -> Result<(), String> {
    let bytes = save(&open(&corpus("save/generations.pdf"))?)?;
    ensure(!holds(&bytes, "wrong-generation"), "a newer reference kept")?;
    ensure(
        !holds(&bytes, "newer-generation"),
        "an older reference kept",
    )?;
    ensure(
        holds(&bytes, "right-generation"),
        "a matching reference lost",
    )
}

/// Whether `byte` is a regular character (7.2.3).
fn regular(byte: u8) -> bool {
    !b"\0\t\n\x0c\r ()<>[]{}/%".contains(&byte)
}

/// The edits and save options that need rendering, with their checks: redacting SECRET, Gray, JPEG,
/// downsampling and font subsetting (ISO 32000-2:2020, 8.9.5, 9.9, 12.5.6.23).
#[cfg(feature = "rendering")]
fn rendered() -> [(&'static str, Edit, Check); 5] {
    [
        ("apply_redactions", redacted, |saved| {
            ensure(
                !saved.shown.iter().any(|string| holds(string, "SECRET")),
                "the redacted text is shown",
            )?;
            ensure(
                !holds(&saved.decrypted, "SECRET")
                    && !inflated(&saved.file)?
                        .iter()
                        .any(|data| holds(data, "SECRET")),
                "the redacted text is in the decrypted file",
            )
        }),
        (
            "color_space",
            |_document| {
                let mut options = SaveOptions::default();
                options.color_space = Some(ColorSpace::Gray);
                Ok(options)
            },
            |saved| {
                ensure(
                    saved.file.get(&image(&saved.file)?, "ColorSpace") == name("DeviceGray"),
                    "the image is not grey",
                )
            },
        ),
        (
            "image_quality",
            |_document| {
                let mut options = SaveOptions::default();
                options.image_quality = Some(50_u8);
                Ok(options)
            },
            |saved| {
                let filter = saved.file.get(&image(&saved.file)?, "Filter");
                ensure(
                    filter == name("DCTDecode") || filter == Value::Array(vec![name("DCTDecode")]),
                    "the image is not JPEG",
                )
            },
        ),
        (
            "image_resolution",
            |_document| {
                let mut options = SaveOptions::default();
                options.image_resolution = Some(16_u32);
                Ok(options)
            },
            |saved| {
                let image = image(&saved.file)?;
                ensure(
                    [
                        saved.file.get(&image, "Width"),
                        saved.file.get(&image, "Height"),
                    ] == [number("16"), number("16")],
                    "the image is not 16 by 16",
                )
            },
        ),
        (
            "SubsetFonts",
            |_document| Ok(optimized(Optimization::SubsetFonts)),
            |saved| {
                let file = &saved.file;
                let resources = file.dictionary(file.get(&first_page(file)?, "Resources"))?;
                let fonts = file.dictionary(file.get(&resources, "Font"))?;
                let font = file.dictionary(file.get(&fonts, "F2"))?;
                ensure(
                    matches!(file.get(&font, "BaseFont"), Value::Name(ref named) if named.get(6) == Some(&b'+')
                    && named.get(..6).is_some_and(|tag| tag.iter().all(u8::is_ascii_uppercase))),
                    "the font is not named as a subset",
                )
            },
        ),
    ]
}

/// No edit needs rendering without it.
#[cfg(not(feature = "rendering"))]
const fn rendered() -> [(&'static str, Edit, Check); 0] {
    []
}

/// Gives `path` the mode `MODE` and returns `mode`; Windows has no mode bits, so there it only
/// returns `mode`.
///
/// # Errors
///
/// When the mode cannot be set or read.
fn restrict(path: &Path) -> io::Result<u32> {
    #[cfg(unix)]
    fs::set_permissions(path, fs::Permissions::from_mode(MODE))?;
    mode(path)
}

/// Turns page 1 by 90 degrees (ISO 32000-2:2020, 7.7.3.3).
///
/// # Errors
///
/// When the page cannot be turned.
fn rotated(document: &Document) -> Result<SaveOptions, PdfError> {
    let mut options = RotateByOptions::default();
    options.degrees = 90_i32;
    document
        .page(&PageOptions::default())?
        .rotate_by(&options)?;
    Ok(SaveOptions::default())
}

/// `document` saved with the default options to memory.
///
/// # Errors
///
/// When the save fails.
fn save(document: &Document) -> Result<Vec<u8>, String> {
    saved(document, &SaveOptions::default())
}

/// `document` saved with `options` to memory.
///
/// # Errors
///
/// When the save fails.
fn saved(document: &Document, options: &SaveOptions) -> Result<Vec<u8>, String> {
    let sink = Sink::in_memory(&MemorySinkOptions::default()).map_err(|error| failure(&error))?;
    let _report = document
        .save(&sink, None, options)
        .map_err(|error| failure(&error))?;
    sink.take_bytes().map_err(|error| failure(&error))
}

/// A rewrite holds only objects reachable from the trailer: no superseded revision (ISO
/// 32000-2:2020, 7.5.6) nor unreferenced object.
///
/// # Errors
///
/// If a call fails, the file holds an unreachable object or lost the current content.
#[test]
fn saved_file_holds_only_reachable_objects() -> Result<(), String> {
    let bytes = save(&open(&corpus("save/unreachable.pdf"))?)?;
    for marker in [
        "old-revision",
        "orphan-dictionary",
        "orphan-stream",
        "orphan-cycle",
    ] {
        ensure(!holds(&bytes, marker), &format!("holds {marker}"))?;
    }
    ensure(holds(&bytes, "new-revision"), "lost the current content")?;
    let file = parse(&bytes)?;
    let mut reached = BTreeSet::new();
    file.reach(
        &Value::Dictionary(file.trailer.clone()),
        true,
        &mut reached,
        &mut BTreeSet::new(),
    );
    ensure(
        file.objects.keys().copied().collect::<BTreeSet<u32>>() == reached,
        "holds an object the trailer does not reach",
    )
}

/// Saving over the opened file through a relative symbolic link replaces its target, keeps the
/// link and the target's permissions.
///
/// # Errors
///
/// If a call fails, the link or the target's permissions change, the target is not the save, or a file is left.
#[test]
fn saving_over_the_opened_file_keeps_permissions_and_resolves_symlinks() -> Result<(), String> {
    let dir = scratch("over")?;
    let target = dir.join("target.pdf");
    let link = dir.join("link.pdf");
    let _copied =
        fs::copy(corpus("split/pages.pdf"), &target).map_err(|error| error.to_string())?;
    let permissions = restrict(&target).map_err(|error| error.to_string())?;
    symlink(Path::new("target.pdf"), &link).map_err(|error| format!("symlink: {error}"))?;
    let document = open(&link)?;
    let expected = save(&document)?;
    let _report = document
        .save(&file_sink(&link)?, None, &SaveOptions::default())
        .map_err(|error| failure(&error))?;
    ensure(
        fs::symlink_metadata(&link).is_ok_and(|metadata| metadata.file_type().is_symlink()),
        "link replaced",
    )?;
    ensure(
        fs::read_link(&link).is_ok_and(|to| to == Path::new("target.pdf")),
        "link target changed",
    )?;
    ensure(read(&target)? == expected, "target not the saved document")?;
    ensure(
        mode(&target).map_err(|error| error.to_string())? == permissions,
        "permissions changed",
    )?;
    ensure(listing(&dir)? == ["link.pdf", "target.pdf"], "files left")
}

/// Saving to a dangling relative symbolic link keeps the link and creates its target.
///
/// # Errors
///
/// If a call fails, the link is replaced or its target is not the save.
#[test]
fn saving_to_a_dangling_symlink_creates_its_target() -> Result<(), String> {
    let dir = scratch("dangling")?;
    let link = dir.join("link.pdf");
    symlink(Path::new("target.pdf"), &link).map_err(|error| format!("symlink: {error}"))?;
    let document = open(&corpus("split/pages.pdf"))?;
    let _report = document
        .save(&file_sink(&link)?, None, &SaveOptions::default())
        .map_err(|error| failure(&error))?;
    ensure(
        fs::symlink_metadata(&link).is_ok_and(|metadata| metadata.file_type().is_symlink()),
        "link replaced",
    )?;
    ensure(
        read(&dir.join("target.pdf"))? == save(&document)?,
        "target not the saved document",
    )
}

/// Two openings of a file save to identical bytes: no clock, no randomness (ISO 32000-2:2020,
/// 14.4).
///
/// # Errors
///
/// If a call fails or two saves differ.
#[test]
fn saving_twice_gives_identical_bytes() -> Result<(), String> {
    for relative in ["split/pages.pdf", "split/info-intents-layers.pdf"] {
        let path = corpus(relative);
        ensure(
            save(&open(&path)?)? == save(&open(&path)?)?,
            &format!("{relative}: saves of two openings differ"),
        )?;
    }
    Ok(())
}

/// An empty directory for test `name`, unique to this process.
///
/// # Errors
///
/// When the directory cannot be emptied or made.
fn scratch(name: &str) -> Result<Scratch, String> {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("save-{}-{name}", process::id()));
    match fs::remove_dir_all(&dir) {
        Err(error) if error.kind() != ErrorKind::NotFound => return Err(error.to_string()),
        Ok(()) | Err(_) => {}
    }
    fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    Ok(Scratch(dir))
}

/// The PDF in the corpus file `relative`, a fuzz seed, after the bytes that pick options.
///
/// # Errors
///
/// When the file cannot be read or holds no header.
fn seeded(relative: &str) -> Result<Vec<u8>, String> {
    let bytes = read(&corpus(relative))?;
    let start = bytes
        .iter()
        .position(|&byte| byte == b'%')
        .ok_or("no header")?;
    Ok(bytes.into_iter().skip(start).collect())
}

/// The strings in the content of `document`'s first page, decoded by the library (ISO
/// 32000-2:2020, 7.8.2).
///
/// # Errors
///
/// When a call fails or the page's `Contents` are not references.
fn shown(document: &Document) -> Result<Vec<Vec<u8>>, String> {
    let mut options = ObjectOptions::default();
    options.id = document
        .page(&PageOptions::default())
        .and_then(|page| page.id())
        .map_err(|error| failure(&error))?;
    let syntax = document.object(&options).map_err(|error| failure(&error))?;
    let mut lexer = Lexer {
        at: 0,
        bytes: syntax.as_bytes(),
    };
    let first = lexer.token().ok_or("empty page")?;
    let page = lexer
        .value(first)?
        .dictionary()
        .ok_or("page not a dictionary")?;
    let contents = page
        .get(b"Contents".as_slice())
        .cloned()
        .unwrap_or(Value::Null);
    let mut strings = Vec::new();
    for part in contents.array().unwrap_or_else(|| vec![contents]) {
        let Value::Reference(number) = part else {
            return Err(String::from("content not a reference"));
        };
        let data = decoded(document, Some(&Value::Reference(number)))?;
        let mut content = Lexer {
            at: 0,
            bytes: &data,
        };
        while let Some(token) = content.token() {
            if let Token::String(bytes) = token {
                strings.push(bytes);
            }
        }
    }
    Ok(strings)
}

/// The memory, append and file sinks receive the same bytes.
///
/// # Errors
///
/// If a call fails or a sink's bytes differ or are empty.
#[test]
fn sinks_receive_the_same_bytes() -> Result<(), String> {
    let document = open(&corpus("split/pages.pdf"))?;
    let memory = save(&document)?;
    let collected = Arc::new(Collected(Mutex::new(Vec::new())));
    let append: Arc<dyn Append> = Arc::<Collected>::clone(&collected);
    let sink = Sink::from_append(&append, &AppendSinkOptions::default())
        .map_err(|error| failure(&error))?;
    let _report = document
        .save(&sink, None, &SaveOptions::default())
        .map_err(|error| failure(&error))?;
    let appended = collected
        .0
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let dir = scratch("sinks")?;
    let file = dir.join("out.pdf");
    let _written = document
        .save(&file_sink(&file)?, None, &SaveOptions::default())
        .map_err(|error| failure(&error))?;
    ensure(!memory.is_empty(), "memory sink empty")?;
    ensure(appended == memory, "append sink differs")?;
    ensure(read(&file)? == memory, "file sink differs")
}

/// Page labels whose tree, kid, `Nums`, keys, values and `St` are each behind a reference to a
/// reference are carried and moved on (ISO 32000-2:2020, 7.3.10, 7.9.7, 12.4.2).
///
/// Page 1 starts decimal labels at 7, so page 2, the second part's first, is 8.
///
/// # Errors
///
/// If a call fails or the second part's labels are not carried and moved on.
#[test]
fn split_carries_page_labels_behind_references() -> Result<(), String> {
    let saved = parts("split/labels-behind-references.pdf", &by_pages(2))?;
    let file = parse(saved.get(1).ok_or("no second part")?)?;
    let page_labels = file.dictionary(file.get(&file.root()?, "PageLabels"))?;
    let found: Vec<Value> = file
        .get(&page_labels, "Nums")
        .array()
        .ok_or("no Nums")?
        .into_iter()
        .map(|item| {
            file.dictionary(item.clone())
                .map_or(item, Value::Dictionary)
        })
        .collect();
    let expected = vec![
        number("0"),
        Value::Dictionary(Dictionary::from([
            (b"S".to_vec(), name("D")),
            (b"St".to_vec(), number("8")),
        ])),
    ];
    ensure(found == expected, "page labels not carried and moved on")
}

/// Links between pages of one part still lead to them, by destination and by `GoTo` action (ISO
/// 32000-2:2020, 12.3.2.2, 12.6.4.2).
///
/// # Errors
///
/// If a call fails, the part is not one of two pages, or a link leads elsewhere.
#[test]
fn split_keeps_links_within_a_part() -> Result<(), String> {
    let saved = parts("split/links.pdf", &by_ranges(&[1]))?;
    ensure(saved.len() == 1, "not one part")?;
    let file = parse(saved.first().ok_or("no part")?)?;
    let pages: Vec<u32> = file.pages()?.iter().map(|page| page.number).collect();
    let [first, second] = <[u32; 2]>::try_from(pages).map_err(|_pages| "not two pages")?;
    let link = file.annotation(first, 0)?;
    ensure(
        file.get(&link, "Dest") == Value::Array(vec![Value::Reference(second), name("Fit")]),
        "destination of the first page's link",
    )?;
    let action = file.dictionary(file.get(&file.annotation(second, 0)?, "A"))?;
    ensure(
        file.get(&action, "D")
            == Value::Array(vec![
                Value::Reference(first),
                name("XYZ"),
                number("0"),
                number("200"),
                number("0"),
            ]),
        "destination of the second page's GoTo action",
    )
}

/// A saved part holds as many page objects as it has pages (ISO 32000-2:2020, 7.7.3.3).
///
/// # Errors
///
/// If a call fails or a part's page objects are not its pages.
#[test]
fn split_part_holds_only_its_page_objects() -> Result<(), String> {
    let counts = parts("split/pages.pdf", &by_pages(2))?
        .iter()
        .map(|bytes| parse(bytes).map(|file| file.page_objects().to_string()))
        .collect::<Result<Vec<_>, _>>()?
        .join(" ");
    ensure(
        counts == "2 2 1",
        &format!("page objects per part: {counts}"),
    )
}

/// Every part carries the page mode, viewer preferences and extensions, page labels from its
/// first page and an open action to a page it holds.
///
/// One to another part's page, view state, is left out without `allow_loss` (ISO 32000-2:2020,
/// 7.7.2, 12.2, 12.3.2, 12.4.2: pages 0 and 1 are labelled i and ii, 2 and 3 A-5 and A-6).
///
/// # Errors
///
/// If a call fails, a part lacks a catalog entry or keeps an open action to another part.
#[test]
fn split_parts_carry_catalog_entries() -> Result<(), String> {
    let saved = parts("split/open-action.pdf", &by_ranges(&[1, 3]))?;
    ensure(saved.len() == 2, "not two parts")?;
    let roman = |start| {
        Value::Dictionary(Dictionary::from([
            (b"S".to_vec(), name("r")),
            (b"St".to_vec(), number(start)),
        ]))
    };
    let lettered = |start| {
        Value::Dictionary(Dictionary::from([
            (b"P".to_vec(), Value::String(b"A-".to_vec())),
            (b"S".to_vec(), name("D")),
            (b"St".to_vec(), number(start)),
        ]))
    };
    let labels = [
        vec![number("0"), roman("2"), number("1"), lettered("5")],
        vec![number("0"), lettered("6")],
    ];
    for (at, (bytes, nums)) in saved.iter().zip(labels).enumerate() {
        let file = parse(bytes)?;
        let root = file.root()?;
        ensure(
            file.get(&root, "PageMode") == name("UseThumbs"),
            "page mode",
        )?;
        let preferences = file.dictionary(file.get(&root, "ViewerPreferences"))?;
        ensure(
            file.get(&preferences, "HideToolbar") == Value::Bool(true),
            "viewer preferences",
        )?;
        let adobe =
            file.dictionary(file.get(&file.dictionary(file.get(&root, "Extensions"))?, "ADBE"))?;
        ensure(
            file.get(&adobe, "ExtensionLevel") == number("3"),
            "extensions",
        )?;
        let page_labels = file.dictionary(file.get(&root, "PageLabels"))?;
        let found: Vec<Value> = file
            .get(&page_labels, "Nums")
            .array()
            .ok_or("no Nums")?
            .into_iter()
            .map(|item| {
                file.dictionary(item.clone())
                    .map_or(item, Value::Dictionary)
            })
            .collect();
        ensure(found == nums, &format!("part {at}: page labels"))?;
        let tree = file.dictionary(file.get(&root, "Pages"))?;
        let kids = file.get(&tree, "Kids").array().ok_or("no Kids")?;
        let action = file.get(&root, "OpenAction");
        if at == 0 {
            ensure(
                action == Value::Array(vec![kids.get(1).cloned().ok_or("no page")?, name("Fit")]),
                "open action",
            )?;
        } else {
            ensure(action == Value::Null, "open action to another part kept")?;
        }
    }
    Ok(())
}

/// Every part carries the output condition, the profile bytes and the shown layer on (ISO
/// 32000-2:2020, 8.11.4, 14.11.5); the conformance suite covers the rest.
///
/// # Errors
///
/// If a call fails or a part lacks the output intent, its profile bytes or the shown layer.
#[test]
fn split_parts_carry_info_output_intents_and_layers() -> Result<(), String> {
    let path = "split/info-intents-layers.pdf";
    let source = parse(&read(&corpus(path))?)?;
    let saved = parts(path, &by_pages(1))?;
    ensure(saved.len() == 2, "not two parts")?;
    for bytes in &saved {
        let file = parse(bytes)?;
        let (condition, profile) = intent(&file)?;
        ensure(
            condition == Value::String(b"Carried condition".to_vec()),
            "output condition",
        )?;
        ensure(
            profile.is_some() && profile == intent(&source)?.1,
            "output profile bytes",
        )?;
        let properties = file.dictionary(file.get(&file.root()?, "OCProperties"))?;
        let default = file.dictionary(file.get(&properties, "D"))?;
        let off = file.get(&default, "OFF").array().unwrap_or_default();
        let base_off = file.get(&default, "BaseState") == name("OFF");
        let mut shown = false;
        for group in file.get(&properties, "OCGs").array().ok_or("no OCGs")? {
            let named = file.get(&file.dictionary(group.clone())?, "Name");
            if named == Value::String(b"Shown".to_vec()) {
                let on = file.get(&default, "ON").array().unwrap_or_default();
                shown = !off.contains(&group) && (on.contains(&group) || !base_off);
            }
        }
        ensure(shown, "shown layer")?;
    }
    Ok(())
}

/// Each part holds its pages' content streams in order, and exactly the streams of their own and
/// inherited resources, byte for byte (ISO 32000-2:2020, 7.7.3.3, 7.7.3.4).
///
/// # Errors
///
/// If a call fails or a part's contents or streams differ.
#[test]
fn split_parts_keep_streams_byte_for_byte() -> Result<(), String> {
    let source = parse(&read(&corpus("split/pages.pdf"))?)?.pages()?;
    let saved = parts("split/pages.pdf", &by_ranges(&[1, 3]))?;
    let ranges: [Range<usize>; 2] = [1..3, 3..5];
    ensure(saved.len() == ranges.len(), "not two parts")?;
    for (bytes, range) in saved.iter().zip(ranges) {
        let file = parse(bytes)?;
        let expected = source.get(range.clone()).unwrap_or_default();
        let contents: Vec<Vec<Vec<u8>>> = file
            .pages()?
            .into_iter()
            .map(|page| page.contents)
            .collect();
        let wanted: Vec<Vec<Vec<u8>>> = expected.iter().map(|page| page.contents.clone()).collect();
        let label = format!("part of pages {}..{}", range.start, range.end);
        ensure(contents == wanted, &format!("{label}: contents differ"))?;
        let streams: BTreeSet<Vec<u8>> = expected
            .iter()
            .flat_map(|page| page.contents.iter().chain(&page.resources).cloned())
            .collect();
        ensure(
            file.streams() == streams,
            &format!("{label}: streams differ"),
        )?;
    }
    Ok(())
}

/// The offset the last `startxref` of `bytes` gives; only `%%EOF` and white space may follow it
/// (ISO 32000-2:2020, 7.5.5).
///
/// # Errors
///
/// When there is none, or more follows.
fn startxref(bytes: &[u8]) -> Result<usize, String> {
    let at = bytes
        .windows(9)
        .rposition(|window| window == b"startxref")
        .ok_or("no startxref")?;
    let mut lexer = Lexer {
        at: at.saturating_add(9),
        bytes,
    };
    let Some(Token::Number(offset)) = lexer.token() else {
        return Err(String::from("startxref without offset"));
    };
    ensure(
        bytes.get(lexer.at..).unwrap_or_default().trim_ascii() == b"%%EOF",
        "startxref not followed by %%EOF alone",
    )?;
    offset
        .parse()
        .map_err(|_err| String::from("startxref offset not a whole number"))
}

/// Opens `bytes` with `password`, failing at the first deviation (ISO 32000-2:2020, 7.5).
///
/// # Errors
///
/// When the file cannot be opened so.
fn strict(bytes: Vec<u8>, password: &str) -> Result<Document, String> {
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(bytes);
    let mut options = OpenOptions::default();
    options.password = String::from(password);
    options.strict = true;
    Source::from_bytes(&source)
        .and_then(|opened| Document::open(&opened, None, &options))
        .map_err(|error| failure(&error))
}

/// The cross-reference table whose `xref` begins exactly at `at` in `bytes`, and its trailer (ISO
/// 32000-2:2020, 7.5.4, 7.5.5).
///
/// # Errors
///
/// When no table begins there or it is malformed.
fn table(bytes: &[u8], at: usize) -> Result<Section, String> {
    ensure(
        bytes
            .get(at..)
            .is_some_and(|rest| rest.starts_with(b"xref")),
        &format!("no xref at {at}"),
    )?;
    let mut lexer = Lexer {
        at: at.saturating_add(4),
        bytes,
    };
    let mut entries = BTreeMap::new();
    loop {
        match lexer.token().ok_or("table without trailer")? {
            Token::Keyword(word) if word == b"trailer" => break,
            Token::Number(first) => {
                let Some(Token::Number(count)) = lexer.token() else {
                    return Err(String::from("subsection without count"));
                };
                let start: u32 = first
                    .parse()
                    .map_err(|_err| String::from("bad subsection start"))?;
                let end = count
                    .parse::<u32>()
                    .ok()
                    .and_then(|counted| start.checked_add(counted))
                    .ok_or("bad subsection count")?;
                for number in start..end {
                    let (
                        Some(Token::Number(offset)),
                        Some(Token::Number(generation)),
                        Some(Token::Keyword(kind)),
                    ) = (lexer.token(), lexer.token(), lexer.token())
                    else {
                        return Err(format!("entry {number} malformed"));
                    };
                    let in_use = match kind.as_slice() {
                        b"n" => true,
                        b"f" => false,
                        _ => return Err(format!("entry {number} neither n nor f")),
                    };
                    let entry = (
                        offset
                            .parse()
                            .map_err(|_err| format!("entry {number}: bad offset"))?,
                        generation
                            .parse()
                            .map_err(|_err| format!("entry {number}: bad generation"))?,
                        in_use,
                    );
                    let _old = entries.insert(number, entry);
                }
            }
            Token::ArrayEnd
            | Token::ArrayStart
            | Token::DictionaryEnd
            | Token::DictionaryStart
            | Token::Keyword(_)
            | Token::Name(_)
            | Token::String(_) => return Err(String::from("table malformed")),
        }
    }
    let next = lexer.token().ok_or("empty trailer")?;
    let trailer = lexer
        .value(next)?
        .dictionary()
        .ok_or("trailer not a dictionary")?;
    Ok(Section { entries, trailer })
}

/// The title of `document`'s Info.
///
/// # Errors
///
/// When it cannot be read.
fn title(document: &Document) -> Result<String, String> {
    document
        .info_dictionary()
        .map(|info| info.title)
        .map_err(|error| failure(&error))
}

/// Every stream keeps its stored bytes, whatever its filters or Length (ISO 32000-2:2020, 7.3.8,
/// 7.4).
///
/// # Errors
///
/// If a call fails or the stream bytes differ.
#[test]
fn unchanged_streams_keep_their_bytes() -> Result<(), String> {
    let path = corpus("save/streams.pdf");
    let source = parse(&read(&path)?)?;
    let saved = parse(&save(&open(&path)?)?)?;
    ensure(saved.streams() == source.streams(), "stream bytes differ")
}

/// With `EncryptMetadata` false, the saved metadata stream is stored unencrypted and reads back,
/// while the content and strings stay encrypted (ISO 32000-2:2020, 7.6.4.2).
///
/// # Errors
///
/// If a call fails, the metadata is not stored plain or does not read back, or other data is
/// stored plain.
#[test]
fn unencrypted_metadata_stays_plain_when_saved() -> Result<(), String> {
    /// The XMP packet's identifier (ISO 16684-1:2019, 7.3.2).
    const PACKET: &str = "W5M0MpCehiHzreSzNTczkc9d";
    for (path, cipher) in [
        (
            "encryption/r4-aes-128-encrypt-metadata-false.pdf",
            Cipher::Aes128,
        ),
        (
            "encryption/r6-aes-256-encrypt-metadata-false.pdf",
            Cipher::Aes256,
        ),
    ] {
        let checked = || -> Result<(), String> {
            let bytes = user_save(path)?;
            ensure(holds(&bytes, PACKET), "the metadata is stored encrypted")?;
            ensure(!holds(&bytes, "Secret"), "the content is stored plain")?;
            let file = parse(&bytes)?;
            let info = file.dictionary(file.get(&file.trailer, "Info"))?;
            ensure(
                file.get(&info, "Title") != Value::String(b"Secret title".to_vec()),
                "the title is stored plain",
            )?;
            let decrypted = parse(&plain(&kept(&bytes, ("user", "owner"), cipher)?)?)?;
            ensure(
                decrypted
                    .root()?
                    .get(b"Metadata".as_slice())
                    .and_then(|metadata| decrypted.data(metadata))
                    .is_some_and(|data| holds(&data, PACKET)),
                "the metadata does not read back",
            )
        };
        checked().map_err(|error| format!("{path}: {error}"))?;
    }
    Ok(())
}

/// Fails if `document` lists a warning.
///
/// # Errors
///
/// When the warnings cannot be read or one is listed.
fn unwarned(document: &Document) -> Result<(), String> {
    let warnings = document.warnings().map_err(|error| failure(&error))?;
    let mut clauses = Vec::new();
    while let Some(deviation) = warnings.next().map_err(|error| failure(&error))? {
        clauses.push(format!("{} {}", deviation.clause, deviation.message));
    }
    ensure(
        clauses.is_empty(),
        &format!("warnings {}", clauses.join("; ")),
    )
}

/// What `output` holds after the `source` bytes it begins with (ISO 32000-2:2020, 7.5.6).
///
/// # Errors
///
/// When `output` does not begin with `source` or adds nothing.
fn update<'output>(source: &[u8], output: &'output [u8]) -> Result<&'output [u8], String> {
    let added = output
        .strip_prefix(source)
        .ok_or("the output does not begin with the source's bytes")?;
    ensure(!added.is_empty(), "nothing appended")?;
    Ok(added)
}

/// The corpus file `relative` opened with the password user and saved with the default options.
///
/// # Errors
///
/// When the file cannot be read, opened or saved.
fn user_save(relative: &str) -> Result<Vec<u8>, String> {
    save(&opened(read(&corpus(relative))?, "user").map_err(|error| failure(&error))?)
}
