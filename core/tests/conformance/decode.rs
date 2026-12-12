//! Reads the PNG and the JPEG files a render writes, and the zlib streams a save writes, sharing no code with the
//! library.
//!
//! Only what the writers make, so that a change to them fails here: PNG (W3C, third edition) of 8-bit grey or RGB
//! without alpha, zlib data of any block type (RFC 1950; RFC 1951, 3.2.3); baseline JPEG (ITU-T T.81) of 1x1 sampling
//! without restarts, read by its DC terms alone, which are each block's mean (A.3.3): right where a block is flat.

#[path = "inflate.rs"]
mod inflate;

use alloc::collections::BTreeMap;

use inflate::{Code, Fault, number};

/// The CRC-32 polynomial, reversed (PNG, 5.5).
const CRC: u32 = 0xEDB8_8320;

/// Most bytes a stream or an image here may decode to.
const MOST: usize = 0x1000_0000;

/// The first bytes of a PNG file (PNG, 5.2).
const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1A\n";

/// One component of a JPEG frame and its DC terms.
struct Component {
    /// The AC table's identifier.
    ac_table: u8,
    /// The DC table's identifier.
    dc_table: u8,
    /// The component's identifier.
    id: u8,
    /// Its blocks' DC terms, dequantised, a row after another.
    levels: Vec<i64>,
    /// The quantisation table's identifier.
    quantiser: u8,
}

/// A JPEG scan's entropy-coded data.
struct Entropy<'data> {
    /// The index of the next byte.
    at: usize,
    /// The byte being read.
    byte: u8,
    /// The file from the scan's data on.
    data: &'data [u8],
    /// Bits of `byte` not yet read.
    left: u32,
}

impl Entropy<'_> {
    /// The next bit, past stuffed bytes (ITU-T T.81, F.2.2.5).
    ///
    /// # Errors
    ///
    /// When the data ends or holds a marker.
    fn bit(&mut self) -> Result<usize, Fault> {
        if self.left == 0 {
            self.byte = self.take()?;
            if self.byte == 0xFF && self.take()? != 0 {
                return Err("a marker within the scan's data");
            }
            self.left = 8;
        }
        self.left = self.left.saturating_sub(1);
        Ok(usize::from(self.byte.wrapping_shr(self.left) & 1))
    }

    /// Passes the padding of ones and the marker `code` (ITU-T T.81, B.1.1.5, F.1.2.3).
    ///
    /// # Errors
    ///
    /// When the padding is not ones or the marker `code` does not follow.
    fn marker(&mut self, code: u8) -> Result<(), Fault> {
        while self.left > 0 {
            if self.bit()? != 1 {
                return Err("padding other than ones");
            }
        }
        if self.take()? != 0xFF || self.take()? != code {
            return Err("a marker missing after the scan's data");
        }
        Ok(())
    }

    /// The next signed number of `size` bits (ITU-T T.81, F.2.2.1).
    ///
    /// # Errors
    ///
    /// When the data ends or holds a marker.
    fn number(&mut self, size: u32) -> Result<i64, Fault> {
        let mut value = 0_i64;
        for _ in 0..size {
            let bit = i64::try_from(self.bit()?).map_err(|_error| "a bit")?;
            value = value.saturating_mul(2).saturating_add(bit);
        }
        let range = 1_i64.wrapping_shl(size);
        Ok(if size > 0 && value.saturating_mul(2) < range {
            value.saturating_sub(range).saturating_add(1)
        } else {
            value
        })
    }

    /// The next byte.
    ///
    /// # Errors
    ///
    /// When the data ends.
    fn take(&mut self) -> Result<u8, Fault> {
        let byte = *self.data.get(self.at).ok_or("the scan's data ends early")?;
        self.at = self.at.saturating_add(1);
        Ok(byte)
    }
}

/// A JPEG file's segments before its scan's data.
#[derive(Default)]
struct Header {
    /// The components.
    components: Vec<Component>,
    /// The height.
    height: usize,
    /// Each table's DC quantiser.
    quantisers: BTreeMap<u8, i64>,
    /// The Huffman codes, by class and identifier.
    tables: BTreeMap<u8, Code>,
    /// The width.
    width: usize,
}

impl Header {
    /// Takes a SOF0 segment (ITU-T T.81, B.2.2).
    ///
    /// # Errors
    ///
    /// For a frame not of 8-bit samples in 1 or 3 components sampled 1x1, or a second frame.
    fn frame(&mut self, body: &[u8]) -> Result<(), Fault> {
        let Some((&[8, tall_high, tall_low, wide_high, wide_low, count], specs)) =
            body.split_first_chunk()
        else {
            return Err("a frame without 8-bit samples");
        };
        self.height = number(&[tall_high, tall_low]);
        self.width = number(&[wide_high, wide_low]);
        let (triples, spare) = specs.as_chunks::<3>();
        if !matches!(count, 1 | 3)
            || triples.len() != usize::from(count)
            || !spare.is_empty()
            || !self.components.is_empty()
        {
            return Err("a frame without 1 or 3 components");
        }
        for &[id, factors, quantiser] in triples {
            if factors != 0x11 {
                return Err("sampling other than 1x1");
            }
            self.components.push(Component {
                ac_table: 0,
                dc_table: 0,
                id,
                levels: Vec::new(),
                quantiser,
            });
        }
        Ok(())
    }

    /// Takes the Huffman tables of a DHT segment (ITU-T T.81, B.2.4.2).
    ///
    /// # Errors
    ///
    /// For a short segment, a table baseline JPEG lacks or a code with too many codes.
    fn huffman(&mut self, body: &[u8]) -> Result<(), Fault> {
        let mut rest = body;
        while let Some((&key, after)) = rest.split_first() {
            if !matches!(key, 0 | 1 | 0x10 | 0x11) {
                return Err("a table baseline JPEG lacks");
            }
            let (lengths, values) = after.split_first_chunk::<16>().ok_or("a short DHT")?;
            let counts: Vec<usize> = lengths.iter().map(|&count| usize::from(count)).collect();
            let total = counts
                .iter()
                .fold(0_usize, |sum, &count| sum.saturating_add(count));
            let (symbols, left) = values.split_at_checked(total).ok_or("a short DHT")?;
            let code = Code::checked(
                counts,
                symbols.iter().map(|&value| u16::from(value)).collect(),
            )?;
            drop(self.tables.insert(key, code));
            rest = left;
        }
        Ok(())
    }

    /// Takes the DC quantisers of a DQT segment (ITU-T T.81, B.2.4.1).
    ///
    /// # Errors
    ///
    /// For a short segment or a table baseline JPEG lacks.
    fn quantise(&mut self, body: &[u8]) -> Result<(), Fault> {
        let mut rest = body;
        while let Some((&key, after)) = rest.split_first() {
            let (table, left) = after.split_first_chunk::<64>().ok_or("a short DQT")?;
            if key > 3 || table.contains(&0) {
                return Err("a quantisation table baseline JPEG lacks");
            }
            let first = table.first().copied().unwrap_or(0);
            let _previous: Option<i64> = self.quantisers.insert(key, i64::from(first));
            rest = left;
        }
        Ok(())
    }

    /// Takes the one interleaved scan's segment (ITU-T T.81, B.2.3).
    ///
    /// # Errors
    ///
    /// For a short segment, or a scan not of every component of the frame in its order.
    fn scan(&mut self, body: &[u8]) -> Result<(), Fault> {
        let (&count, specs) = body.split_first().ok_or("a short SOS")?;
        let (pairs, tail) = specs
            .split_at_checked(usize::from(count).saturating_mul(2))
            .ok_or("a short SOS")?;
        if usize::from(count) != self.components.len() || tail != [0, 63, 0] {
            return Err("not one baseline scan of every component");
        }
        for (component, &[id, selected]) in self.components.iter_mut().zip(pairs.as_chunks::<2>().0)
        {
            if component.id != id {
                return Err("a scan out of the frame's order");
            }
            component.dc_table = selected.wrapping_shr(4);
            component.ac_table = 0x10 | (selected & 15);
        }
        Ok(())
    }
}

/// A decoded file.
pub(crate) struct Image {
    /// 1 for grey, 3 for RGB.
    pub channels: usize,
    /// The height.
    pub height: usize,
    /// Whether the file is a JPEG.
    pub jpeg: bool,
    /// Every sample, interleaved, a row after another.
    pub samples: Vec<u8>,
    /// The width.
    pub width: usize,
}

impl Image {
    /// The samples of the pixel at `column` and `row`, if the image has one.
    pub(crate) fn pixel(&self, column: usize, row: usize) -> Option<&[u8]> {
        if column >= self.width || row >= self.height {
            return None;
        }
        let start = row
            .checked_mul(self.width)?
            .checked_add(column)?
            .checked_mul(self.channels)?;
        self.samples.get(start..start.checked_add(self.channels)?)
    }

    /// The file `bytes`: a PNG or a baseline JPEG.
    ///
    /// # Errors
    ///
    /// When `bytes` are neither a PNG nor a baseline JPEG this module reads.
    pub(crate) fn read(bytes: &[u8]) -> Result<Self, Fault> {
        match (
            bytes.strip_prefix(SIGNATURE),
            bytes.strip_prefix(&[0xFF, 0xD8]),
        ) {
            (Some(chunks), _) => png(chunks),
            (None, Some(segments)) => jpeg(segments),
            (None, None) => Err("neither PNG nor JPEG"),
        }
    }
}

/// How many blocks cover `size` samples (ITU-T T.81, A.2.4).
///
/// # Errors
///
/// When `size` is 0.
fn across(size: usize) -> Result<usize, Fault> {
    Some(size.div_ceil(8))
        .filter(|&count| count > 0)
        .ok_or("no samples")
}

/// A block's DC difference; its AC symbols are passed.
///
/// # Errors
///
/// For a symbol the codes or baseline JPEG lack, a block of over 64 coefficients, or data that ends or holds a marker.
fn block(entropy: &mut Entropy<'_>, direct: &Code, others: &Code) -> Result<i64, Fault> {
    let category = direct.read(|| entropy.bit())?;
    if category > 11 {
        return Err("a DC category baseline JPEG lacks");
    }
    let change = entropy.number(u32::from(category))?;
    let mut index = 1_u32;
    while index < 64 {
        let symbol = others.read(|| entropy.bit())?;
        let (run, size) = (symbol.wrapping_shr(4), symbol & 15);
        if symbol == 0 {
            break;
        }
        if size > 10 || size == 0 && run != 15 {
            return Err("an AC symbol baseline JPEG lacks");
        }
        index = index.saturating_add(u32::from(run)).saturating_add(1);
        if index > 64 {
            return Err("a block of over 64 coefficients");
        }
        let _: i64 = entropy.number(u32::from(size))?;
    }
    Ok(change)
}

/// The CRC-32 of `kind` and `body` (PNG, 5.5).
fn crc(kind: &[u8], body: &[u8]) -> u32 {
    let mut value = u32::MAX;
    for &byte in kind.iter().chain(body) {
        value ^= u32::from(byte);
        for _ in 0_u8..8 {
            let low = value & 1;
            value = value.wrapping_shr(1) ^ if low == 1 { CRC } else { 0 };
        }
    }
    !value
}

/// The zlib stream `data`, decoded and checked (RFC 1950, 2.2; RFC 1951, 3.2.3).
///
/// # Errors
///
/// When `data` is not one zlib stream, decoding to at most 256 MiB and checked.
pub(crate) fn inflate(data: &[u8]) -> Result<Vec<u8>, Fault> {
    let mut left = MOST;
    let (out, after) = inflate::inflate(data, &mut left)?;
    if after.is_empty() {
        Ok(out)
    } else {
        Err("data after the Adler-32")
    }
}

/// The baseline JPEG of `segments`, those after SOI (ITU-T T.81, B.2).
///
/// # Errors
///
/// When `segments` are not a baseline JPEG this module reads.
fn jpeg(segments: &[u8]) -> Result<Image, Fault> {
    let mut header = Header::default();
    let mut rest = segments;
    loop {
        let (&[lead, marker, high, low], after) = rest.split_first_chunk().ok_or("no scan")?;
        let length = number(&[high, low])
            .checked_sub(2)
            .ok_or("a short segment")?;
        let (body, next) = after.split_at_checked(length).ok_or("a short segment")?;
        if lead != 0xFF {
            return Err("no marker where one is due");
        }
        match marker {
            0xC0 => header.frame(body)?,
            0xC4 => header.huffman(body)?,
            0xDA => {
                header.scan(body)?;
                return pixels(&scanned(header, next)?);
            }
            0xDB => header.quantise(body)?,
            0xE0..=0xEF | 0xFE => {}
            _ => return Err("not baseline JPEG"),
        }
        rest = next;
    }
}

/// The Paeth predictor (PNG, 9.4).
fn paeth(left: u8, over: u8, corner: u8) -> u8 {
    let to_left = over.abs_diff(corner);
    let to_over = left.abs_diff(corner);
    let to_corner = u16::from(left)
        .saturating_add(u16::from(over))
        .abs_diff(u16::from(corner).saturating_mul(2));
    if to_left <= to_over && u16::from(to_left) <= to_corner {
        left
    } else if u16::from(to_over) <= to_corner {
        over
    } else {
        corner
    }
}

/// The image of each block's mean, in RGB by ITU-T T.871, 7.
///
/// # Errors
///
/// When the width is 0 or a block's level is missing.
fn pixels(header: &Header) -> Result<Image, Fault> {
    let columns = across(header.width)?;
    let mut samples = Vec::new();
    for row in 0..header.height {
        for column in 0..header.width {
            let at = row
                .wrapping_shr(3)
                .saturating_mul(columns)
                .saturating_add(column.wrapping_shr(3));
            let mut mean = [0_i64; 3];
            for (component, value) in header.components.iter().zip(&mut mean) {
                *value = *component.levels.get(at).ok_or("a pixel outside")?;
            }
            // In eighths: the DC term, less the level shift of 128.
            let [luma, blue, red] = mean;
            let base = luma.saturating_add(1024).saturating_mul(0x1_0000);
            let shifted: [i64; 3] = if header.components.len() == 1 {
                [base; 3]
            } else {
                [
                    base.saturating_add(red.saturating_mul(91_881)),
                    base.saturating_sub(blue.saturating_mul(22_554))
                        .saturating_sub(red.saturating_mul(46_802)),
                    base.saturating_add(blue.saturating_mul(0x1_C5A2)),
                ]
            };
            for value in shifted.iter().take(header.components.len()) {
                let rounded = value
                    .saturating_add(0x4_0000)
                    .wrapping_shr(19)
                    .clamp(0, 255);
                samples.push(u8::try_from(rounded).map_err(|_error| "a sample")?);
            }
        }
    }
    Ok(Image {
        channels: header.components.len(),
        height: header.height,
        jpeg: true,
        samples,
        width: header.width,
    })
}

/// The PNG of `chunks`: IHDR first, IEND last, no transparency (PNG, 5.6, 11.2.1).
///
/// # Errors
///
/// When `chunks` are not a PNG this module reads.
fn png(chunks: &[u8]) -> Result<Image, Fault> {
    let mut rest = chunks;
    let mut header = None;
    let mut data = Vec::new();
    let mut after_data = false;
    loop {
        let (length, after) = rest.split_first_chunk::<4>().ok_or("no IEND")?;
        let (kind, tail) = after.split_first_chunk::<4>().ok_or("a short chunk")?;
        let (body, end) = tail
            .split_at_checked(number(length))
            .ok_or("a short chunk")?;
        let (sum, next) = end.split_first_chunk::<4>().ok_or("a chunk without CRC")?;
        if usize::try_from(crc(kind, body)).ok() != Some(number(sum)) {
            return Err("a wrong CRC");
        }
        match kind {
            b"IHDR" if header.is_none() => header = Some(body),
            _ if header.is_none() => return Err("IHDR is not first"),
            b"IDAT" if !after_data => data.extend_from_slice(body),
            b"IEND" if next.is_empty() && body.is_empty() => break,
            b"tRNS" | b"acTL" => return Err("transparency or animation"),
            &[first, ..] if first.is_ascii_lowercase() => after_data = !data.is_empty(),
            _ => return Err("a chunk out of place"),
        }
        rest = next;
    }
    let Some(
        &[
            wide0,
            wide1,
            wide2,
            wide3,
            tall0,
            tall1,
            tall2,
            tall3,
            8,
            colour,
            0,
            0,
            0,
        ],
    ) = header
    else {
        return Err("not 8 bits without interlace");
    };
    let channels = match colour {
        0 => 1,
        2 => 3,
        _ => return Err("not opaque grey or RGB"),
    };
    let width = number(&[wide0, wide1, wide2, wide3]);
    let height = number(&[tall0, tall1, tall2, tall3]);
    if width == 0 || height == 0 {
        return Err("no pixels");
    }
    let samples = unfilter(&inflate(&data)?, width, height, channels)?;
    Ok(Image {
        channels,
        height,
        jpeg: false,
        samples,
        width,
    })
}

/// `header` with every block's DC term, read from the scan's `data` up to EOI (ITU-T T.81, F.2.2).
///
/// # Errors
///
/// When there are no or too many blocks, a table or quantiser is missing, the data does not decode, or bytes follow EOI.
fn scanned(mut header: Header, data: &[u8]) -> Result<Header, Fault> {
    let total = across(header.width)?
        .checked_mul(across(header.height)?)
        .filter(|&count| count <= MOST)
        .ok_or("too many blocks")?;
    let mut entropy = Entropy {
        at: 0,
        byte: 0,
        data,
        left: 0,
    };
    for component in &mut header.components {
        component.levels = vec![0; total];
    }
    let mut predicted = [0_i64; 3];
    for mcu in 0..total {
        for (component, previous) in header.components.iter_mut().zip(&mut predicted) {
            let direct = header
                .tables
                .get(&component.dc_table)
                .ok_or("no DC table")?;
            let others = header
                .tables
                .get(&component.ac_table)
                .ok_or("no AC table")?;
            let step = *header
                .quantisers
                .get(&component.quantiser)
                .ok_or("no quantiser")?;
            let change = block(&mut entropy, direct, others)?;
            *previous = previous.saturating_add(change);
            *component.levels.get_mut(mcu).ok_or("a block outside")? =
                previous.saturating_mul(step);
        }
    }
    entropy.marker(0xD9)?;
    if entropy.at != data.len() {
        return Err("bytes after EOI");
    }
    Ok(header)
}

/// The samples of the filtered rows `raw` (PNG, 9.2).
///
/// # Errors
///
/// When `raw` is not `height` rows of `width` pixels, or a row names an unknown filter.
fn unfilter(raw: &[u8], width: usize, height: usize, channels: usize) -> Result<Vec<u8>, Fault> {
    let stride = width.checked_mul(channels).ok_or("too wide")?;
    let line = stride.checked_add(1).ok_or("too wide")?;
    if line.checked_mul(height) != Some(raw.len()) {
        return Err("rows of another size");
    }
    let mut samples = Vec::new();
    let mut above = vec![0_u8; stride];
    for packed in raw.chunks_exact(line) {
        let (&filter, filtered) = packed.split_first().ok_or("a short row")?;
        let mut row: Vec<u8> = Vec::with_capacity(stride);
        for (&value, (&over, at)) in filtered.iter().zip(above.iter().zip(0_usize..)) {
            let before = at.checked_sub(channels);
            let left = before
                .and_then(|index| row.get(index))
                .copied()
                .unwrap_or(0);
            let corner = before
                .and_then(|index| above.get(index))
                .copied()
                .unwrap_or(0);
            let predicted = match filter {
                0 => 0,
                1 => left,
                2 => over,
                3 => left.midpoint(over),
                4 => paeth(left, over, corner),
                _ => return Err("an unknown filter"),
            };
            row.push(value.wrapping_add(predicted));
        }
        samples.extend_from_slice(&row);
        above = row;
    }
    Ok(samples)
}
