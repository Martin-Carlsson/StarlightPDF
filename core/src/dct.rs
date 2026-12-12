//! `DCTDecode`: baseline, extended and progressive JPEG, a row at a time (ISO 32000-2:2020, 7.4.8;
//! ITU-T T.81).

mod entropy;
mod idct;
mod markers;

use crate::pull::Pull;
use crate::{ErrorCode, PdfError};
use entropy::Scan;
use markers::{Header, Input};

/// Every coefficient of a block.
const ALL: u64 = u64::MAX;

/// The side of a block.
const BLOCK: usize = 8;

/// What one scan holds: its state, and the buffers and window of the data it reads.
const SCAN_HELD: u64 = 0xA000;

/// The natural position of each coefficient in zig-zag order (Figure A.6).
pub(crate) const ZIGZAG: [u8; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

/// What a decoder may take.
pub(crate) struct Bounds<'bounds> {
    /// The error past a cap of its own: of tables or scans.
    pub capped: ErrorCode,
    /// Fails unless buffers of so many bytes fit beside all that is held.
    pub fits: &'bounds dyn Fn(u64) -> Result<(), PdfError>,
    /// The most bytes of the image decoded.
    pub limit: u64,
    /// What the stages before this one hold for each scan's reader of its data.
    pub stages: u64,
}

/// One component's place in the frame and its blocks of the current MCU row.
struct Component {
    /// Blocks across that hold samples.
    across: usize,
    /// The coefficients, in natural order.
    blocks: Vec<[i16; 64]>,
    /// The coefficients the scans read so far have completed.
    complete: u64,
    /// The sampling factor across.
    horizontal: usize,
    /// The identifier.
    id: u8,
    /// Block rows that hold samples.
    lines: usize,
    /// The quantisers, in natural order, as they were at the first scan.
    quant: Option<[u16; 64]>,
    /// The block row `samples` holds.
    ready: Option<usize>,
    /// The samples of one block row.
    samples: Vec<u8>,
    /// The quantisation table's number.
    selector: usize,
    /// Blocks from one row of blocks to the next.
    stride: usize,
    /// The sampling factor down.
    vertical: usize,
}

impl Component {
    /// The component of a frame's three bytes, or `None` where they are out of range.
    fn new([id, sampling, selector]: [u8; 3], alone: bool) -> Option<Self> {
        let horizontal = usize::from(sampling.wrapping_shr(4));
        let vertical = usize::from(sampling & 0xF);
        if !(1..=4).contains(&horizontal) || !(1..=4).contains(&vertical) || selector > 3 {
            return None;
        }
        Some(Self {
            across: 0,
            blocks: Vec::new(),
            complete: 0,
            // A lone component's factors are void (A.2.2).
            horizontal: if alone { 1 } else { horizontal },
            id,
            lines: 0,
            quant: None,
            ready: None,
            samples: Vec::new(),
            selector: usize::from(selector),
            stride: 0,
            vertical: if alone { 1 } else { vertical },
        })
    }

    /// Writes line `line` of the MCU row to every `step`th byte of `out`.
    fn write(
        &mut self,
        line: usize,
        [most_across, most_down]: [usize; 2],
        (slots, step): (&mut [u8], usize),
    ) {
        // The sample whose centre is nearest (A.1.1).
        let within = line
            .saturating_mul(2)
            .saturating_add(1)
            .saturating_mul(self.vertical)
            .checked_div(most_down.saturating_mul(2))
            .unwrap_or_default();
        let row = within.wrapping_shr(3);
        let width = self.across.saturating_mul(BLOCK);
        if width == 0 {
            return;
        }
        if self.ready != Some(row)
            && let Some(quant) = self.quant.as_ref()
        {
            let start = row.saturating_mul(self.stride);
            let blocks = self.blocks.iter().skip(start).take(self.across);
            for (index, block) in blocks.enumerate() {
                let place = (width, index.saturating_mul(BLOCK));
                idct::inverse(block, quant, &mut self.samples, place);
            }
            self.ready = Some(row);
        }
        let first = (within & 7).saturating_mul(width);
        let source = self
            .samples
            .get(first..first.saturating_add(width))
            .unwrap_or_default();
        idct::upsampled(source, slots, step, (self.horizontal, most_across));
    }
}

/// A decoder that gives one row at a time.
pub(crate) struct Decoder<'data> {
    /// The components.
    components: Vec<Component>,
    /// Damage that cost detail only; it fails the last row.
    damage: Option<PdfError>,
    /// The frame.
    frame: Frame,
    /// The next row.
    given: u32,
    /// The bytes held.
    held: u64,
    /// The next row within the MCU row.
    line: usize,
    /// The MCU rows decoded.
    rows: usize,
    /// The largest sampling factors, across and down.
    sampling: [usize; 2],
    /// The scans, less those damaged.
    scans: Vec<Option<Scan<'data>>>,
    /// Whether the colour transform applies.
    transformed: bool,
    /// The MCUs across.
    units: usize,
}

impl<'data> Decoder<'data> {
    /// Decodes the next MCU row's coefficients.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for damaged data in a scan the image needs whole, [`ErrorCode::Io`] if the source fails, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    fn advance(&mut self) -> Result<(), PdfError> {
        for component in &mut self.components {
            component.blocks.fill([0; 64]);
            component.ready = None;
        }
        for index in 0..self.scans.len() {
            let Some(scan) = self.scans.get_mut(index).and_then(Option::as_mut) else {
                continue;
            };
            let found = match scan.row(&mut self.components, self.rows, self.units) {
                Ok(()) => scan.take_damage(),
                Err(error) if error.code() == ErrorCode::Malformed && scan.is_detail() => {
                    self.drop_scan(index);
                    Some(error)
                }
                Err(error) => return Err(error),
            };
            if self.damage.is_none() {
                self.damage = found;
            }
        }
        self.rows = self.rows.saturating_add(1);
        self.line = 0;
        Ok(())
    }

    /// Drops scan `index` and the later refinements of its band, whose bits follow its coefficients (G.1.2.3).
    fn drop_scan(&mut self, index: usize) {
        let Some(dropped) = self.scans.get_mut(index).and_then(Option::take) else {
            return;
        };
        let Some((component, mut lost)) = dropped.band() else {
            return;
        };
        for slot in self.scans.iter_mut().skip(index.saturating_add(1)) {
            if let Some(later) = slot.as_ref()
                && later.is_refinement()
                && let Some((part, band)) = later.band()
                && part == component
                && band & lost != 0
            {
                lost |= band;
                *slot = None;
            }
        }
    }

    /// The frame.
    pub(crate) const fn frame(&self) -> Frame {
        self.frame
    }

    /// The bytes it holds.
    pub(crate) const fn held(&self) -> u64 {
        self.held
    }

    /// A decoder of the data `open` gives, `transform` being `ColorTransform`, within `bounds`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged JPEG, [`ErrorCode::Unsupported`] for a coding process or precision it does not read or an unknown filter, [`ErrorCode::LimitExceeded`] past `bounds` or the work, `bounds.capped` past the code tables or scans it takes, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn new(
        open: &Open<'_, 'data>,
        transform: Option<bool>,
        bounds: &Bounds<'_>,
        operation: &'static str,
    ) -> Result<Self, PdfError> {
        let mut input = Input::new(open()?, 0, operation);
        // Junk may come before SOI.
        while input.next_marker()?.ok_or_else(|| input.malformed())? != 0xD8 {}
        let mut header = Header::new(operation, bounds.capped);
        let body = header
            .until_scan(&mut input)?
            .ok_or_else(|| input.malformed())?;
        let mut frame = header.frame.ok_or_else(|| input.malformed())?;
        if frame.height == 0 {
            // DNL gives it after the first scan (B.2.5).
            let start = input.offset;
            frame.height = input.lines()?;
            input = Input::at(open, start, operation)?;
        }
        let decoded = u64::from(frame.width)
            .saturating_mul(u64::from(frame.height))
            .saturating_mul(u64::from(frame.components));
        if decoded > bounds.limit {
            return Err(PdfError::new(ErrorCode::LimitExceeded, operation));
        }
        let (sampling, units) = header.place(frame);
        let buffers = header.allocate(bounds.fits)?;
        let scan = SCAN_HELD.saturating_add(bounds.stages);
        // Each scan reads through a pipeline of its own, open beside the others.
        let held = |count: usize| {
            let scans = u64::try_from(count).unwrap_or(u64::MAX);
            buffers.saturating_add(scans.saturating_mul(scan))
        };
        let (scans, damage) =
            header.scans(open, (input, &body), &|count| (bounds.fits)(held(count)))?;
        if header.components.iter().any(|one| one.quant.is_none()) {
            return Err(damage.unwrap_or_else(|| PdfError::new(ErrorCode::Malformed, operation)));
        }
        let transformed = header.transformed(transform, frame.components);
        Ok(Self {
            components: header.components,
            damage,
            frame,
            given: 0,
            held: held(scans.len()),
            line: 0,
            rows: 0,
            sampling,
            scans,
            transformed,
            units,
        })
    }

    /// The columns of samples each scan walks a row, padded to whole blocks, of every component.
    pub(crate) fn padded(&self) -> u64 {
        let [across, _] = self.sampling;
        let columns = self
            .units
            .saturating_mul(across)
            .saturating_mul(BLOCK)
            .saturating_mul(self.components.len());
        u64::try_from(columns).unwrap_or(u64::MAX)
    }

    /// The bytes its scans stand at, together; as they read, it grows by the bytes read.
    pub(crate) fn read(&self) -> u64 {
        self.scans
            .iter()
            .flatten()
            .fold(0, |total, scan| total.saturating_add(scan.offset()))
    }

    /// The next row's samples, interleaved, into `out`; unless `convert` the row is only passed
    /// over. `false` at the end.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for damaged data, at the last row also for damage that cost detail only, [`ErrorCode::Io`] if the source fails, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn row(&mut self, out: &mut [u8], convert: bool) -> Result<bool, PdfError> {
        if self.given >= self.frame.height {
            return Ok(false);
        }
        let [_, down] = self.sampling;
        if (self.rows == 0 || self.line >= down.saturating_mul(BLOCK))
            && let Err(error) = self.advance()
        {
            self.given = self.frame.height;
            return Err(error);
        }
        if convert {
            let count = self.components.len();
            for (index, component) in self.components.iter_mut().enumerate() {
                let slots = out.get_mut(index..).unwrap_or_default();
                component.write(self.line, self.sampling, (slots, count));
            }
            if self.transformed {
                idct::coloured(out, count);
            }
        }
        self.line = self.line.saturating_add(1);
        self.given = self.given.saturating_add(1);
        if self.given == self.frame.height
            && let Some(error) = self.damage.take()
        {
            return Err(error);
        }
        Ok(true)
    }

    /// The scans every MCU row reads.
    pub(crate) fn scanned(&self) -> u64 {
        u64::try_from(self.scans.len()).unwrap_or(u64::MAX)
    }
}

/// What a frame header declares.
#[derive(Clone, Copy)]
pub(crate) struct Frame {
    /// Components.
    pub components: u8,
    /// Rows.
    pub height: u32,
    /// Columns.
    pub width: u32,
}

/// Opens the data from its start.
pub(crate) type Open<'open, 'data> = dyn Fn() -> Result<Box<dyn Pull + 'data>, PdfError> + 'open;

/// The coefficients `first` to `last` in zig-zag order, as a mask.
fn coefficients([first, last]: [usize; 2]) -> u64 {
    let [from, to] = [first, last].map(|at| u32::try_from(at).unwrap_or(u32::MAX));
    ALL.wrapping_shr(63_u32.saturating_sub(to)) & ALL.wrapping_shl(from)
}
