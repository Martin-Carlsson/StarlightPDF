//! Peak allocation of saving.

extern crate alloc;

use alloc::sync::Arc;
use core::error::Error;
use core::fmt::Write as _;
use core::iter;
use core::sync::atomic::{AtomicU64, Ordering};
use std::io;

use starlightpdf::arrange::{SplitBy, SplitOptions};
use starlightpdf::document::{Document, OpenOptions, Optimization, SaveOptions};
use starlightpdf::input::{BytesSourceOptions, ReadAt, ReadAtSourceOptions, Source};
use starlightpdf::limits::{ResourcePolicy, ResourcePolicyOptions};
use starlightpdf::output::{Append, AppendSinkOptions, MemorySinkOptions, Sink};
use starlightpdf::rendering::ColorSpace;
use starlightpdf::{ErrorCode, PdfError};
use starlightpdf_memory::{adler_run, adler_value, peak};

/// Most bytes saving the file of four object streams, each two 4 MiB predictor rows, may hold at once: the 10,592,644
/// main holds, one stream's rows at a time, and 1,990,268 bytes more.
const PREDICTED_BOUND: usize = 0xC0_0000;

/// The bytes of a row of the PNG predictor of 65,536 columns of 32 colours of 16 bits (ISO 32000-2:2020, 7.4.4.4).
const ROW: usize = 0x40_0000;

/// Graphics states the first content stream of [`deep_states_file`] saves (ISO 32000-2:2020, 8.4.2).
const DEPTH: usize = 2_000;

/// Small content streams of [`deep_states_file`] after its first.
const STREAMS: usize = 500;

/// Most bytes saving the file of [`deep_states_file`] with every colour grey may hold at once; measured 1,636,104.
const GRAY_BOUND: usize = 1_703_936;

/// Most bytes saving the file of [`inline_image_file`] with every colour grey may hold at once; measured 339,695.
const GRAY_INLINE_BOUND: usize = 0x6_0000;

/// Samples a side of the inline image of [`inline_image_file`].
const SIDE: usize = 0x1000;

/// Most bytes saving the file of [`operands_file`] with every colour grey may hold at once; measured 624,875.
const GRAY_OPERANDS_BOUND: usize = 0xB_0000;

/// Bytes of the comment of [`operands_file`], and empty names before its `RG`'s own operands.
const OPERANDS: usize = 0x100_0000;

/// Distinct graphics state parameter dictionaries of [`states_file`].
const STATES: usize = 2_000;

/// Distinct graphics state parameter dictionaries of [`deep_copies_file`] before its copies.
const PADDED: usize = 300;

/// Bytes of the string each of the first [`PADDED`] members of [`deep_copies_file`] holds.
const PAD: usize = 4_096;

/// Copies of one graphics state parameter dictionary [`deep_copies_file`] ends with.
const COPIES: usize = 40;

/// Stitching functions of the chain of [`chain_file`].
const LINKS: usize = 100_000;

/// Stitching functions of the shorter chain of [`deduplicate_path_is_limited`].
const SHORT_LINKS: usize = 20_000;

/// The decoded limit of [`deduplicate_path_is_limited`], less than the 80,000 bytes [`SHORT_LINKS`] numbers of 4 bytes
/// take.
const PATH_LIMIT: u64 = 0x1_0000;

/// Most bytes saving [`chain_file`] with identical objects stored once may hold at once beyond a plain save's peak;
/// measured 564,503.
const CHAIN_BOUND: usize = 0xA_0000;

/// Bytes of the charstring data of [`overlap_file`]'s font program.
const REGION: usize = 0x10_0000;

/// Glyphs of the font program of [`overlap_file`].
const GLYPHS: u8 = 97;

/// Most bytes subsetting the font of [`overlap_file`] may hold at once beyond a plain save's peak; measured 2,082,073.
const OVERLAP_BOUND: usize = 0x24_0000;

/// Pages of [`hidden_tree_file`], each drawing its own chain of forms.
const TREES: usize = 192;

/// Forms of each chain of [`hidden_tree_file`].
const CHAIN: usize = 12;

/// Most bytes subsetting the fonts of [`hidden_tree_file`] may hold at once beyond a plain save's peak; measured
/// 144,210.
const TREE_SUBSET_BOUND: usize = 0x2_B000;

/// Most bytes downsampling the images of [`hidden_tree_file`] may hold at once beyond a plain save's peak; measured
/// 141,714.
const TREE_RESOLUTION_BOUND: usize = 0x2_A000;

/// Bytes of zeros the first Private DICT of [`privates_file`]'s font program spans.
const ZEROS: usize = 0x10_0000;

/// Most bytes subsetting the font of [`privates_file`] may hold at once beyond a plain save's peak; measured
/// 2,075,314.
const PRIVATES_BOUND: usize = 0x24_0000;

/// Pages of [`shear_tree_file`], each drawing its chain in a matrix of its own.
const SHEAR_PAGES: usize = 4;

/// Forms of the chain of [`shear_tree_file`].
const SHEAR_LEVELS: u32 = 15;

/// Most bytes downsampling the image of [`shear_tree_file`] may hold at once beyond a plain save's peak; measured
/// 3,511,805.
const SHEAR_BOUND: usize = 0x40_0000;

/// Fonts of [`font_grid_file`].
const GRID_FONTS: usize = 400;

/// Forms of [`font_grid_file`] that its hub draws.
const GRID_FORMS: usize = 400;

/// Most bytes subsetting the font of [`font_grid_file`] may hold at once beyond a plain save's peak; measured
/// 6,080,297.
const GRID_BOUND: usize = 0x70_0000;

/// Most bytes saving [`chain_file`] with its objects in object streams may hold at once beyond a plain save's peak;
/// measured 256,128.
const OBJECT_STREAMS_BOUND: usize = 0x4_C000;

/// Pages of [`shared_images_file`].
const SHARING_PAGES: usize = 200;

/// Names of the one dictionary of images of [`shared_images_file`].
const IMAGE_NAMES: usize = 2_000;

/// The decoded limit [`near_limit_file`]'s object streams each decode to 4 KiB short of.
const NEAR_LIMIT: u64 = 0x40_0000;

/// Object streams of [`near_limit_file`].
const NEAR_STREAMS: usize = 6;

/// Most bytes storing identical objects of [`near_limit_file`] once under a decoded limit of [`NEAR_LIMIT`] may hold at
/// once beyond a plain save's peak; measured 4,327,664.
const NEAR_BOUND: usize = 0x48_0000;

/// Pages of [`page_members_file`].
const MEMBER_PAGES: usize = 20;

/// Pairs of a space and a line feed after each member of [`page_members_file`]'s object stream where it decodes past
/// 1 MiB.
const MEMBER_PAD: usize = 0x4000;

/// Pairs of a space and a line feed after each member of [`page_members_file`]'s object stream where it decodes to
/// under 1 MiB.
const MEMBER_PAD_UNDER: usize = 0x2600;

/// Pages of [`competing_file`].
const COMPETING_PAGES: usize = 10;

/// The decoded limit of saving [`competing_file`], 16/9 of what each of its two object streams decodes to.
const COMPETING_LIMIT: u64 = 0x20_0000;

/// The decoded limit of saving [`padded_members_file`], 4 KiB past what its object stream decodes to.
const PADDED_LIMIT: u64 = 0x100_0000;

/// Most bytes saving [`padded_members_file`] under a decoded limit of [`PADDED_LIMIT`] may hold at once beyond a plain
/// save's peak; measured 260,401.
const PADDED_BOUND: usize = 0x4_8000;

/// The decoded limit of saving [`padded_font_file`], past what its font program decodes to by under 4 KiB.
const FONT_LIMIT: u64 = 0x40_0000;

/// Most bytes subsetting the font of [`padded_font_file`] under a decoded limit of [`FONT_LIMIT`] may hold at once
/// beyond a plain save's peak; measured 4,203,289.
const FONT_BOUND: usize = 0x42_0000;

/// Most bytes subsetting the font of [`noise_font_file`] under a decoded limit of [`FONT_LIMIT`] may hold at once
/// beyond a plain save's peak; measured 4,283,038.
const NOISE_BOUND: usize = 0x42_8000;

/// Columns and rows of the image of [`flat_image_file`].
const FLAT: usize = 0x800;

/// Annotations of [`annotated_file`]'s page.
const ANNOTATIONS: usize = 300;

/// Object streams of [`annotated_file`], its page and annotations members of each in turn.
const ANNOTATION_STREAMS: usize = 3;

/// The decoded limit of saving [`kept_contents_file`]: 4 MiB.
const KEPT_LIMIT: u64 = 0x40_0000;

/// References of the indirect Contents array of [`kept_contents_file`]'s page, 6 bytes each.
const KEPT_REFERENCES: usize = 20_000;

/// Spaces of [`kept_contents_file`]'s object stream before its last two members, which with them decode to just under
/// [`KEPT_LIMIT`].
const KEPT_PAD: usize = 0x3E_0000;

/// Most bytes turning grey [`kept_contents_file`] under [`KEPT_LIMIT`] may hold at once: the limit and its caches.
const KEPT_BOUND: usize = 0x60_0000;

/// What the steps of the test return.
type Made<T> = Result<T, Box<dyn Error>>;

/// Bits gathered into bytes.
#[derive(Default)]
struct Bits {
    /// The bits of the byte begun.
    byte: u8,
    /// Whole bytes.
    bytes: Vec<u8>,
    /// Bits in the byte begun.
    count: u32,
}

impl Bits {
    /// Appends a Huffman code of `width` bits, its highest first (RFC 1951, 3.1.1).
    fn code(&mut self, code: u16, width: u32) {
        for place in (0..width).rev() {
            self.push(code.wrapping_shr(place) & 1 == 1);
        }
    }

    /// Appends a bit, into each byte's lowest first.
    fn push(&mut self, one: bool) {
        if one {
            self.byte |= 1_u8.wrapping_shl(self.count);
        }
        self.count = self.count.saturating_add(1);
        if self.count == 8 {
            self.bytes.push(self.byte);
            self.byte = 0;
            self.count = 0;
        }
    }
}

/// A file's bytes, counting those read.
struct Counting {
    /// The file.
    bytes: Vec<u8>,
    /// Bytes read.
    read: AtomicU64,
}

/// Output dropped as written.
struct Dropped;

impl ReadAt for Counting {
    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> io::Result<usize> {
        let rest = usize::try_from(offset)
            .ok()
            .and_then(|start| self.bytes.get(start..))
            .unwrap_or_default();
        let count = rest.len().min(buffer.len());
        let none = || io::Error::other("a range");
        buffer
            .get_mut(..count)
            .ok_or_else(none)?
            .copy_from_slice(rest.get(..count).ok_or_else(none)?);
        let _previous = self.read.fetch_add(
            u64::try_from(count).map_err(io::Error::other)?,
            Ordering::Relaxed,
        );
        Ok(count)
    }

    fn size(&self) -> io::Result<u64> {
        u64::try_from(self.bytes.len()).map_err(io::Error::other)
    }
}

impl Append for Dropped {
    fn append(&self, _bytes: &[u8]) -> io::Result<()> {
        Ok(())
    }
}

/// A zlib stream of `data` in one fixed-Huffman block: each run's first byte a literal, then repeats of the byte before
/// (RFC 1951, 3.2.6).
fn zlib(data: &[u8]) -> Made<Vec<u8>> {
    let mut bits = Bits::default();
    bits.bytes.extend_from_slice(&[0x78, 0x01]);
    for bit in [true, true, false] {
        bits.push(bit);
    }
    let mut sum = (1, 0);
    for run in data.chunk_by(|one, other| one == other) {
        let byte = *run.first().ok_or("a run")?;
        let literal = |out: &mut Bits| {
            if byte < 144 {
                out.code(u16::from(byte).saturating_add(0x30), 8);
            } else {
                out.code(u16::from(byte).saturating_add(0x100), 9);
            }
        };
        literal(&mut bits);
        let mut rest = run.len().saturating_sub(1);
        while rest >= 258 {
            // Length 258 is code 285; distance 1 is code 0.
            bits.code(0xC5, 8);
            bits.code(0, 5);
            rest = rest.saturating_sub(258);
        }
        for _ in 0..rest {
            literal(&mut bits);
        }
        sum = adler_run(sum, byte, u64::try_from(run.len())?).ok_or("Adler-32")?;
    }
    bits.code(0, 7);
    while bits.count > 0 {
        bits.push(false);
    }
    let value = adler_value(sum).ok_or("Adler-32")?;
    for shift in [24_u32, 16, 8, 0] {
        bits.bytes
            .push(u8::try_from(value.wrapping_shr(shift) & 0xFF)?);
    }
    Ok(bits.bytes)
}

/// An object stream of objects `first` and `first` + 1, the second in its second row, behind a Flate stage with the
/// predictor of [`ROW`]s (ISO 32000-2:2020, 7.4.4.4, 7.5.7).
fn container(first: u32) -> Made<Vec<u8>> {
    let start = 64;
    let at = ROW.saturating_add(100).saturating_sub(start);
    let mut text = vec![b' '; ROW.saturating_mul(2)];
    let mut put = |offset: usize, bytes: &[u8]| -> Made<()> {
        text.get_mut(offset..offset.saturating_add(bytes.len()))
            .ok_or("a place")?
            .copy_from_slice(bytes);
        Ok(())
    };
    put(
        0,
        format!("{first} 0 {} {at}\n", first.saturating_add(1)).as_bytes(),
    )?;
    put(start, b"(m0aa)")?;
    put(start.saturating_add(at), b"(m1bb)")?;
    // Each row's filter type, None (PNG, 9.2).
    let mut rows = Vec::new();
    for row in text.chunks(ROW) {
        rows.push(0);
        rows.extend_from_slice(row);
    }
    let data = zlib(&rows)?;
    Ok([
        format!(
            "<< /Type /ObjStm /N 2 /First {start} /Length {} /Filter /FlateDecode /DecodeParms << /Predictor 12 \
             /Columns 65536 /Colors 32 /BitsPerComponent 16 >> >>\nstream\n",
            data.len()
        )
        .as_bytes(),
        &data,
        b"\nendstream",
    ]
    .concat())
}

/// A file of one page whose catalog lists the first member of each of four object streams, then each second member, by a
/// cross-reference stream (ISO 32000-2:2020, 7.5.7, 7.5.8).
fn predicted_file() -> Made<Vec<u8>> {
    let members = [100_u32, 102, 104, 106];
    let listed = members
        .iter()
        .chain(&members)
        .zip((0_u8..8).map(|place| u32::from(place >= 4)))
        .map(|(first, second)| format!("{} 0 R", first.saturating_add(second)))
        .collect::<Vec<_>>()
        .join(" ");
    let mut plain = vec![
        (
            1_u32,
            format!("<< /Type /Catalog /Pages 2 0 R /Arr [{listed}] >>").into_bytes(),
        ),
        (2, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec()),
        (
            3,
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 10 10] >>".to_vec(),
        ),
    ];
    for (number, first) in (10_u32..).zip(members) {
        plain.push((number, container(first)?));
    }
    let mut packed = Vec::new();
    for (container, first) in (10_usize..).zip(members) {
        for index in 0..2_u16 {
            let number = usize::try_from(first)?.saturating_add(usize::from(index));
            packed.push((number, container, index));
        }
    }
    cross_referenced(plain, &packed, 108)
}

/// A PDF 1.7 file of `plain` objects, by number, and `packed` ones, by number, object stream and index, behind a
/// cross-reference stream, the last of `size` objects, naming catalog 1 (ISO 32000-2:2020, 7.5.8).
fn cross_referenced(
    plain: Vec<(u32, Vec<u8>)>,
    packed: &[(usize, usize, u16)],
    size: usize,
) -> Made<Vec<u8>> {
    let mut file = b"%PDF-1.7\n".to_vec();
    // Each entry: type, offset or container, generation or index (7.5.8.3).
    let mut rows = vec![[0_u8; 7]; size];
    let entry = |kind: u8, field: usize, index: u16| -> Made<[u8; 7]> {
        let value = u32::try_from(field)?;
        let byte = |shift: u32| u8::try_from(value.wrapping_shr(shift) & 0xFF);
        Ok([
            kind,
            byte(24)?,
            byte(16)?,
            byte(8)?,
            byte(0)?,
            u8::try_from(index.wrapping_shr(8))?,
            u8::try_from(index & 0xFF)?,
        ])
    };
    for (number, body) in plain {
        *rows.get_mut(usize::try_from(number)?).ok_or("an entry")? = entry(1, file.len(), 0)?;
        file.extend_from_slice(format!("{number} 0 obj\n").as_bytes());
        file.extend(body);
        file.extend_from_slice(b"\nendobj\n");
    }
    for &(number, container, index) in packed {
        *rows.get_mut(number).ok_or("an entry")? = entry(2, container, index)?;
    }
    let start = file.len();
    *rows.get_mut(size.saturating_sub(1)).ok_or("an entry")? = entry(1, start, 0)?;
    let table = rows.concat();
    file.extend_from_slice(
        format!(
            "{} 0 obj\n<< /Type /XRef /Size {size} /W [1 4 2] /Root 1 0 R /Length {} >>\nstream\n",
            size.saturating_sub(1),
            table.len()
        )
        .as_bytes(),
    );
    file.extend(table);
    file.extend_from_slice(format!("\nendstream\nendobj\nstartxref\n{start}\n%%EOF\n").as_bytes());
    Ok(file)
}

/// A file of one page whose resources name [`STATES`] distinct graphics state parameter dictionaries in
/// [`packed_states`].
fn states_file() -> Made<Vec<u8>> {
    let members: Vec<String> = (0..STATES)
        .map(|index| format!("<< /Type /ExtGState /LW {index} >>"))
        .collect();
    packed_states(&members)
}

/// A file of one page whose resources name [`PADDED`] distinct graphics state parameter dictionaries, each holding a
/// string of [`PAD`] bytes, then [`COPIES`] alike, in [`packed_states`]: its object stream decodes past 1 MiB, the
/// first copy past it, each other compared with that one, behind it (ISO 32000-2:2020, 7.3.4.2, 8.4.5).
fn deep_copies_file() -> Made<Vec<u8>> {
    let pad = "a".repeat(PAD);
    let mut members: Vec<String> = (0..PADDED)
        .map(|index| format!("<< /Type /ExtGState /LW {index} /Pad ({pad}) >>"))
        .collect();
    members.extend(iter::repeat_n(
        String::from("<< /Type /ExtGState /LW 0.5 >>"),
        COPIES,
    ));
    packed_states(&members)
}

/// A file of one page whose resources name `members`, graphics state parameter dictionaries, objects 5 on, in one Flate
/// object stream, object 4, behind a cross-reference stream (ISO 32000-2:2020, 7.5.7, 7.5.8, 8.4.5).
fn packed_states(members: &[String]) -> Made<Vec<u8>> {
    let mut offsets = String::new();
    let mut texts = String::new();
    let mut names = String::new();
    let mut packed = Vec::new();
    for (index, (number, member)) in (5_usize..).zip(members).enumerate() {
        write!(offsets, "{number} {} ", texts.len())?;
        writeln!(texts, "{member}")?;
        write!(names, " /G{index} {number} 0 R")?;
        packed.push((number, 4, u16::try_from(index)?));
    }
    let data = zlib(format!("{offsets}{texts}").as_bytes())?;
    let container = [
        format!(
            "<< /Type /ObjStm /N {} /First {} /Filter /FlateDecode /Length {} >>\nstream\n",
            members.len(),
            offsets.len(),
            data.len()
        )
        .as_bytes(),
        &data,
        b"\nendstream",
    ]
    .concat();
    cross_referenced(
        vec![
            (1, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec()),
            (2, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec()),
            (
                3,
                format!(
                    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 10 10] /Resources << /ExtGState <<{names} >> >> >>"
                )
                .into_bytes(),
            ),
            (4, container),
        ],
        &packed,
        members.len().saturating_add(6),
    )
}

/// A file of one page whose first content stream sets an RGB colour and saves [`DEPTH`] graphics states, then
/// [`STREAMS`] content streams of a comment each, then one restoring the states and filling (ISO 32000-2:2020, 7.8.2,
/// 8.4.2).
fn deep_states_file() -> Made<Vec<u8>> {
    let mut streams = vec![format!("0.2 0.4 0.6 rg {}", "q ".repeat(DEPTH))];
    streams.extend((0..STREAMS).map(|index| format!("% {index}\n")));
    streams.push(format!("{}0 0 10 10 re f", "Q ".repeat(DEPTH)));
    let contents = (4_usize..)
        .take(streams.len())
        .map(|number| format!("{number} 0 R"))
        .collect::<Vec<_>>()
        .join(" ");
    let mut bodies = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents [{contents}] >>"),
    ];
    bodies.extend(
        streams
            .into_iter()
            .map(|data| format!("<< /Length {} >>\nstream\n{data}\nendstream", data.len())),
    );
    assembled(
        &bodies
            .into_iter()
            .map(String::into_bytes)
            .collect::<Vec<_>>(),
    )
}

/// A file of one page drawing an inline 1-bit Separation image of [`SIDE`] x [`SIDE`] zeros, deflated (ISO 32000-2:2020,
/// 8.6.6.4, 8.9.7).
fn inline_image_file() -> Made<Vec<u8>> {
    let bytes = SIDE.saturating_mul(SIDE).checked_div(8).ok_or("a size")?;
    let data = zlib(&vec![0_u8; bytes])?;
    let mut content = format!(
        "q 100 0 0 100 0 0 cm BI /W {SIDE} /H {SIDE} /CS /CS0 /BPC 1 /F /Fl /L {} ID ",
        data.len()
    )
    .into_bytes();
    content.extend(data);
    content.extend_from_slice(b"\nEI Q");
    let space = "/Separation /Spot /DeviceRGB << /FunctionType 2 /Domain [0 1] /C0 [1 1 1] /C1 [0.2 0.4 0.8] /N 1 >>";
    assembled(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources << /ColorSpace << /CS0 [{space}] >> >> \
             /Contents 4 0 R >>"
        )
        .into_bytes(),
        [
            format!("<< /Length {} >>\nstream\n", content.len()).as_bytes(),
            &content,
            b"\nendstream",
        ]
        .concat(),
    ])
}

/// A file of one page that fills, then holds a comment of [`OPERANDS`] bytes and an `RG` of [`OPERANDS`] empty names
/// before its own three operands, deflated (ISO 32000-2:2020, 7.2.4, 7.3.5, 7.8.2).
fn operands_file() -> Made<Vec<u8>> {
    let mut content = b"0 0 1 rg 0 0 50 50 re f\n%".to_vec();
    content.resize(content.len().saturating_add(OPERANDS), b'%');
    content.push(b'\n');
    content.resize(content.len().saturating_add(OPERANDS), b'/');
    content.extend_from_slice(b" 0 0 1 RG 0 0 m 100 100 l S");
    let data = zlib(&content)?;
    assembled(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R >>".to_vec(),
        [
            format!(
                "<< /Length {} /Filter /FlateDecode >>\nstream\n",
                data.len()
            )
            .as_bytes(),
            &data,
            b"\nendstream",
        ]
        .concat(),
    ])
}

/// A file of one page whose shading's function, object 6, is a chain of `links` stitching functions, each but the last
/// of one function, the next (ISO 32000-2:2020, 7.10.4, 8.7.4.5.3).
fn chain_file(links: usize) -> Made<Vec<u8>> {
    let content = "/S sh";
    let mut bodies = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 10 10] /Resources << /Shading << /S 5 0 R >> >> /Contents 4 0 R >>"
            .to_vec(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).into_bytes(),
        b"<< /ShadingType 2 /ColorSpace /DeviceGray /Coords [0 0 10 0] /Function 6 0 R >>".to_vec(),
    ];
    for next in (7_usize..).take(links.saturating_sub(1)) {
        bodies.push(
            format!("<< /FunctionType 3 /Domain [0 1] /Functions [{next} 0 R] /Bounds [] /Encode [0 1] >>")
                .into_bytes(),
        );
    }
    bodies.push(b"<< /FunctionType 2 /Domain [0 1] /C0 [0] /C1 [1] /N 1 >>".to_vec());
    assembled(&bodies)
}

/// A file of one page showing in a CFF font the odd codes 33 to 125, by the standard encoding and the `ISOAdobe`
/// charset the even glyphs 2 to 94, whose charstrings index of [`GLYPHS`] entries gives each even glyph all [`REGION`]
/// bytes of its data, an endchar then zeros, and each odd one the span back to their start, deflated (ISO 32000-2:2020,
/// 9.9; TN 5176, 5, 12, 13).
fn overlap_file() -> Made<Vec<u8>> {
    // After the header, the name index of F, the top dict index and empty string and global subroutine indexes.
    let charstrings = 36_usize;
    let offsets = usize::from(GLYPHS).saturating_add(1);
    let private = charstrings
        .saturating_add(3)
        .saturating_add(offsets.saturating_mul(4))
        .saturating_add(REGION);
    // CharStrings (17) and an empty Private (18) dict after them (TN 5176, 9).
    let top = [
        integer(charstrings)?,
        vec![17],
        integer(0)?,
        integer(private)?,
        vec![18],
    ]
    .concat();
    let mut program = vec![1, 0, 4, 1, 0, 1, 1, 1, 2, b'F', 0, 1, 1, 1];
    program.push(u8::try_from(top.len().saturating_add(1))?);
    program.extend(top);
    program.extend([0, 0, 0, 0, 0, GLYPHS, 4]);
    for index in 0..offsets {
        let offset = if index & 1 == 0 {
            1
        } else {
            REGION.saturating_add(1)
        };
        program.extend(integer(offset)?.get(1..).ok_or("an offset")?);
    }
    program.push(0x0E);
    program.resize(private, 0);
    let mut text = String::new();
    for code in (33_u8..=125).step_by(2) {
        if matches!(code, b'(' | b')' | b'\\') {
            text.push('\\');
        }
        text.push(char::from(code));
    }
    cff_file("Overlap", (33, 125), &text, &zlib(&program)?)
}

/// A file of [`TREES`] pages, each drawing, in content an optional content group that is off hides, its own chain of
/// [`CHAIN`] forms, each but the last drawing the next under a tiling pattern and under a shading pattern given
/// directly (ISO 32000-2:2020, 8.7.3.1, 8.7.4.2, 8.10.1, 8.11.3.2, 8.11.4.3).
fn hidden_tree_file() -> Made<Vec<u8>> {
    let stream = |entries: &str, data: &str| {
        format!(
            "<< {entries}/Length {} >>\nstream\n{data}\nendstream",
            data.len()
        )
        .into_bytes()
    };
    let form = "/Type /XObject /Subtype /Form /BBox [0 0 100 100] /Resources";
    let shading = "<< /PatternType 2 /Shading << /ShadingType 2 /ColorSpace /DeviceRGB /Coords [0 0 1 0] /Function \
                   << /FunctionType 2 /Domain [0 1] /C0 [1 0 0] /C1 [0 0 1] /N 1 >> >> >>";
    let kids = (6_usize..)
        .step_by(CHAIN.saturating_add(1))
        .take(TREES)
        .map(|page| format!("{page} 0 R"))
        .collect::<Vec<_>>()
        .join(" ");
    let mut bodies = vec![
        b"<< /Type /Catalog /Pages 2 0 R /OCProperties << /OCGs [3 0 R] /D << /OFF [3 0 R] >> >> >>".to_vec(),
        format!("<< /Type /Pages /Kids [{kids}] /Count {TREES} >>").into_bytes(),
        b"<< /Type /OCG /Name (L) >>".to_vec(),
        stream(
            "/PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 1 1] /XStep 1 /YStep 1 /Resources << >> ",
            "1 0 0 rg 0 0 1 1 re f",
        ),
        stream("", "/Pattern cs /A scn /OC /L BDC /X Do EMC"),
    ];
    for _ in 0..TREES {
        let first = bodies.len().saturating_add(2);
        bodies.push(
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources << /Pattern << /A 4 0 R >> \
                 /XObject << /X {first} 0 R >> /Properties << /L 3 0 R >> >> /Contents 5 0 R >>"
            )
            .into_bytes(),
        );
        for _ in 1..CHAIN {
            let next = bodies.len().saturating_add(2);
            bodies.push(stream(
                &format!("{form} << /Pattern << /A 4 0 R /B {shading} >> /XObject << /X {next} 0 R >> >> "),
                "q /Pattern cs /A scn /X Do Q q /Pattern cs /B scn /X Do Q",
            ));
        }
        bodies.push(stream(&format!("{form} << >> "), "0 0 1 rg 0 0 1 1 re f"));
    }
    assembled(&bodies)
}

/// A file of one page showing in a CFF font the code 33, by the standard encoding and the `ISOAdobe` charset glyph 2 of
/// 4, whose Top DICT names a Private DICT of [`ZEROS`] zeros, then an empty one (ISO 32000-2:2020, 9.9; TN 5176, 4, 9,
/// 15).
fn privates_file() -> Made<Vec<u8>> {
    // Glyphs 0 and 1 empty, 2 and 3 a line each (TN 5177, 4.1).
    let line = [139_u8, 139, 21, 239, 139, 5, 14];
    let mut index = vec![0, 4, 1, 1, 2, 3];
    let mut data = vec![14, 14];
    for _ in 0..2_u8 {
        data.extend(line);
        index.push(u8::try_from(data.len().saturating_add(1))?);
    }
    index.extend(data);
    // After the header, the name index of F, the top dict index and empty string and global subroutine indexes.
    let charstrings = 47_usize;
    let private = charstrings.saturating_add(index.len());
    // CharStrings (17), then the zeros after them and an empty dict as Private (18) (TN 5176, 9).
    let top = [
        integer(charstrings)?,
        vec![17],
        integer(ZEROS)?,
        integer(private)?,
        vec![18],
        integer(0)?,
        integer(0)?,
        vec![18],
    ]
    .concat();
    let mut program = vec![1, 0, 4, 1, 0, 1, 1, 1, 2, b'F', 0, 1, 1, 1];
    program.push(u8::try_from(top.len().saturating_add(1))?);
    program.extend(top);
    program.extend([0, 0, 0, 0]);
    program.extend(index);
    program.resize(private.saturating_add(ZEROS), 0);
    cff_file("Privates", (33, 33), "!", &zlib(&program)?)
}

/// A file of one page showing `text` in a Type 1 font `name` of the codes `codes` spans, whose CFF program, deflated,
/// is `data` (ISO 32000-2:2020, 9.6.2.1, 9.9).
fn cff_file(name: &str, codes: (u8, u8), text: &str, data: &[u8]) -> Made<Vec<u8>> {
    let (first, last) = codes;
    let widths = vec!["500"; usize::from(last.saturating_sub(first)).saturating_add(1)].join(" ");
    let content = format!("BT /F1 1 Tf 10 10 Td ({text}) Tj ET");
    assembled(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>"
            .to_vec(),
        format!(
            "<< /Type /Font /Subtype /Type1 /BaseFont /{name} /FirstChar {first} /LastChar {last} /Widths [{widths}] \
             /FontDescriptor 6 0 R >>"
        )
        .into_bytes(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).into_bytes(),
        format!(
            "<< /Type /FontDescriptor /FontName /{name} /Flags 32 /FontBBox [0 0 1000 1000] /ItalicAngle 0 /Ascent 800 \
             /Descent 0 /CapHeight 800 /StemV 80 /FontFile3 7 0 R >>"
        )
        .into_bytes(),
        [
            format!(
                "<< /Subtype /Type1C /Filter /FlateDecode /Length {} >>\nstream\n",
                data.len()
            )
            .as_bytes(),
            data,
            b"\nendstream",
        ]
        .concat(),
    ])
}

/// A file of [`SHEAR_PAGES`] pages, each drawing in a matrix of its own a chain of [`SHEAR_LEVELS`] forms, each but the
/// last drawing the next twice, once sheared by a power of 2 of its own, and the last a 64 x 64 image 16 pt a side: in
/// as many matrices as the chain has ways down (ISO 32000-2:2020, 8.3.4, 8.9.5.1, 8.10.1).
fn shear_tree_file() -> Made<Vec<u8>> {
    let levels = usize::try_from(SHEAR_LEVELS)?;
    let stream = |entries: &str, data: &[u8]| {
        [
            format!("<< {entries}/Length {} >>\nstream\n", data.len()).as_bytes(),
            data,
            b"\nendstream",
        ]
        .concat()
    };
    let form = "/Type /XObject /Subtype /Form /BBox [0 0 100 100] /Resources";
    let first = levels.saturating_add(4);
    let kids = (first..)
        .step_by(2)
        .take(SHEAR_PAGES)
        .map(|page| format!("{page} 0 R"))
        .collect::<Vec<_>>()
        .join(" ");
    let mut bodies = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        format!("<< /Type /Pages /Kids [{kids}] /Count {SHEAR_PAGES} >>").into_bytes(),
        stream(
            "/Type /XObject /Subtype /Image /Width 64 /Height 64 /ColorSpace /DeviceGray /BitsPerComponent 8 ",
            &[0x80; 0x1000],
        ),
    ];
    for (level, power) in (0..SHEAR_LEVELS.saturating_sub(1)).zip(17_u32..) {
        // 2 to the -power, exactly: 5 to the power, over 10 to the power.
        let digits = 5_u128.checked_pow(power).ok_or("a power")?;
        let shear = format!("0.{digits:0>width$}", width = usize::try_from(power)?);
        let next = usize::try_from(level)?.saturating_add(5);
        bodies.push(stream(
            &format!("{form} << /XObject << /F {next} 0 R >> >> "),
            format!("q /F Do Q q 1 0 {shear} 1 0 0 cm /F Do Q").as_bytes(),
        ));
    }
    bodies.push(stream(
        &format!("{form} << /XObject << /Im 3 0 R >> >> "),
        b"q 16 0 0 16 0 0 cm /Im Do Q",
    ));
    for (page, scale) in (first..).step_by(2).zip(1..=SHEAR_PAGES) {
        bodies.push(
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources << /XObject << /F 4 0 R >> >> \
                 /Contents {} 0 R >>",
                page.saturating_add(1)
            )
            .into_bytes(),
        );
        bodies.push(stream("", format!("1 0 0 {scale} 0 0 cm /F Do").as_bytes()));
    }
    assembled(&bodies)
}

/// A file of one page that sets each of [`GRID_FONTS`] fonts of one CFF program in turn and draws a form drawing
/// [`GRID_FORMS`] forms, each showing glyph 2 in the font its caller set: [`GRID_FONTS`] x [`GRID_FORMS`] ways a
/// form is drawn (ISO 32000-2:2020, 8.10.1, 9.3.1, 9.9; TN 5176, 4, 13).
fn font_grid_file() -> Made<Vec<u8>> {
    // Glyphs 0 and 1 empty, 2 a line (TN 5177, 4.1).
    let mut glyphs = vec![0, 3, 1, 1, 2, 3, 10];
    glyphs.extend([14, 14, 139, 139, 21, 239, 139, 5, 14]);
    // After the header, the name index of F, the top dict index and empty string and global subroutine indexes.
    let charstrings = 36_usize;
    let private = charstrings.saturating_add(glyphs.len());
    // CharStrings (17) and an empty Private (18) dict after them (TN 5176, 9).
    let top = [
        integer(charstrings)?,
        vec![17],
        integer(0)?,
        integer(private)?,
        vec![18],
    ]
    .concat();
    let mut program = vec![1, 0, 4, 1, 0, 1, 1, 1, 2, b'F', 0, 1, 1, 1];
    program.push(u8::try_from(top.len().saturating_add(1))?);
    program.extend(top);
    program.extend([0, 0, 0, 0]);
    program.extend(glyphs);
    let deflated = zlib(&program)?;
    let stream = |entries: &str, data: &str| {
        format!(
            "<< {entries}/Length {} >>\nstream\n{data}\nendstream",
            data.len()
        )
        .into_bytes()
    };
    let first = 8_usize;
    let forms = first.saturating_add(GRID_FONTS);
    let fonts = (0..GRID_FONTS)
        .zip(first..)
        .map(|(index, number)| format!("/F{index} {number} 0 R"))
        .collect::<Vec<_>>()
        .join(" ");
    let named = (0..GRID_FORMS)
        .zip(forms..)
        .map(|(index, number)| format!("/Y{index} {number} 0 R"))
        .collect::<Vec<_>>()
        .join(" ");
    let content = (0..GRID_FONTS)
        .map(|index| format!("/F{index} 1 Tf /X Do"))
        .collect::<Vec<_>>()
        .join("\n");
    let hub = (0..GRID_FORMS)
        .map(|index| format!("/Y{index} Do"))
        .collect::<Vec<_>>()
        .join(" ");
    let form = "/Type /XObject /Subtype /Form /BBox [0 0 100 100] /Resources";
    let mut bodies = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources << /Font << {fonts} >> /XObject << /X 5 0 R \
             >> >> /Contents 4 0 R >>"
        )
        .into_bytes(),
        stream("", &content),
        stream(&format!("{form} << /XObject << {named} >> >> "), &hub),
        b"<< /Type /FontDescriptor /FontName /Grid /Flags 32 /FontBBox [0 0 1000 1000] /ItalicAngle 0 /Ascent 800 \
          /Descent 0 /CapHeight 800 /StemV 80 /FontFile3 7 0 R >>"
            .to_vec(),
        [
            format!(
                "<< /Subtype /Type1C /Filter /FlateDecode /Length {} >>\nstream\n",
                deflated.len()
            )
            .as_bytes(),
            &deflated,
            b"\nendstream",
        ]
        .concat(),
    ];
    for width in (500_usize..).take(GRID_FONTS) {
        bodies.push(
            format!(
                "<< /Type /Font /Subtype /Type1 /BaseFont /Grid /FirstChar 33 /LastChar 33 /Widths [{width}] \
                 /FontDescriptor 6 0 R >>"
            )
            .into_bytes(),
        );
    }
    for _ in 0..GRID_FORMS {
        bodies.push(stream(&format!("{form} << >> "), "BT (!) Tj ET"));
    }
    assembled(&bodies)
}

/// A file of [`SHARING_PAGES`] pages, each filling in RGB and drawing a 1 x 1 grey image, whose resources, given
/// directly, hold a `CalRGB` space named `space` and one dictionary of [`IMAGE_NAMES`] names of that image
/// (ISO 32000-2:2020, 7.8.3, 8.6.5.6, 8.9.5).
fn shared_images_file(space: &str) -> Made<Vec<u8>> {
    let mut kids = String::new();
    for number in (6_usize..).take(SHARING_PAGES) {
        write!(kids, " {number} 0 R")?;
    }
    let mut names = String::new();
    for index in 0..IMAGE_NAMES {
        write!(names, " /Im{index} 4 0 R")?;
    }
    let content = "0.9 0.2 0.1 rg 10 10 80 80 re f q 50 0 0 50 0 0 cm /Im0 Do Q";
    let page = format!(
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources << /ColorSpace << /{space} [/CalRGB \
         << /WhitePoint [0.9505 1 1.089] /Gamma [2.2 2.2 2.2] >>] >> /XObject 3 0 R >> /Contents 5 0 R >>"
    );
    let mut bodies = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        format!("<< /Type /Pages /Kids [{kids} ] /Count {SHARING_PAGES} >>").into_bytes(),
        format!("<<{names} >>").into_bytes(),
        b"<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8 /Length 1 >>\n\
          stream\n\x80\nendstream"
            .to_vec(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).into_bytes(),
    ];
    bodies.extend(iter::repeat_with(|| page.clone().into_bytes()).take(SHARING_PAGES));
    assembled(&bodies)
}

/// `value` as a CFF integer of 5 bytes, operator 29, its highest byte first (TN 5176, 4).
fn integer(value: usize) -> Made<Vec<u8>> {
    let wide = u32::try_from(value)?;
    let byte = |shift: u32| u8::try_from(wide.wrapping_shr(shift) & 0xFF);
    Ok(vec![29, byte(24)?, byte(16)?, byte(8)?, byte(0)?])
}

/// A PDF 2.0 file of `bodies`, objects 1 on, the first its catalog, behind a cross-reference table (ISO 32000-2:2020,
/// 7.5.4).
fn assembled(bodies: &[Vec<u8>]) -> Made<Vec<u8>> {
    let size = bodies.len().saturating_add(1);
    let mut file = b"%PDF-2.0\n".to_vec();
    let mut table = format!("xref\n0 {size}\n0000000000 65535 f\r\n");
    for (number, body) in (1_usize..).zip(bodies) {
        write!(table, "{:010} 00000 n\r\n", file.len())?;
        file.extend_from_slice(format!("{number} 0 obj\n").as_bytes());
        file.extend_from_slice(body);
        file.extend_from_slice(b"\nendobj\n");
    }
    let start = file.len();
    file.extend_from_slice(
        format!("{table}trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n")
            .as_bytes(),
    );
    Ok(file)
}

/// Asserts that saving `file` with every colour grey succeeds holding no more than `bound` bytes at once.
fn grey_within(file: Made<Vec<u8>>, bound: usize) {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    let found = file
        .map_err(|error| error.to_string())
        .map(|bytes| saved_peak(bytes, &options, kept));
    assert!(matches!(&found, Ok((Ok(()), _))), "outcome {found:?}");
    let top = found.map_or(0, |(_, bytes)| bytes);
    assert!((1..=bound).contains(&top), "peak {top} bytes");
}

/// A sink holding the output in memory.
fn kept() -> Result<Sink, PdfError> {
    Sink::in_memory(&MemorySinkOptions::default())
}

/// A sink dropping the output.
fn dropped() -> Result<Sink, PdfError> {
    let append: Arc<dyn Append> = Arc::new(Dropped);
    Sink::from_append(&append, &AppendSinkOptions::default())
}

/// Opens `file` and saves it with `options` to the sink `made` makes: the outcome and the most bytes held allocated at
/// once.
fn saved_peak(
    file: Vec<u8>,
    options: &SaveOptions,
    made: fn() -> Result<Sink, PdfError>,
) -> (Result<(), ErrorCode>, usize) {
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(file);
    peak(|| {
        let attempt = || -> Result<(), PdfError> {
            let document =
                Document::open(&Source::from_bytes(&source)?, None, &OpenOptions::default())?;
            let sink = made()?;
            drop(document.save(&sink, None, options)?);
            Ok(())
        };
        attempt().map_err(|error| error.code())
    })
}

/// Opens `file`, with a decoded limit of `limit` where given, and saves it to memory with `options`: the bytes the save
/// read.
fn save_reads(file: &[u8], limit: Option<u64>, options: &SaveOptions) -> Made<u64> {
    reads_of(file, limit, options, |document| Ok(document.clone()))
}

/// Opens `file`, with a decoded limit of `limit` where given, and saves to memory with `options` what `chosen` makes of
/// it: the bytes the save read.
fn reads_of(
    file: &[u8],
    limit: Option<u64>,
    options: &SaveOptions,
    chosen: fn(&Document) -> Made<Document>,
) -> Made<u64> {
    let counting = Arc::new(Counting {
        bytes: file.to_vec(),
        read: AtomicU64::new(0),
    });
    let read_at: Arc<dyn ReadAt> = Arc::<Counting>::clone(&counting);
    let policy = limit
        .map(|bytes| {
            let mut limits = ResourcePolicyOptions::default();
            limits.decoded_limit = Some(bytes);
            ResourcePolicy::new(&limits)
        })
        .transpose()?;
    let document = chosen(&Document::open(
        &Source::from_read_at(&read_at, &ReadAtSourceOptions::default())?,
        policy.as_ref(),
        &OpenOptions::default(),
    )?)?;
    counting.read.store(0, Ordering::Relaxed);
    let sink = Sink::in_memory(&MemorySinkOptions::default())?;
    drop(document.save(&sink, None, options)?);
    Ok(counting.read.load(Ordering::Relaxed))
}

/// Saving a file whose members are read from four object streams in turn, each stream's two predictor rows 4 MiB, holds
/// no more than [`PREDICTED_BOUND`] (ISO 32000-2:2020, 7.4.4.4, 7.5.7).
#[test]
fn save_of_members_behind_predictors_is_bounded() {
    let found = predicted_file()
        .map_err(|error| error.to_string())
        .map(|file| saved_peak(file, &SaveOptions::default(), kept));
    assert!(matches!(&found, Ok((Ok(()), _))), "outcome {found:?}");
    let top = found.map_or(0, |(_, bytes)| bytes);
    assert!((1..=PREDICTED_BOUND).contains(&top), "peak {top} bytes");
}

/// Turning grey a page whose [`STREAMS`] small content streams each begin under the [`DEPTH`] graphics states its first
/// saves holds no more than [`GRAY_BOUND`] (ISO 32000-2:2020, 7.8.2, 8.4.2, 10.4.2.2).
#[test]
fn gray_streams_are_bounded() {
    grey_within(deep_states_file(), GRAY_BOUND);
}

/// Turning grey a page whose inline 1-bit image of [`SIDE`] x [`SIDE`] samples, 2 MiB decoded, takes 16 MiB at 8 bits
/// holds no more than [`GRAY_INLINE_BOUND`] (ISO 32000-2:2020, 8.9.7, 10.4.2.2).
#[test]
fn gray_inline_is_bounded() {
    grey_within(inline_image_file(), GRAY_INLINE_BOUND);
}

/// Turning grey a page whose comment and whose one operation each take [`OPERANDS`] bytes, of which the renderer
/// keeps no comment and 64 operands, holds no more than [`GRAY_OPERANDS_BOUND`] (ISO 32000-2:2020, 7.2.4, 7.8.2,
/// 10.4.2.2).
#[test]
fn gray_operands_are_bounded() {
    grey_within(operands_file(), GRAY_OPERANDS_BOUND);
}

/// Asserts that storing identical objects of the file `made` once reads at most twice the bytes a plain save reads.
fn deduplicate_reads_within(made: Made<Vec<u8>>) {
    let found = made
        .and_then(|file| {
            Ok((
                save_reads(&file, None, &SaveOptions::default())?,
                save_reads(&file, None, &optimized(Optimization::Deduplicate))?,
            ))
        })
        .map_err(|error| error.to_string());
    assert!(
        matches!(found, Ok((plain, deduplicated)) if (1..=plain.saturating_mul(2)).contains(&deduplicated)),
        "bytes read {found:?}"
    );
}

/// Storing identical objects once reads the [`STATES`] members of [`states_file`]'s object stream with at most twice
/// the bytes a plain save reads (ISO 32000-2:2020, 7.5.7).
#[test]
fn deduplicate_reads_are_bounded() {
    deduplicate_reads_within(states_file());
}

/// Storing identical objects once reads [`deep_copies_file`], whose object stream decodes past 1 MiB and whose copies
/// past that are each compared with one behind them, with at most twice the bytes a plain save reads (ISO 32000-2:2020,
/// 7.5.7).
#[test]
fn deduplicate_deep_copies_reads_are_bounded() {
    deduplicate_reads_within(deep_copies_file());
}

/// Asserts that saving the file `made` with `options` succeeds holding no more than `bound` bytes at once beyond what a
/// plain save holds, both dropping their output.
fn beyond_plain_within(made: Made<Vec<u8>>, options: &SaveOptions, bound: usize) {
    let found = made.map_err(|error| error.to_string()).map(|file| {
        (
            saved_peak(file.clone(), &SaveOptions::default(), dropped),
            saved_peak(file, options, dropped),
        )
    });
    assert!(
        matches!(&found, Ok(((Ok(()), _), (Ok(()), _)))),
        "outcome {found:?}"
    );
    let (plain, optimized) = found.map_or((0, 0), |((_, before), (_, after))| (before, after));
    assert!(
        (1..=plain.saturating_add(bound)).contains(&optimized),
        "peaks {plain} bytes plain, {optimized} optimized"
    );
}

/// Storing identical objects once in [`chain_file`], whose [`LINKS`] functions each refer to the next, holds no more
/// than [`CHAIN_BOUND`] beyond what a plain save holds (ISO 32000-2:2020, 7.3.10, 7.10.4).
#[test]
fn deduplicate_chain_is_bounded() {
    beyond_plain_within(
        chain_file(LINKS),
        &optimized(Optimization::Deduplicate),
        CHAIN_BOUND,
    );
}

/// Subsetting the font of [`overlap_file`], each of whose glyphs shown spans all [`REGION`] bytes of one charstring,
/// holds no more than [`OVERLAP_BOUND`] beyond what a plain save holds (ISO 32000-2:2020, 9.9; TN 5176, 5).
#[test]
fn subset_overlapping_charstrings_is_bounded() {
    beyond_plain_within(
        overlap_file(),
        &optimized(Optimization::SubsetFonts),
        OVERLAP_BOUND,
    );
}

/// Save options applying `optimization`.
fn optimized(optimization: Optimization) -> SaveOptions {
    let mut options = SaveOptions::default();
    options.optimizations = vec![optimization];
    options
}

/// Opens `file` with a decoded limit of [`PATH_LIMIT`] and saves it to memory with `options`.
fn limited_save(file: &[u8], options: &SaveOptions) -> Result<(), PdfError> {
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(file.to_vec());
    let mut limits = ResourcePolicyOptions::default();
    limits.decoded_limit = Some(PATH_LIMIT);
    let document = Document::open(
        &Source::from_bytes(&source)?,
        Some(&ResourcePolicy::new(&limits)?),
        &OpenOptions::default(),
    )?;
    drop(document.save(&kept()?, None, options)?);
    Ok(())
}

/// Storing identical objects once in [`chain_file`] of [`SHORT_LINKS`] functions, each referring to the next, fails
/// with [`ErrorCode::LimitExceeded`] under a decoded limit of [`PATH_LIMIT`], which the path of objects it walks
/// passes, where a plain save succeeds (ISO 32000-2:2020, 7.3.10, 7.10.4).
#[test]
fn deduplicate_path_is_limited() {
    let mut options = SaveOptions::default();
    options.optimizations = vec![Optimization::Deduplicate];
    let found = chain_file(SHORT_LINKS)
        .map_err(|error| error.to_string())
        .map(|file| {
            (
                limited_save(&file, &SaveOptions::default()).map_err(|error| error.code()),
                limited_save(&file, &options).map_err(|error| error.code()),
            )
        });
    assert!(
        matches!(found, Ok((Ok(()), Err(ErrorCode::LimitExceeded)))),
        "outcome {found:?}"
    );
}

/// Subsetting the fonts of [`hidden_tree_file`], whose hidden forms each draw the next twice, holds no more than
/// [`TREE_SUBSET_BOUND`] beyond what a plain save holds (ISO 32000-2:2020, 8.10.1, 8.11.3.2, 9.9).
#[test]
fn subset_hidden_trees_is_bounded() {
    beyond_plain_within(
        hidden_tree_file(),
        &optimized(Optimization::SubsetFonts),
        TREE_SUBSET_BOUND,
    );
}

/// Downsampling the images of [`hidden_tree_file`], whose hidden forms each draw the next twice, holds no more than
/// [`TREE_RESOLUTION_BOUND`] beyond what a plain save holds (ISO 32000-2:2020, 8.10.1, 8.11.3.2).
#[test]
fn downsample_hidden_trees_is_bounded() {
    let mut options = SaveOptions::default();
    options.image_resolution = Some(72);
    beyond_plain_within(hidden_tree_file(), &options, TREE_RESOLUTION_BOUND);
}

/// Subsetting the font of [`privates_file`], whose Top DICT names a Private DICT of [`ZEROS`] zeros, then an empty one,
/// holds no more than [`PRIVATES_BOUND`] beyond what a plain save holds (ISO 32000-2:2020, 9.9; TN 5176, 4, 9).
#[test]
fn subset_repeated_private_is_bounded() {
    beyond_plain_within(
        privates_file(),
        &optimized(Optimization::SubsetFonts),
        PRIVATES_BOUND,
    );
}

/// Downsampling the image of [`shear_tree_file`], drawn in as many matrices as its chains have ways down, holds no
/// more than [`SHEAR_BOUND`] beyond what a plain save holds (ISO 32000-2:2020, 8.3.4, 8.9.5.1, 8.10.1).
#[test]
fn downsample_shear_trees_is_bounded() {
    let mut options = SaveOptions::default();
    options.image_resolution = Some(72);
    beyond_plain_within(shear_tree_file(), &options, SHEAR_BOUND);
}

/// Subsetting the font of [`font_grid_file`], whose forms are each drawn under each of its fonts, holds no more than
/// [`GRID_BOUND`] beyond what a plain save holds (ISO 32000-2:2020, 8.10.1, 9.9).
#[test]
fn subset_font_grid_is_bounded() {
    beyond_plain_within(
        font_grid_file(),
        &optimized(Optimization::SubsetFonts),
        GRID_BOUND,
    );
}

/// Putting the [`LINKS`] functions of [`chain_file`], each referring to the next, in object streams holds no more than
/// [`OBJECT_STREAMS_BOUND`] beyond what a plain save holds (ISO 32000-2:2020, 7.5.7, 7.5.8).
#[test]
fn object_streams_chain_is_bounded() {
    beyond_plain_within(
        chain_file(LINKS),
        &optimized(Optimization::ObjectStreams),
        OBJECT_STREAMS_BOUND,
    );
}

/// Turning grey [`shared_images_file`] with its `CalRGB` space the `DefaultRGB` reads no more than with that space named
/// otherwise and the file once more: whether the images its pages share stay in colour, and so whether the default
/// stays, is learnt once for their one dictionary, not again for each page (ISO 32000-2:2020, 8.6.5.6, 10.4.2.2).
#[test]
fn gray_shared_images_are_read_once() {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    let found = shared_images_file("DefaultRGB")
        .and_then(|defaulted| {
            let named = shared_images_file("CS0")?;
            Ok((
                save_reads(&defaulted, None, &options)?,
                save_reads(&named, None, &options)?,
                u64::try_from(named.len())?,
            ))
        })
        .map_err(|error| error.to_string());
    assert!(
        matches!(found, Ok((defaulted, named, length)) if (1..=named.saturating_add(length)).contains(&defaulted)),
        "bytes read {found:?}"
    );
}

/// A file of one page whose resources name [`NEAR_STREAMS`] graphics state parameter dictionaries, each the one member
/// of its own Flate object stream, padded with spaces to 4 KiB short of [`NEAR_LIMIT`] bytes decoded, behind a
/// cross-reference stream (ISO 32000-2:2020, 7.5.7, 7.5.8, 8.4.5).
fn near_limit_file() -> Made<Vec<u8>> {
    let length = usize::try_from(NEAR_LIMIT)?.saturating_sub(0x1000);
    let first = NEAR_STREAMS.saturating_add(4);
    let mut names = String::new();
    let mut streams = Vec::new();
    let mut packed = Vec::new();
    for (index, member) in (4_usize..).take(NEAR_STREAMS).enumerate() {
        let container = first.saturating_add(index);
        write!(names, " /G{index} {member} 0 R")?;
        let head = format!("{member} 0 ");
        let mut text = format!("{head}<< /Type /ExtGState /LW {index} >>").into_bytes();
        text.resize(length, b' ');
        let data = zlib(&text)?;
        streams.push((
            u32::try_from(container)?,
            [
                format!(
                    "<< /Type /ObjStm /N 1 /First {} /Filter /FlateDecode /Length {} >>\nstream\n",
                    head.len(),
                    data.len()
                )
                .as_bytes(),
                &data,
                b"\nendstream",
            ]
            .concat(),
        ));
        packed.push((member, container, 0_u16));
    }
    let mut plain = vec![
        (1_u32, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec()),
        (2, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec()),
        (
            3,
            format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 10 10] /Resources << /ExtGState <<{names} >> >> >>")
                .into_bytes(),
        ),
    ];
    plain.extend(streams);
    cross_referenced(
        plain,
        &packed,
        first.saturating_add(NEAR_STREAMS).saturating_add(1),
    )
}

/// Opens `file` with a decoded limit of `limit` and saves it with `options`, dropping the output: the outcome and the
/// most bytes held allocated at once.
fn limited_peak(
    file: Vec<u8>,
    limit: u64,
    options: &SaveOptions,
) -> (Result<(), ErrorCode>, usize) {
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(file);
    let mut limits = ResourcePolicyOptions::default();
    limits.decoded_limit = Some(limit);
    peak(|| {
        let attempt = || -> Result<(), PdfError> {
            let document = Document::open(
                &Source::from_bytes(&source)?,
                Some(&ResourcePolicy::new(&limits)?),
                &OpenOptions::default(),
            )?;
            drop(document.save(&dropped()?, None, options)?);
            Ok(())
        };
        attempt().map_err(|error| error.code())
    })
}

/// Asserts that saving the file `made` with `options` under a decoded limit of `limit` succeeds holding no more than
/// `bound` bytes at once beyond what a plain save under it holds, both dropping their output.
fn limited_within(made: Made<Vec<u8>>, limit: u64, options: &SaveOptions, bound: usize) {
    let found = made.map_err(|error| error.to_string()).map(|file| {
        (
            limited_peak(file.clone(), limit, &SaveOptions::default()),
            limited_peak(file, limit, options),
        )
    });
    assert!(
        matches!(&found, Ok(((Ok(()), _), (Ok(()), _)))),
        "outcome {found:?}"
    );
    let (plain, optimized) = found.map_or((0, 0), |((_, before), (_, after))| (before, after));
    assert!(
        (1..=plain.saturating_add(bound)).contains(&optimized),
        "peaks {plain} bytes plain, {optimized} optimized"
    );
}

/// Storing identical objects once in [`near_limit_file`], whose [`NEAR_STREAMS`] object streams each decode to just
/// under its decoded limit of [`NEAR_LIMIT`], holds no more than [`NEAR_BOUND`] beyond what a plain save holds
/// (ISO 32000-2:2020, 7.5.7).
#[test]
fn deduplicate_near_limit_is_bounded() {
    limited_within(
        near_limit_file(),
        NEAR_LIMIT,
        &optimized(Optimization::Deduplicate),
        NEAR_BOUND,
    );
}

/// A file of [`MEMBER_PAGES`] pages, each filling in the Separation space its own resources name by one content stream
/// they share, whose pages, then their resources, are members of one Flate object stream, each followed by `pad` pairs
/// of a space and a line feed, behind a cross-reference stream (ISO 32000-2:2020, 7.5.7, 7.5.8, 8.6.6.4).
fn page_members_file(pad: usize) -> Made<Vec<u8>> {
    let content = "/CS0 cs 0.5 scn 10 10 80 80 re f";
    let resources = MEMBER_PAGES.saturating_add(5);
    let mut kids = String::new();
    let mut members = Vec::new();
    for (page, own) in (5..resources).zip(resources..) {
        write!(kids, " {page} 0 R")?;
        members.push((
            page,
            format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources {own} 0 R /Contents 4 0 R >>"),
        ));
    }
    for (index, own) in (resources..).take(MEMBER_PAGES).enumerate() {
        members.push((
            own,
            format!(
                "<< /ColorSpace << /CS0 [/Separation /S{index} /DeviceRGB << /FunctionType 2 /Domain [0 1] /C0 [1 1 1] \
                 /C1 [1 0 0] /N 1 >>] >> >>"
            ),
        ));
    }
    let count = members.len();
    let (mut offsets, mut texts, mut packed) = (String::new(), String::new(), Vec::new());
    for (index, (number, member)) in (0_u16..).zip(members) {
        write!(offsets, "{number} {} ", texts.len())?;
        write!(texts, "{member}{}", " \n".repeat(pad))?;
        packed.push((number, 3, index));
    }
    let data = zlib(format!("{offsets}{texts}").as_bytes())?;
    // The content stream last, before the cross-reference stream.
    cross_referenced(
        vec![
            (1_u32, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec()),
            (
                2,
                format!("<< /Type /Pages /Kids [{kids} ] /Count {MEMBER_PAGES} >>").into_bytes(),
            ),
            (
                3,
                [
                    format!(
                        "<< /Type /ObjStm /N {count} /First {} /Filter /FlateDecode /Length {} >>\nstream\n",
                        offsets.len(),
                        data.len()
                    )
                    .as_bytes(),
                    &data,
                    b"\nendstream",
                ]
                .concat(),
            ),
            (
                4,
                format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).into_bytes(),
            ),
        ],
        &packed,
        resources.saturating_add(MEMBER_PAGES).saturating_add(1),
    )
}

/// Asserts that saving [`page_members_file`] with `options`, its object stream decoding to under and past 1 MiB, reads
/// no more than a plain save does and twice the file: once more to walk the content and once to change it.
fn page_members_reads_within(options: &SaveOptions) {
    let found = [MEMBER_PAD_UNDER, MEMBER_PAD].map(|pad| {
        page_members_file(pad)
            .and_then(|file| {
                Ok((
                    u64::try_from(file.len())?,
                    save_reads(&file, None, &SaveOptions::default())?,
                    save_reads(&file, None, options)?,
                ))
            })
            .map_err(|error| error.to_string())
    });
    assert!(
        found.iter().all(|reads| matches!(
            *reads,
            Ok((length, plain, optimized))
                if (1..=plain.saturating_add(length.saturating_mul(2))).contains(&optimized)
        )),
        "length, bytes read plain and optimized {found:?}"
    );
}

/// Turning grey [`page_members_file`], whose pages and their resources are members of one object stream, reads no more
/// than a plain save does and twice the file (ISO 32000-2:2020, 7.5.7, 10.4.2.2).
#[test]
fn gray_page_members_reads_are_bounded() {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    page_members_reads_within(&options);
}

/// Subsetting the fonts of [`page_members_file`], whose pages and their resources are members of one object stream,
/// reads no more than a plain save does and twice the file (ISO 32000-2:2020, 7.5.7, 9.9).
#[test]
fn subset_page_members_reads_are_bounded() {
    page_members_reads_within(&optimized(Optimization::SubsetFonts));
}

/// Downsampling the images of [`page_members_file`], whose pages and their resources are members of one object stream,
/// reads no more than a plain save does and twice the file (ISO 32000-2:2020, 7.5.7, 8.9.5).
#[test]
fn downsample_page_members_reads_are_bounded() {
    let mut options = SaveOptions::default();
    options.image_resolution = Some(72);
    page_members_reads_within(&options);
}

/// A Flate object stream of `members`, by number, first, then `pad` repeated up to `decoded` bytes decoded
/// (ISO 32000-2:2020, 7.5.7).
fn padded_stream(members: &[(usize, String)], decoded: usize, pad: &[u8]) -> Made<Vec<u8>> {
    let (mut offsets, mut texts) = (String::new(), String::new());
    for member in members {
        write!(offsets, "{} {} ", member.0, texts.len())?;
        writeln!(texts, "{}", member.1)?;
    }
    let mut text = format!("{offsets}{texts}").into_bytes();
    let rest = decoded.saturating_sub(text.len());
    text.extend(pad.iter().cycle().take(rest));
    let data = zlib(&text)?;
    Ok([
        format!(
            "<< /Type /ObjStm /N {} /First {} /Filter /FlateDecode /Length {} >>\nstream\n",
            members.len(),
            offsets.len(),
            data.len()
        )
        .as_bytes(),
        &data,
        b"\nendstream",
    ]
    .concat())
}

/// A file of [`COMPETING_PAGES`] pages, each filling in the Separation space its own resources name by one content
/// stream they share, whose pages are members of one Flate object stream and their resources of another, each its
/// members first, then pairs of a space and a line feed to 9/16 of [`COMPETING_LIMIT`] bytes decoded, behind a
/// cross-reference stream (ISO 32000-2:2020, 7.5.7, 7.5.8, 8.6.6.4).
fn competing_file() -> Made<Vec<u8>> {
    let decoded = usize::try_from(COMPETING_LIMIT)?
        .saturating_mul(9)
        .checked_div(16)
        .ok_or("a size")?;
    let content = "/CS0 cs 0.5 scn 10 10 80 80 re f";
    let resources = COMPETING_PAGES.saturating_add(5);
    let other = resources.saturating_add(COMPETING_PAGES);
    let mut kids = String::new();
    let (mut pages, mut owns) = (Vec::new(), Vec::new());
    for (index, (page, own)) in (5..resources).zip(resources..).enumerate() {
        write!(kids, " {page} 0 R")?;
        pages.push((
            page,
            format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources {own} 0 R /Contents 4 0 R >>"),
        ));
        owns.push((
            own,
            format!(
                "<< /ColorSpace << /CS0 [/Separation /S{index} /DeviceRGB << /FunctionType 2 /Domain [0 1] /C0 [1 1 1] \
                 /C1 [1 0 0] /N 1 >>] >> >>"
            ),
        ));
    }
    let mut packed = Vec::new();
    for (container, members) in [(3, &pages), (other, &owns)] {
        for (index, member) in (0_u16..).zip(members) {
            packed.push((member.0, container, index));
        }
    }
    cross_referenced(
        vec![
            (1_u32, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec()),
            (
                2,
                format!("<< /Type /Pages /Kids [{kids} ] /Count {COMPETING_PAGES} >>").into_bytes(),
            ),
            (3, padded_stream(&pages, decoded, b" \n")?),
            (
                4,
                format!(
                    "<< /Length {} >>\nstream\n{content}\nendstream",
                    content.len()
                )
                .into_bytes(),
            ),
            (
                u32::try_from(other)?,
                padded_stream(&owns, decoded, b" \n")?,
            ),
        ],
        &packed,
        other.saturating_add(2),
    )
}

/// Storing identical objects once in [`competing_file`], whose pages and their resources, read in turn, are members of
/// two object streams each decoding past half its decoded limit, reads no more than a plain save does and twice the
/// file (ISO 32000-2:2020, 7.5.7).
#[test]
fn deduplicate_competing_reads_are_bounded() {
    let found = competing_file()
        .and_then(|file| {
            Ok((
                u64::try_from(file.len())?,
                save_reads(&file, Some(COMPETING_LIMIT), &SaveOptions::default())?,
                save_reads(
                    &file,
                    Some(COMPETING_LIMIT),
                    &optimized(Optimization::Deduplicate),
                )?,
            ))
        })
        .map_err(|error| error.to_string());
    assert!(
        matches!(
            found,
            Ok((length, plain, deduplicated))
                if (1..=plain.saturating_add(length.saturating_mul(2))).contains(&deduplicated)
        ),
        "length, bytes read plain and deduplicated {found:?}"
    );
}

/// Appends the `width` lowest bytes of `value`, highest first.
fn put(out: &mut Vec<u8>, value: usize, width: u32) -> Made<()> {
    for place in (0..width).rev() {
        out.push(u8::try_from(
            value.wrapping_shr(place.saturating_mul(8)) & 0xFF,
        )?);
    }
    Ok(())
}

/// A TrueType program of glyph 0, empty, and boxes 1 and 2, which its (3, 1) subtable maps U+0041 and U+0042 to, and
/// `table` (ISO/IEC 14496-22, 5.2, 5.3.3, 5.3.4).
fn truetype(table: Vec<u8>) -> Made<Vec<u8>> {
    // A contour of the four corners of a box `side` units from the origin, on the curve, each delta a byte or none.
    let glyph = |side: u8| {
        vec![
            0, 1, 0, 0, 0, 0, 0, side, 0, side, 0, 3, 0, 0, 0x31, 0x35, 0x33, 0x15, side, side,
            side, 0, 0, 0,
        ]
    };
    let mut cmap = Vec::new();
    // One (3, 1) subtable of format 4: two segments, the first adding -64, the last 0xFFFF.
    for value in [
        0, 1, 3, 1, 0, 12, 4, 32, 0, 4, 4, 1, 0, 0x42, 0xFFFF, 0, 0x41, 0xFFFF, 0xFFC0, 1, 0, 0,
    ] {
        put(&mut cmap, value, 2)?;
    }
    let mut loca = Vec::new();
    for words in [0, 0, 12, 24] {
        put(&mut loca, words, 2)?;
    }
    // Units per em 1000, short offsets.
    let head = [
        [
            0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0x5F, 0x0F, 0x3C, 0xF5, 0, 0, 0x03, 0xE8,
        ]
        .as_slice(),
        &[0; 34],
    ]
    .concat();
    let tables = [
        (b"cmap", cmap),
        (b"glyf", [glyph(200), glyph(100)].concat()),
        (b"head", head),
        (b"loca", loca),
        (b"maxp", vec![0, 0, 0x50, 0, 0, 3]),
        (b"zpad", table),
    ];
    let mut font = Vec::new();
    // Version 1, then the search fields of six tables.
    for (value, width) in [(0x1_0000, 4), (tables.len(), 2), (64, 2), (2, 2), (32, 2)] {
        put(&mut font, value, width)?;
    }
    let directory = tables.len().saturating_mul(16).saturating_add(12);
    let mut body = Vec::new();
    for (tag, data) in tables {
        font.extend_from_slice(tag);
        for value in [0, directory.saturating_add(body.len()), data.len()] {
            put(&mut font, value, 4)?;
        }
        body.extend(data);
        body.resize(body.len().saturating_add(3) & !3, 0);
    }
    font.extend(body);
    Ok(font)
}

/// A TrueType font, `WinAnsiEncoding`, whose descriptor is object `descriptor`, and that descriptor, naming its
/// program object `program` (ISO 32000-2:2020, 9.6.3, 9.8.1).
fn truetype_objects(descriptor: usize, program: usize) -> [Vec<u8>; 2] {
    [
        format!(
            "<< /Type /Font /Subtype /TrueType /BaseFont /Padded /FirstChar 65 /LastChar 66 /Widths [1000 1000] \
             /Encoding /WinAnsiEncoding /FontDescriptor {descriptor} 0 R >>"
        ),
        format!(
            "<< /Type /FontDescriptor /FontName /Padded /Flags 32 /FontBBox [0 0 1000 1000] /ItalicAngle 0 /Ascent 800 \
             /Descent 0 /CapHeight 800 /StemV 80 /FontFile2 {program} 0 R >>"
        ),
    ]
    .map(String::into_bytes)
}

/// The Flate stream of TrueType `program` (ISO 32000-2:2020, 9.9).
fn program_stream(program: &[u8]) -> Made<Vec<u8>> {
    let data = zlib(program)?;
    Ok([
        format!(
            "<< /Length1 {} /Filter /FlateDecode /Length {} >>\nstream\n",
            program.len(),
            data.len()
        )
        .as_bytes(),
        &data,
        b"\nendstream",
    ]
    .concat())
}

/// A file of one page that fills in RGB, draws a 64 x 64 RGB image 16 pt a side and shows a glyph of a TrueType font,
/// whose resources, font and font descriptor are the first members of a Flate object stream that spaces after them
/// make decode to 4 KiB short of [`PADDED_LIMIT`] bytes, behind a cross-reference stream (ISO 32000-2:2020, 7.5.7,
/// 7.5.8, 8.9.5, 9.6.3).
fn padded_members_file() -> Made<Vec<u8>> {
    let content =
        "1 0 0 rg 0 0 50 50 re f q 16 0 0 16 60 60 cm /Im0 Do Q BT /F1 10 Tf 10 10 Td (A) Tj ET";
    let [font, descriptor] = truetype_objects(7, 8);
    let members = [
        (
            5,
            "<< /Font << /F1 6 0 R >> /XObject << /Im0 9 0 R >> >>".to_owned(),
        ),
        (6, String::from_utf8(font)?),
        (7, String::from_utf8(descriptor)?),
    ];
    let decoded = usize::try_from(PADDED_LIMIT)?.saturating_sub(0x1000);
    cross_referenced(
        vec![
            (1, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec()),
            (2, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec()),
            (
                3,
                b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources 5 0 R /Contents 4 0 R >>".to_vec(),
            ),
            (
                4,
                format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).into_bytes(),
            ),
            (8, program_stream(&truetype(Vec::new())?)?),
            (
                9,
                [
                    b"<< /Type /XObject /Subtype /Image /Width 64 /Height 64 /ColorSpace /DeviceRGB /BitsPerComponent 8 \
                      /Length 12288 >>\nstream\n"
                        .as_slice(),
                    &[0x80; 0x3000],
                    b"\nendstream",
                ]
                .concat(),
            ),
            (10, padded_stream(&members, decoded, b" ")?),
        ],
        &[(5, 10, 0), (6, 10, 1), (7, 10, 2)],
        12,
    )
}

/// Turning grey [`padded_members_file`], whose object stream decodes past its members to near its decoded limit, holds
/// no more than [`PADDED_BOUND`] beyond what a plain save holds (ISO 32000-2:2020, 7.5.7, 10.4.2.2).
#[test]
fn gray_padded_members_are_bounded() {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    limited_within(padded_members_file(), PADDED_LIMIT, &options, PADDED_BOUND);
}

/// Subsetting the font of [`padded_members_file`], whose object stream decodes past its members to near its decoded
/// limit, holds no more than [`PADDED_BOUND`] beyond what a plain save holds (ISO 32000-2:2020, 7.5.7, 9.9).
#[test]
fn subset_padded_members_are_bounded() {
    limited_within(
        padded_members_file(),
        PADDED_LIMIT,
        &optimized(Optimization::SubsetFonts),
        PADDED_BOUND,
    );
}

/// Downsampling the image of [`padded_members_file`], whose object stream decodes past its members to near its decoded
/// limit, holds no more than [`PADDED_BOUND`] beyond what a plain save holds (ISO 32000-2:2020, 7.5.7, 8.9.5).
#[test]
fn downsample_padded_members_are_bounded() {
    let mut options = SaveOptions::default();
    options.image_resolution = Some(72);
    limited_within(padded_members_file(), PADDED_LIMIT, &options, PADDED_BOUND);
}

/// A file of one page showing a glyph of a TrueType font whose program, with a table of zeros, decodes to under
/// [`FONT_LIMIT`] bytes by less than 4 KiB (ISO 32000-2:2020, 9.6.3, 9.9).
fn padded_font_file() -> Made<Vec<u8>> {
    table_font_file(vec![0; usize::try_from(FONT_LIMIT)?.saturating_sub(0x1000)])
}

/// A file of one page showing a glyph of a TrueType font whose program holds `table` (ISO 32000-2:2020, 9.6.3, 9.9).
fn table_font_file(table: Vec<u8>) -> Made<Vec<u8>> {
    let content = "BT /F1 10 Tf 10 10 Td (A) Tj ET";
    let [font, descriptor] = truetype_objects(6, 7);
    let program = truetype(table)?;
    assembled(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>"
            .to_vec(),
        font,
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).into_bytes(),
        descriptor,
        program_stream(&program)?,
    ])
}

/// Subsetting the font of [`padded_font_file`], whose program decodes to just under its decoded limit of
/// [`FONT_LIMIT`], holds no more than [`FONT_BOUND`] beyond what a plain save holds (ISO 32000-2:2020, 9.9).
#[test]
fn subset_font_near_limit_is_bounded() {
    limited_within(
        padded_font_file(),
        FONT_LIMIT,
        &optimized(Optimization::SubsetFonts),
        FONT_BOUND,
    );
}

/// A file of one page showing a glyph of a TrueType font whose program, with a table of noise Flate can't shorten,
/// decodes to under half [`FONT_LIMIT`] bytes by less than 16 KiB: the program and its subset fit the limit
/// (ISO 32000-2:2020, 9.6.3, 9.9; RFC 1951).
fn noise_font_file() -> Made<Vec<u8>> {
    let half = usize::try_from(FONT_LIMIT)?
        .checked_div(2)
        .ok_or("a size")?;
    let mut state = 0x2545_F491_u32;
    // Xorshift (G. Marsaglia, 2003), its highest byte.
    let noise = iter::repeat_with(|| {
        state ^= state.wrapping_shl(13);
        state ^= state.wrapping_shr(17);
        state ^= state.wrapping_shl(5);
        u8::try_from(state.wrapping_shr(24)).unwrap_or_default()
    })
    .take(half.saturating_sub(0x4000))
    .collect();
    table_font_file(noise)
}

/// Subsetting the font of [`noise_font_file`], whose program and its subset of noise together fit its decoded limit
/// of [`FONT_LIMIT`], holds no more than [`NOISE_BOUND`] beyond what a plain save holds (ISO 32000-2:2020, 9.9;
/// RFC 1951).
#[test]
fn subset_incompressible_font_is_bounded() {
    limited_within(
        noise_font_file(),
        FONT_LIMIT,
        &optimized(Optimization::SubsetFonts),
        NOISE_BOUND,
    );
}

/// A file of one page drawing across its 72 pt an RGB image of [`FLAT`] x [`FLAT`] zeros of 8 bits, deflated:
/// 2,048 samples per inch (ISO 32000-2:2020, 8.9.5).
fn flat_image_file() -> Made<Vec<u8>> {
    let content = "q 72 0 0 72 0 0 cm /Im0 Do Q";
    let data = zlib(&vec![0; FLAT.saturating_mul(FLAT).saturating_mul(3)])?;
    assembled(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 72 72] /Resources << /XObject << /Im0 5 0 R >> >> /Contents 4 0 R >>"
            .to_vec(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).into_bytes(),
        [
            format!(
                "<< /Type /XObject /Subtype /Image /Width {FLAT} /Height {FLAT} /ColorSpace /DeviceRGB \
                 /BitsPerComponent 8 /Filter /FlateDecode /Length {} >>\nstream\n",
                data.len()
            )
            .as_bytes(),
            &data,
            b"\nendstream",
        ]
        .concat(),
    ])
}

/// Asserts that turning grey [`flat_image_file`], downsampled to `resolution` where given, reads at most twice the
/// bytes a plain save reads: its image is decoded once, not again for each coding tried.
fn gray_image_reads_within(resolution: Option<u32>) {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    options.image_resolution = resolution;
    let found = flat_image_file()
        .and_then(|file| {
            Ok((
                save_reads(&file, None, &SaveOptions::default())?,
                save_reads(&file, None, &options)?,
            ))
        })
        .map_err(|error| error.to_string());
    assert!(
        matches!(found, Ok((plain, grey)) if (1..=plain.saturating_mul(2)).contains(&grey)),
        "bytes read plain and grey {found:?}"
    );
}

/// Turning grey [`flat_image_file`] reads at most twice the bytes a plain save reads (ISO 32000-2:2020, 8.9.5,
/// 10.4.2.2).
#[test]
fn gray_image_reads_are_bounded() {
    gray_image_reads_within(None);
}

/// Turning grey [`flat_image_file`] and downsampling it to 72 samples per inch reads at most twice the bytes a plain
/// save reads (ISO 32000-2:2020, 8.9.5, 10.4.2.2).
#[test]
fn gray_resized_image_reads_are_bounded() {
    gray_image_reads_within(Some(72));
}

/// A file of one page of [`ANNOTATIONS`] square annotations sharing one red appearance, the page and its annotations
/// members of [`ANNOTATION_STREAMS`] Flate object streams in turn, behind a cross-reference stream (ISO 32000-2:2020,
/// 7.5.7, 7.5.8, 12.5.5).
fn annotated_file() -> Made<Vec<u8>> {
    let containers = ANNOTATIONS.saturating_add(6);
    let mut annots = String::new();
    let mut annotations = Vec::new();
    for (left, number) in (0_usize..).zip(6..containers) {
        write!(annots, " {number} 0 R")?;
        annotations.push((
            number,
            format!(
                "<< /Type /Annot /Subtype /Square /Rect [{left} 0 {} 1] /AP << /N 5 0 R >> >>",
                left.saturating_add(1)
            ),
        ));
    }
    let page = format!(
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 300] /Contents 4 0 R /Annots [{annots} ] >>"
    );
    // Each stream's members, offsets and texts.
    let mut streams = vec![(0_u16, String::new(), String::new()); ANNOTATION_STREAMS];
    let mut packed = Vec::new();
    for (index, (number, member)) in iter::once((3, page)).chain(annotations).enumerate() {
        let at = index.checked_rem(ANNOTATION_STREAMS).ok_or("a stream")?;
        let stream = streams.get_mut(at).ok_or("a stream")?;
        write!(stream.1, "{number} {} ", stream.2.len())?;
        writeln!(stream.2, "{member}")?;
        packed.push((number, containers.saturating_add(at), stream.0));
        stream.0 = stream.0.saturating_add(1);
    }
    let content = "0 0 1 rg 10 10 80 80 re f";
    let form = "1 0 0 rg 0 0 1 1 re f";
    let mut plain = vec![
        (1_u32, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec()),
        (2, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec()),
        (
            4,
            format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).into_bytes(),
        ),
        (
            5,
            format!(
                "<< /Type /XObject /Subtype /Form /BBox [0 0 1 1] /Length {} >>\nstream\n{form}\nendstream",
                form.len()
            )
            .into_bytes(),
        ),
    ];
    for (number, (count, offsets, texts)) in (containers..).zip(streams) {
        let data = zlib(format!("{offsets}{texts}").as_bytes())?;
        plain.push((
            u32::try_from(number)?,
            [
                format!(
                    "<< /Type /ObjStm /N {count} /First {} /Filter /FlateDecode /Length {} >>\nstream\n",
                    offsets.len(),
                    data.len()
                )
                .as_bytes(),
                &data,
                b"\nendstream",
            ]
            .concat(),
        ));
    }
    cross_referenced(
        plain,
        &packed,
        containers
            .saturating_add(ANNOTATION_STREAMS)
            .saturating_add(1),
    )
}

/// The first part of `document` split into parts of a page.
fn first_part(document: &Document) -> Made<Document> {
    let mut options = SplitOptions::default();
    options.by = SplitBy::Pages;
    options.count = 1;
    Ok(document.split(&options)?.next()?.ok_or("a part")?)
}

/// Asserts that saving with `options` the part of a page split from [`annotated_file`] reads at most twice the bytes a
/// plain save of it reads: each object stream is decoded once, not again for each member read.
fn part_reads_within(options: &SaveOptions) {
    let found = annotated_file()
        .and_then(|file| {
            Ok((
                reads_of(&file, None, &SaveOptions::default(), first_part)?,
                reads_of(&file, None, options, first_part)?,
            ))
        })
        .map_err(|error| error.to_string());
    assert!(
        matches!(found, Ok((plain, optimized)) if (1..=plain.saturating_mul(2)).contains(&optimized)),
        "bytes read plain and optimized {found:?}"
    );
}

/// Turning grey the part of a page split from [`annotated_file`] reads at most twice the bytes a plain save of it reads
/// (ISO 32000-2:2020, 7.5.7, 10.4.2.2).
#[test]
fn gray_part_reads_are_bounded() {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    part_reads_within(&options);
}

/// Subsetting the fonts of the part of a page split from [`annotated_file`] reads at most twice the bytes a plain save
/// of it reads (ISO 32000-2:2020, 7.5.7, 9.9).
#[test]
fn subset_part_reads_are_bounded() {
    part_reads_within(&optimized(Optimization::SubsetFonts));
}

/// Downsampling the images of the part of a page split from [`annotated_file`] reads at most twice the bytes a plain
/// save of it reads (ISO 32000-2:2020, 7.5.7, 8.9.5).
#[test]
fn downsample_part_reads_are_bounded() {
    let mut options = SaveOptions::default();
    options.image_resolution = Some(72);
    part_reads_within(&options);
}

/// A file of one page whose Resources, then indirect Contents array of [`KEPT_REFERENCES`] references to one content
/// stream, follow its catalog, page tree, page and [`KEPT_PAD`] spaces in one Flate object stream, behind a
/// cross-reference stream (ISO 32000-2:2020, 7.5.7, 7.5.8, 7.8.2).
fn kept_contents_file() -> Made<Vec<u8>> {
    let content = "0 0 1 rg 1 1 2 2 re f";
    let members = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources 4 0 R /Contents 5 0 R >>"
            .to_owned(),
        "<< /ExtGState << >> >>".to_owned(),
        format!("[{} ]", " 7 0 R".repeat(KEPT_REFERENCES)),
    ];
    let (mut offsets, mut texts, mut packed) = (String::new(), String::new(), Vec::new());
    for (index, (number, member)) in (0_u16..).zip((1_usize..).zip(&members)) {
        if number == 4 {
            texts.push_str(&" ".repeat(KEPT_PAD));
        }
        write!(offsets, "{number} {} ", texts.len())?;
        writeln!(texts, "{member}")?;
        packed.push((number, 6, index));
    }
    let text = format!("{offsets}{texts}");
    if u64::try_from(text.len())? >= KEPT_LIMIT {
        return Err("an object stream past the limit".into());
    }
    let data = zlib(text.as_bytes())?;
    cross_referenced(
        vec![
            (
                6,
                [
                    format!(
                        "<< /Type /ObjStm /N {} /First {} /Filter /FlateDecode /Length {} >>\nstream\n",
                        members.len(),
                        offsets.len(),
                        data.len()
                    )
                    .as_bytes(),
                    &data,
                    b"\nendstream",
                ]
                .concat(),
            ),
            (
                7,
                format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).into_bytes(),
            ),
        ],
        &packed,
        9,
    )
}

/// Turning grey [`kept_contents_file`] under [`KEPT_LIMIT`], whose page's Contents array is read while its object
/// stream is kept decoded, holds no more than [`KEPT_BOUND`] (ISO 32000-2:2020, 7.5.7, 7.8.2, 10.4.2.2).
#[test]
fn gray_kept_contents_is_bounded() {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    let found = kept_contents_file()
        .map_err(|error| error.to_string())
        .map(|file| limited_peak(file, KEPT_LIMIT, &options));
    assert!(matches!(&found, Ok((Ok(()), _))), "outcome {found:?}");
    let top = found.map_or(0, |(_, bytes)| bytes);
    assert!((1..=KEPT_BOUND).contains(&top), "peak {top} bytes");
}
