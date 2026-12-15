//! Markers: the reader of a JPEG's segments, and what its headers set (ITU-T T.81, B.1, B.2).

use alloc::rc::Rc;

use crate::dct::entropy::{Coding, Part, Scan, Table};
use crate::dct::{ALL, BLOCK, Component, Frame, Open, ZIGZAG, coefficients};
use crate::pull::{Buffered, Pull, filled, number};
use crate::{ErrorCode, PdfError};

/// The most scans of one image.
const SCANS: usize = 64;

/// Bytes skipped at a time.
const STEP: usize = 4096;

/// The most symbols of one code (B.2.4.2).
const SYMBOLS: usize = 256;

/// The most code tables of one image: each costs far more than its bytes to set up.
const TABLES: u32 = 512;

/// What the markers have set so far (B.2).
pub(super) struct Header {
    /// The codes for AC, by number.
    pub ac: [Option<Rc<Table>>; 4],
    /// The Adobe marker's transform.
    pub adobe: Option<u8>,
    /// The error past a cap of its own.
    pub capped: ErrorCode,
    /// The frame's components.
    pub components: Vec<Component>,
    /// The codes for DC, by number.
    pub dc: [Option<Rc<Table>>; 4],
    /// The frame.
    pub frame: Option<Frame>,
    /// The restart interval.
    pub interval: u32,
    /// The operation errors name.
    pub operation: &'static str,
    /// Whether the frame is progressive.
    pub progressive: bool,
    /// The quantisers, by number.
    pub quant: [Option<[u16; 64]>; 4],
    /// The code tables set up.
    pub tables: u32,
}

impl Header {
    /// Allocates each component's buffers, once they `fits`; returns their bytes.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] when memory runs out, and what `fits` fails with: [`ErrorCode::LimitExceeded`] past the room, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    pub(super) fn allocate(
        &mut self,
        fits: &dyn Fn(u64) -> Result<(), PdfError>,
    ) -> Result<u64, PdfError> {
        let mut bytes = 0_u64;
        for component in &self.components {
            let blocks = component.stride.saturating_mul(component.vertical);
            let coefficients = blocks.saturating_mul(size_of::<[i16; 64]>());
            let samples = component.across.saturating_mul(BLOCK.saturating_mul(BLOCK));
            let sum = coefficients.saturating_add(samples);
            bytes = bytes.saturating_add(u64::try_from(sum).unwrap_or(u64::MAX));
        }
        fits(bytes)?;
        for component in &mut self.components {
            let blocks = component.stride.saturating_mul(component.vertical);
            component.blocks = filled(blocks, [0; 64], self.operation)?;
            let samples = component.across.saturating_mul(BLOCK.saturating_mul(BLOCK));
            component.samples = filled(samples, 0, self.operation)?;
        }
        Ok(bytes)
    }

    /// Takes a DHT segment's codes (B.2.4.2).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged segment, `capped` ([`ErrorCode::LimitExceeded`] or [`ErrorCode::Malformed`]) past [`TABLES`] code tables.
    fn codes(&mut self, body: &[u8]) -> Result<(), PdfError> {
        let mut rest = body;
        while let Some((kind, after)) = rest.split_first() {
            let (counts, values) = after
                .split_first_chunk::<16>()
                .ok_or_else(|| self.malformed())?;
            let total = counts.iter().map(|count| usize::from(*count)).sum();
            let (symbols, remainder) = values
                .split_at_checked(total)
                .filter(|_| total <= SYMBOLS)
                .ok_or_else(|| self.malformed())?;
            self.tables = self.tables.saturating_add(1);
            if self.tables > TABLES {
                return Err(self.error(self.capped));
            }
            let table = Table::new(counts, symbols).ok_or_else(|| self.malformed())?;
            let place = match kind.wrapping_shr(4) {
                0 => self.dc.get_mut(usize::from(*kind & 0xF)),
                1 => self.ac.get_mut(usize::from(*kind & 0xF)),
                _ => None,
            };
            match place {
                Some(slot) => *slot = Some(Rc::new(table)),
                None => return Err(self.malformed()),
            }
            rest = remainder;
        }
        Ok(())
    }

    /// An error of `code`.
    fn error(&self, code: ErrorCode) -> PdfError {
        PdfError::new(code, self.operation)
    }

    /// The scan after the one whose data starts at `start`, and where its own does.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for damaged data, [`ErrorCode::Unsupported`] for a coding process or precision it does not read or an unknown filter, `capped` ([`ErrorCode::LimitExceeded`] or [`ErrorCode::Malformed`]) past [`TABLES`] code tables, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    fn following<'data>(
        &mut self,
        open: &Open<'_, 'data>,
        start: u64,
    ) -> Result<Option<(Scan<'data>, u64)>, PdfError> {
        let mut input = Input::at(open, start, self.operation)?;
        let Some(body) = self.until_scan(&mut input)? else {
            return Ok(None);
        };
        let offset = input.offset;
        Ok(Some((self.scan(input, &body)?, offset)))
    }

    /// Takes a frame header (B.2.2).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a second or damaged frame header, [`ErrorCode::Unsupported`] for 12-bit samples.
    fn frame(&mut self, marker: u8, body: &[u8]) -> Result<(), PdfError> {
        let (head, specs) = body
            .split_first_chunk::<6>()
            .ok_or_else(|| self.malformed())?;
        let [precision, high, low, wide, narrow, count] = *head;
        if precision == 12 {
            return Err(self.error(ErrorCode::Unsupported));
        }
        let (triples, spare) = specs.as_chunks::<3>();
        let width = number(&[wide, narrow]);
        let expected = (1..=4).contains(&count) && triples.len() == usize::from(count);
        if self.frame.is_some() || precision != 8 || width == 0 || !expected || !spare.is_empty() {
            return Err(self.malformed());
        }
        for triple in triples {
            let component = Component::new(*triple, count == 1).ok_or_else(|| self.malformed())?;
            self.components.push(component);
        }
        self.progressive = marker == 0xC2;
        self.frame = Some(Frame {
            components: count,
            height: number(&[high, low]),
            width,
        });
        Ok(())
    }

    /// An [`ErrorCode::Malformed`] error.
    fn malformed(&self) -> PdfError {
        self.error(ErrorCode::Malformed)
    }

    /// Nothing set yet.
    pub(super) const fn new(operation: &'static str, capped: ErrorCode) -> Self {
        Self {
            ac: [None, None, None, None],
            adobe: None,
            capped,
            components: Vec::new(),
            dc: [None, None, None, None],
            frame: None,
            interval: 0,
            operation,
            progressive: false,
            quant: [None; 4],
            tables: 0,
        }
    }

    /// Sizes each component for `frame` (A.1.1, A.2.4); returns the largest factors and the MCUs
    /// across.
    pub(super) fn place(&mut self, frame: Frame) -> ([usize; 2], usize) {
        let mut across = 1_usize;
        let mut down = 1_usize;
        for component in &self.components {
            across = across.max(component.horizontal);
            down = down.max(component.vertical);
        }
        let width = usize::try_from(frame.width).unwrap_or(usize::MAX);
        let height = usize::try_from(frame.height).unwrap_or(usize::MAX);
        let units = width.div_ceil(across.saturating_mul(BLOCK));
        for component in &mut self.components {
            component.across = width
                .saturating_mul(component.horizontal)
                .div_ceil(across)
                .div_ceil(BLOCK);
            component.lines = height
                .saturating_mul(component.vertical)
                .div_ceil(down)
                .div_ceil(BLOCK);
            component.stride = units.saturating_mul(component.horizontal);
        }
        ([across, down], units)
    }

    /// Takes a DQT segment's tables (B.2.4.1).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged segment.
    fn quantisers(&mut self, body: &[u8]) -> Result<(), PdfError> {
        let mut rest = body;
        while let Some((kind, after)) = rest.split_first() {
            let size = match kind.wrapping_shr(4) {
                0 => 1_usize,
                1 => 2_usize,
                _ => return Err(self.malformed()),
            };
            let (values, remainder) = after
                .split_at_checked(size.saturating_mul(ZIGZAG.len()))
                .ok_or_else(|| self.malformed())?;
            let mut table = [0_u16; 64];
            for (value, at) in values.chunks_exact(size).zip(ZIGZAG) {
                if let Some(slot) = table.get_mut(usize::from(at)) {
                    *slot = u16::try_from(number(value)).unwrap_or_default();
                }
            }
            match self.quant.get_mut(usize::from(*kind & 0xF)) {
                Some(slot) => *slot = Some(table),
                None => return Err(self.malformed()),
            }
            rest = remainder;
        }
        Ok(())
    }

    /// The scan a scan header begins (B.2.3); notes what it completes.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged scan header, an unknown component or one without its quantiser.
    fn scan<'data>(&mut self, input: Input<'data>, body: &[u8]) -> Result<Scan<'data>, PdfError> {
        let (count, rest) = body.split_first().ok_or_else(|| self.malformed())?;
        let size = usize::from(*count).saturating_mul(2);
        let (selected, tail) = rest
            .split_at_checked(size)
            .filter(|_| (1..=4).contains(count))
            .ok_or_else(|| self.malformed())?;
        let [start, end, approximation] =
            *tail.first_chunk::<3>().ok_or_else(|| self.malformed())?;
        let high = approximation.wrapping_shr(4);
        let low = approximation & 0xF;
        let band = [usize::from(start), usize::from(end)];
        let shift = u32::from(low);
        let coding = match (start, end, high) {
            _ if !self.progressive => Coding::Sequential,
            _ if low > 13 => return Err(self.malformed()),
            (0, 0, 0) => Coding::DcFirst(shift),
            (0, 0, _) => Coding::DcRefine(shift),
            (1..=63, 1..=63, _) if start <= end && *count == 1 => {
                if high == 0 {
                    Coding::AcFirst(band, shift)
                } else {
                    Coding::AcRefine(band, shift)
                }
            }
            _ => return Err(self.malformed()),
        };
        let covered = if !self.progressive {
            ALL
        } else if low == 0 {
            coefficients(band)
        } else {
            0
        };
        let first = matches!(coding, Coding::DcFirst(_) | Coding::Sequential);
        let mut parts = Vec::new();
        for pair in selected.as_chunks::<2>().0 {
            let [id, codes] = *pair;
            let found = self
                .components
                .iter_mut()
                .enumerate()
                .find(|found| found.1.id == id);
            let Some((index, component)) = found else {
                return Err(self.malformed());
            };
            component.complete |= covered;
            if first && component.quant.is_none() {
                component.quant = self.quant.get(component.selector).copied().flatten();
                if component.quant.is_none() {
                    return Err(self.malformed());
                }
            }
            parts.push(Part::new(
                index,
                self.dc
                    .get(usize::from(codes.wrapping_shr(4)))
                    .cloned()
                    .flatten(),
                self.ac.get(usize::from(codes & 0xF)).cloned().flatten(),
            ));
        }
        Ok(Scan::new(input, parts, coding, self.interval))
    }

    /// A reader of each scan, from the one `body` heads at `input` on, and the damage that ended
    /// the search; each opens once `fits` passes for that many.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged first scan header, `capped` ([`ErrorCode::LimitExceeded`] or [`ErrorCode::Malformed`]) past [`SCANS`] scans or [`TABLES`] code tables, [`ErrorCode::Unsupported`] for a coding process or precision it does not read or an unknown filter, [`ErrorCode::LimitExceeded`] past a limit, the room or the work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    pub(super) fn scans<'data>(
        &mut self,
        open: &Open<'_, 'data>,
        (input, body): (Input<'data>, &[u8]),
        fits: &dyn Fn(usize) -> Result<(), PdfError>,
    ) -> Result<Indexed<'data>, PdfError> {
        let mut start = input.offset;
        fits(1)?;
        let mut scans = vec![Some(self.scan(input, body)?)];
        while self.components.iter().any(|one| one.complete != ALL) {
            fits(scans.len().saturating_add(1))?;
            match self.following(open, start) {
                Ok(Some(_)) if scans.len() >= SCANS => {
                    return Err(self.error(self.capped));
                }
                Ok(Some((scan, after))) => {
                    scans.push(Some(scan));
                    start = after;
                }
                Ok(None) => break,
                Err(error) if error.code() == ErrorCode::Malformed => {
                    return Ok((scans, Some(error)));
                }
                Err(error) => return Err(error),
            }
        }
        Ok((scans, None))
    }

    /// Whether the colour transform applies: the Adobe marker outranks `ColorTransform`.
    pub(super) fn transformed(&self, parameter: Option<bool>, components: u8) -> bool {
        self.adobe
            .map(|value| value != 0)
            .or(parameter)
            .unwrap_or(components == 3)
    }

    /// Takes the segments up to a scan header and returns its body; `None` at EOI.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged segment or data, [`ErrorCode::Unsupported`] for a coding process or precision it does not read, `capped` ([`ErrorCode::LimitExceeded`] or [`ErrorCode::Malformed`]) past [`TABLES`] code tables; from the data, [`ErrorCode::Io`] if the source fails, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    pub(super) fn until_scan(
        &mut self,
        input: &mut Input<'_>,
    ) -> Result<Option<Vec<u8>>, PdfError> {
        loop {
            let marker = input.next_marker()?.ok_or_else(|| input.malformed())?;
            match marker {
                0xC0..=0xC2 => self.frame(marker, &input.segment()?)?,
                // Lossless, hierarchical and arithmetic coding.
                0xC3 | 0xC5..=0xCB | 0xCD..=0xCF => return Err(self.error(ErrorCode::Unsupported)),
                0xC4 => self.codes(&input.segment()?)?,
                0xD8 => return Err(self.malformed()),
                0xD9 => return Ok(None),
                0xDA => return input.segment().map(Some),
                0xDB => self.quantisers(&input.segment()?)?,
                0xDD => self.interval = number(&input.segment()?),
                0xEE => {
                    let body = input.segment()?;
                    if let Some(marked) = body.strip_prefix(b"Adobe")
                        && self.adobe.is_none()
                    {
                        self.adobe = marked.get(6).copied();
                    }
                }
                _ => input.pass()?,
            }
        }
    }
}

/// The scans found and the damage that ended the search.
type Indexed<'data> = (Vec<Option<Scan<'data>>>, Option<PdfError>);

/// The data of one reader and where it stands.
pub(super) struct Input<'data> {
    /// The data.
    pub data: Buffered<Box<dyn Pull + 'data>>,
    /// The offset of the next byte.
    pub offset: u64,
    /// The operation errors name.
    pub operation: &'static str,
}

impl<'data> Input<'data> {
    /// A reader at `start` of the data `open` gives.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] if the data ends before `start`, and what `open` and the data fail with: [`ErrorCode::Malformed`] for damaged data, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    pub(super) fn at(
        open: &Open<'_, 'data>,
        start: u64,
        operation: &'static str,
    ) -> Result<Self, PdfError> {
        let mut data = open()?;
        let mut buffer = [0; STEP];
        let mut left = start.saturating_sub(data.pass(start)?);
        while left > 0 {
            let wanted = usize::try_from(left).unwrap_or(STEP).min(STEP);
            let count = data.pull(buffer.get_mut(..wanted).unwrap_or_default())?;
            if count == 0 {
                return Err(PdfError::new(ErrorCode::Malformed, operation));
            }
            left = left.saturating_sub(u64::try_from(count).unwrap_or(u64::MAX));
        }
        Ok(Self::new(data, start, operation))
    }

    /// The next byte.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for damaged data, [`ErrorCode::Io`] if the source fails, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    pub(super) fn byte(&mut self) -> Result<Option<u8>, PdfError> {
        let byte = self.data.byte()?;
        if byte.is_some() {
            self.offset = self.offset.wrapping_add(1);
        }
        Ok(byte)
    }

    /// The code after an FF and any fill bytes (B.1.1.2).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for damaged data, [`ErrorCode::Io`] if the source fails, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    pub(super) fn code(&mut self) -> Result<Option<u8>, PdfError> {
        loop {
            match self.byte()? {
                Some(0xFF) => {}
                found => return Ok(found),
            }
        }
    }

    /// The rows the DNL segment after this scan declares.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] without a DNL segment next, for a damaged one or a count of 0, or for damaged data, [`ErrorCode::Io`] if the source fails, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    pub(super) fn lines(&mut self) -> Result<u32, PdfError> {
        if self.next_marker()? != Some(0xDC) {
            return Err(self.malformed());
        }
        let lines = number(&self.segment()?);
        if (1..=0xFFFF).contains(&lines) {
            Ok(lines)
        } else {
            Err(self.malformed())
        }
    }

    /// An [`ErrorCode::Malformed`] error.
    pub(super) fn malformed(&self) -> PdfError {
        PdfError::new(ErrorCode::Malformed, self.operation)
    }

    /// The next marker, whatever comes before it.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for damaged data, [`ErrorCode::Io`] if the source fails, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    pub(super) fn marker(&mut self) -> Result<Option<u8>, PdfError> {
        loop {
            match self.byte()? {
                Some(0xFF) => match self.code()? {
                    Some(0) => {}
                    found => return Ok(found),
                },
                Some(_) => {}
                None => return Ok(None),
            }
        }
    }

    /// A reader of `data`, which stands at `offset`.
    pub(super) fn new(data: Box<dyn Pull + 'data>, offset: u64, operation: &'static str) -> Self {
        Self {
            data: Buffered::new(data),
            offset,
            operation,
        }
    }

    /// The next marker that is neither TEM nor a restart.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for damaged data, [`ErrorCode::Io`] if the source fails, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    pub(super) fn next_marker(&mut self) -> Result<Option<u8>, PdfError> {
        loop {
            match self.marker()? {
                Some(0x01 | 0xD0..=0xD7) => {}
                found => return Ok(found),
            }
        }
    }

    /// Passes over a segment.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a cut segment, a length below 2 or damaged data, [`ErrorCode::Io`] if the source fails, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    fn pass(&mut self) -> Result<(), PdfError> {
        for _ in 0..self.size()? {
            if self.byte()?.is_none() {
                return Err(self.malformed());
            }
        }
        Ok(())
    }

    /// A segment's body.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a cut segment, a length below 2 or damaged data, [`ErrorCode::Io`] if the source fails, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    fn segment(&mut self) -> Result<Vec<u8>, PdfError> {
        let size = self.size()?;
        let mut body = Vec::new();
        for _ in 0..size {
            body.push(self.byte()?.ok_or_else(|| self.malformed())?);
        }
        Ok(body)
    }

    /// A segment's length after its length field.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a cut length or one below 2, or damaged data, [`ErrorCode::Io`] if the source fails, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    fn size(&mut self) -> Result<u32, PdfError> {
        let high = self.byte()?.ok_or_else(|| self.malformed())?;
        let low = self.byte()?.ok_or_else(|| self.malformed())?;
        number(&[high, low])
            .checked_sub(2)
            .ok_or_else(|| self.malformed())
    }
}
