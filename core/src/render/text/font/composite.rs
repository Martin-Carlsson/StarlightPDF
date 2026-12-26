//! Type 0 fonts: CIDs, widths and glyphs (ISO 32000-2:2020, 9.7).

use crate::PdfError;
use crate::font_program::Program;
use crate::overlay::Object;
use crate::pull::number;
use crate::render::data::{self, Resolved};
use crate::render::fixed::Fixed;
use crate::render::interpret::Run;
use crate::render::job::Job;
use crate::render::text::cmap::{Cmap, RANGE, Ranges};
use crate::render::text::font::{Code, THOUSAND};

/// The most bytes of a CID to glyph map: two a CID.
const CID_MAP: u64 = 0x2_0000;

/// The last CID.
const LAST_CID: i64 = 0xFFFF;

/// What a Type 0 font gives (9.7).
pub(super) struct Composite {
    /// The `CMap`; none: one not known.
    pub cmap: Option<Cmap>,
    /// `DW`.
    pub default: Fixed,
    /// `DW2`.
    pub downward: [Fixed; 2],
    /// `W2`.
    pub heights: Ranges<[Fixed; 3]>,
    /// `CIDToGIDMap`; none: Identity.
    pub map: Option<Vec<u8>>,
    /// `W`.
    pub widths: Ranges<[Fixed; 1]>,
}

impl Composite {
    /// What the code that starts `bytes` is; `None` when it is cut short.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) when the work runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as `Job::spend`.
    pub(super) fn code(&self, job: &Job<'_>, bytes: &[u8]) -> Result<Option<Code>, PdfError> {
        let Some(cmap) = self.cmap.as_ref() else {
            return Ok(None);
        };
        let Some((cid, length)) = cmap.next(job, bytes)? else {
            return Ok(None);
        };
        let key = u64::from(cid);
        let width = self.widths.find(key).map_or(self.default, |[width]| width);
        let (advance, origin) = if cmap.is_vertical() {
            let [top, step] = self.downward;
            let half = width.times(Fixed::from_bits(1 << 31_u32));
            let [down, across, up] = self.heights.find(key).unwrap_or([step, half, top]);
            (down, [across, up])
        } else {
            (width, [Fixed::default(); 2])
        };
        Ok(Some(Code {
            advance,
            length,
            measured: true,
            origin,
            placed: true,
            rise: Fixed::default(),
            selector: cid,
            spaced: length == 1 && bytes.first() == Some(&b' '),
        }))
    }

    /// The glyph of `cid`, that of CID 0 where there is none (9.7.4.2, 9.7.6.3).
    pub(super) fn glyph(&self, program: &Program, cid: u32) -> u32 {
        self.mapped(program, cid)
            .or_else(|| self.mapped(program, 0))
            .unwrap_or(0)
    }

    /// The glyph of `cid`; none where there is none (9.7.4.2).
    pub(super) fn mapped(&self, program: &Program, cid: u32) -> Option<u32> {
        match self.map.as_deref() {
            Some(map) => {
                let at = usize::try_from(cid).ok()?.checked_mul(2)?;
                let pair = map.get(at..at.checked_add(2)?)?;
                Some(number(pair)).filter(|glyph| *glyph < program.glyphs())
            }
            None => program.cid(cid),
        }
    }

    /// The Type 0 font `owner` and its `CIDFont`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged font or, under strict, a deviation, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter, [`ErrorCode::Io`](crate::ErrorCode::Io) when the file cannot be read, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as `Job::spend`.
    pub(super) fn read(
        run: &mut Run<'_, '_>,
        owner: &Object,
    ) -> Result<(Self, Resolved), PdfError> {
        let job = run.job;
        let encoding = data::entry(job, owner, b"Encoding")?;
        let cmap = if let Some(name) = data::name(encoding.value()) {
            Cmap::named(job, name, (0, 0))?
        } else if matches!(*encoding.value(), Object::Stream(..)) {
            Cmap::read(run, &encoding)?
        } else {
            return Err(job.objects.malformed());
        };
        let cid_font = descendant(job, owner)?;
        let member = cid_font.value();
        let default = data::entry(job, member, b"DW")?;
        let downward = job.tolerate(
            data::numbers(job, member, b"DW2"),
            "9.7.4.3",
            "DW2 is malformed",
        )?;
        let kind = data::entry(job, member, b"Subtype")?;
        // Only a CIDFontType2 has one (Table 115).
        let listed_map = if matches!(kind.value(), Object::Name(name) if name == b"CIDFontType2") {
            data::entry(job, member, b"CIDToGIDMap")?
        } else {
            data::resolved(job, Object::Null)?
        };
        let mut map = None;
        if matches!(*listed_map.value(), Object::Stream(..)) {
            let read = data::start(job, &listed_map, CID_MAP);
            if let Some((bytes, ended)) = job.tolerate(read, "9.7.4.2", "CIDToGIDMap is damaged")? {
                if !ended {
                    job.warn("9.7.4.2", "CIDToGIDMap maps CIDs past 65,535")?;
                }
                map = Some(bytes);
            }
        } else if !matches!(listed_map.value(), Object::Null)
            && !matches!(listed_map.value(), Object::Name(name) if name == b"Identity")
        {
            job.warn("9.7.4.2", "CIDToGIDMap is neither Identity nor a stream")?;
        } else {
            // Identity.
        }
        let width = Fixed::from_object(default.value());
        if width.is_none() && !matches!(*default.value(), Object::Null) {
            job.warn("9.7.4.3", "DW is not a number")?;
        }
        // Each part counts beside those read before it.
        let held = cmap
            .as_ref()
            .map_or(0, Cmap::bytes)
            .saturating_add(u64::try_from(map.as_ref().map_or(0, Vec::len)).unwrap_or(u64::MAX));
        let heights = spans(job, (member, b"W2"), held)?;
        let widths = spans(job, (member, b"W"), held.saturating_add(heights.bytes()))?;
        let composite = Self {
            cmap,
            default: width.unwrap_or(THOUSAND),
            downward: downward
                .flatten()
                .unwrap_or([Fixed::from_i64(880), Fixed::from_i64(-1000)]),
            heights,
            map,
            widths,
        };
        Ok((composite, cid_font))
    }
}

/// The `CIDFont` of the Type 0 font `owner` (9.7.6.1).
///
/// # Errors
///
/// As `data::array`: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed), also without one, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported), [`ErrorCode::Io`](crate::ErrorCode::Io), [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded), [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded), [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
pub(super) fn descendant(job: &Job<'_>, owner: &Object) -> Result<Resolved, PdfError> {
    data::array(job, owner, b"DescendantFonts", 1)?
        .into_iter()
        .next()
        .filter(|found| matches!(*found.value(), Object::Dictionary(_)))
        .ok_or_else(|| job.objects.malformed())
}

/// The ranges of `W` or `W2` of `owner`, `COUNT` numbers to a CID, counted beside `held`
/// bytes (9.7.4.3).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) under strict for malformed widths, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter of an object stream, [`ErrorCode::Io`](crate::ErrorCode::Io) when the file cannot be read, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as `Job::spend`.
fn spans<const COUNT: usize>(
    job: &Job<'_>,
    (owner, key): (&Object, &[u8]),
    held: u64,
) -> Result<Ranges<[Fixed; COUNT]>, PdfError> {
    let mut ranges = Ranges::default();
    let filled = spread(job, (owner, key), held, &mut ranges);
    let _all: Option<()> = job.tolerate(filled, "9.7.4.3", "a CIDFont's widths are malformed")?;
    Ok(ranges)
}

/// Fills `ranges` from `key` of `owner` up to what is malformed.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object or malformed widths, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter of an object stream, [`ErrorCode::Io`](crate::ErrorCode::Io) when the file cannot be read, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as `Job::spend`.
fn spread<const COUNT: usize>(
    job: &Job<'_>,
    (owner, key): (&Object, &[u8]),
    held: u64,
    ranges: &mut Ranges<[Fixed; COUNT]>,
) -> Result<(), PdfError> {
    let malformed = || job.objects.malformed();
    let cid = |value: &Object| {
        Fixed::from_object(value)
            .map(Fixed::floor)
            .and_then(|found| u64::try_from(found.min(LAST_CID.saturating_add(1))).ok())
            .ok_or_else(malformed)
    };
    let figure = |value: &Object| {
        let found = data::resolve(job, value)?;
        Fixed::from_object(found.value()).ok_or_else(malformed)
    };
    let last_cid = u64::try_from(LAST_CID).unwrap_or(0);
    let mut items = data::array(job, owner, key, usize::MAX)?.into_iter();
    while let Some(head) = items.next() {
        job.spend(16)?;
        let first = cid(head.value())?;
        let second = items.next().ok_or_else(malformed)?;
        let mut value = [Fixed::default(); COUNT];
        if let Some(listed) = data::items(second.value()) {
            let mut rest = listed.iter();
            let mut at = first;
            while rest.len() > 0 {
                for slot in &mut value {
                    *slot = figure(rest.next().ok_or_else(malformed)?)?;
                }
                if at <= last_cid {
                    job.fits(
                        held.saturating_add(ranges.bytes())
                            .saturating_add(RANGE.saturating_mul(2)),
                    )?;
                    ranges.put(at, at, value);
                }
                at = at.saturating_add(1);
            }
        } else {
            let last = cid(second.value())?;
            for slot in &mut value {
                *slot = figure(items.next().ok_or_else(malformed)?.value())?;
            }
            job.fits(
                held.saturating_add(ranges.bytes())
                    .saturating_add(RANGE.saturating_mul(2)),
            )?;
            ranges.put(first, last.min(last_cid), value);
        }
    }
    Ok(())
}
