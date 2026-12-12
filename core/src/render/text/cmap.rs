//! `CMaps`, embedded or predefined, and maps of ranges (ISO 32000-2:2020, 9.7.5, 9.7.6).

use alloc::collections::BTreeMap;
use core::mem;

use crate::PdfError;
use crate::inflate::Inflate;
use crate::overlay::Object;
use crate::pull::{Held, Pull, number};
use crate::render::OPERATION;
use crate::render::data::{self, Resolved};
use crate::render::interpret::Run;
use crate::render::job::{self, Job};
use crate::render::text::bundled;
use crate::render::text::font::Cache;
use crate::stream::Feeder;
use crate::syntax::{Reader, Token};

/// How far `UseCMap` nests.
const DEPTH: u8 = 8;

/// The bytes a range takes.
pub(super) const RANGE: u64 = 64;

/// The most ranges of a `CMap` and those it uses.
const RANGES: u64 = 0x4_0000;

/// Work of putting a range in a map, which may split others.
const RANGE_WORK: u64 = 64;

/// The most codespace ranges, as each code is held against all.
const SPACES: usize = 256;

/// Work of a token.
const TOKEN_WORK: u64 = 6;

/// Bytes of a bundled `CMap` as they inflate, each a unit of work, as an embedded one's.
struct Charged<'job, 'doc, P> {
    /// The bytes.
    data: P,
    /// What pays.
    job: &'job Job<'doc>,
}

impl<P: Pull> Pull for Charged<'_, '_, P> {
    fn pass(&mut self, _count: u64) -> Result<u64, PdfError> {
        Ok(0)
    }

    fn pull(&mut self, buf: &mut [u8]) -> Result<usize, PdfError> {
        let count = self.data.pull(buf)?;
        self.job.spend(u64::try_from(count).unwrap_or(u64::MAX))?;
        Ok(count)
    }
}

/// A `CMap`: from codes to CIDs.
#[derive(Default)]
pub(super) struct Cmap {
    /// The CIDs by code, each with the code its range starts at.
    cids: Ranges<(u64, u32)>,
    /// The ranges read.
    count: u64,
    /// The CIDs of codes without one.
    missing: Ranges<u32>,
    /// The codespace.
    spaces: Vec<Codespace>,
    /// `WMode` 1.
    vertical: bool,
}

impl Cmap {
    /// The bytes it holds.
    pub(super) fn bytes(&self) -> u64 {
        self.cids
            .bytes()
            .saturating_add(self.missing.bytes())
            .saturating_add(
                u64::try_from(self.spaces.len())
                    .unwrap_or(0)
                    .saturating_mul(RANGE),
            )
    }

    /// Adds Identity.
    fn identify(&mut self, vertical: bool) {
        self.vertical = vertical;
        self.spaces.push(Codespace {
            high: [0xFF, 0xFF, 0, 0],
            length: 2,
            low: [0; 4],
        });
        let first = keyed(0, 2);
        self.cids.put(first, keyed(0xFFFF, 2), (first, 0));
    }

    /// Whether it writes downwards.
    pub(super) const fn is_vertical(&self) -> bool {
        self.vertical
    }

    /// The predefined `CMap` `name`, its bundled program read with `cache`; `None` when it is
    /// not known (9.7.5.2).
    ///
    /// # Errors
    ///
    /// As [`Reading::all`] on the bundled program: [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) when it does not fit or the work runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as `Job::spend`.
    pub(super) fn named(
        job: &Job<'_>,
        cache: &mut Cache,
        name: &[u8],
    ) -> Result<Option<Self>, PdfError> {
        let vertical = match name {
            b"Identity-H" => false,
            b"Identity-V" => true,
            _ => {
                let Some(deflated) = bundled::cmap(name) else {
                    return Ok(None);
                };
                let mut reading = Reading::new(false);
                let input = Box::new(Charged {
                    data: Inflate::new(Held::new(deflated)),
                    job,
                });
                reading.all(job, cache, Feeder::new(input))?;
                return Ok((!reading.predefined).then_some(reading.cmap));
            }
        };
        let mut cmap = Self::default();
        cmap.identify(vertical);
        Ok(Some(cmap))
    }

    /// The CID and the length of the code that starts `bytes` (9.7.6.2, 9.7.6.3); `None` when it
    /// is cut short.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) when the work runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as `Job::spend`.
    pub(super) fn next(
        &self,
        job: &Job<'_>,
        bytes: &[u8],
    ) -> Result<Option<(u32, usize)>, PdfError> {
        job.spend(u64::try_from(self.spaces.len()).unwrap_or(u64::MAX))?;
        // Whole, else the most bytes matched; then the shortest.
        let mut best: Option<(bool, usize, usize)> = None;
        for space in &self.spaces {
            let matched = bytes
                .iter()
                .take(space.length)
                .zip(space.low.iter().zip(&space.high))
                .take_while(|pair| (*pair.1.0..=*pair.1.1).contains(pair.0))
                .count();
            let found = (matched == space.length, matched, space.length);
            let better = best.is_none_or(|(whole, most, length)| {
                if found.0 != whole {
                    found.0
                } else if !whole && found.1 != most {
                    found.1 > most
                } else {
                    found.2 < length
                }
            });
            if better {
                best = Some(found);
            }
        }
        let (valid, _, length) = best.unwrap_or((false, 0, 2));
        let Some(taken) = bytes.get(..length) else {
            return Ok(None);
        };
        let code = keyed(number(taken), length);
        let mapped = self.cids.find(code).filter(|_found| valid);
        let cid = match mapped {
            Some((origin, first)) => {
                let past = u32::try_from(code.saturating_sub(origin)).unwrap_or(u32::MAX);
                first.saturating_add(past)
            }
            None => self.missing.find(code).unwrap_or(0),
        };
        Ok(Some((cid, length)))
    }

    /// The `CMap` in `stream`; `None` when it uses one not known.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object or, under strict, a damaged `CMap` or one without a codespace, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter, [`ErrorCode::Io`](crate::ErrorCode::Io) when the file cannot be read, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as `Job::spend`.
    pub(super) fn read(run: &mut Run<'_, '_>, stream: &Resolved) -> Result<Option<Self>, PdfError> {
        let Some(mut cmap) = Self::used(run, stream, 0)? else {
            return Ok(None);
        };
        if cmap.spaces.is_empty() {
            run.job.warn("9.7.6.2", "a CMap has no codespace")?;
            cmap.spaces.push(Codespace {
                high: [0xFF, 0xFF, 0, 0],
                length: 2,
                low: [0; 4],
            });
        }
        Ok(Some(cmap))
    }

    /// The `CMap` in `stream` over those it uses, `depth` down.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) under strict past [`DEPTH`] levels of `UseCMap`; [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object or, under strict, a damaged `CMap`, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter, [`ErrorCode::Io`](crate::ErrorCode::Io) when the file cannot be read, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as `Job::spend`.
    fn used(run: &mut Run<'_, '_>, stream: &Resolved, depth: u8) -> Result<Option<Self>, PdfError> {
        let job = run.job;
        let owner = stream.value();
        let base = data::entry(job, owner, b"UseCMap")?;
        let mut reading = Reading::new(true);
        if let Some(name) = data::name(base.value()) {
            reading.used(job, &mut run.caches.fonts.loaded, Some(name))?;
            if reading.predefined {
                return Ok(None);
            }
        } else if matches!(*base.value(), Object::Stream(..)) && depth.saturating_add(1) < DEPTH {
            let Some(below) = Self::used(run, &base, depth.saturating_add(1))? else {
                return Ok(None);
            };
            reading.cmap = below;
        } else if matches!(*base.value(), Object::Stream(..)) {
            // A loop: under strict a limit, else the chain ends here.
            if job.objects.strict() {
                return Err(job.limit());
            }
            job.warn("9.7.5.3", "UseCMap nests too deep")?;
            reading.based = false;
        } else {
            if !matches!(*base.value(), Object::Null) {
                job.warn("9.7.5.3", "UseCMap is neither a name nor a stream")?;
            }
            reading.based = false;
        }
        let input = data::open(job, &mut run.caches.streams, stream)?;
        let read = reading.all(job, &mut run.caches.fonts.loaded, Feeder::new(input));
        let _read: Option<()> = job.tolerate(read, "9.7.5.3", "a CMap is damaged")?;
        if reading.predefined {
            return Ok(None);
        }
        let mode = data::entry(job, owner, b"WMode")?;
        if let Object::Integer(value) = *mode.value() {
            reading.cmap.vertical = value == 1;
        }
        Ok(Some(reading.cmap))
    }
}

/// A codespace range: a span for each byte.
#[derive(Clone, Copy)]
struct Codespace {
    /// The most of each byte.
    high: [u8; 4],
    /// The bytes of a code.
    length: usize,
    /// The least of each byte.
    low: [u8; 4],
}

/// A value for each key, by ranges; the one put last wins.
pub(super) struct Ranges<T> {
    /// Each range's last key and value, by its first: none overlap.
    map: BTreeMap<u64, (u64, T)>,
}

impl<T: Copy> Ranges<T> {
    /// The bytes it holds.
    pub(super) fn bytes(&self) -> u64 {
        u64::try_from(self.map.len())
            .unwrap_or(u64::MAX)
            .saturating_mul(RANGE)
    }

    /// The value of `key`.
    pub(super) fn find(&self, key: u64) -> Option<T> {
        let (_, held) = self.map.range(..=key).next_back()?;
        (held.0 >= key).then_some(held.1)
    }

    /// Gives the keys `first` to `last` the value `value`.
    pub(super) fn put(&mut self, first: u64, last: u64, value: T) {
        if first > last {
            return;
        }
        let before = self.map.range(..first).next_back();
        if let Some((start, (end, held))) = before.map(|entry| (*entry.0, *entry.1))
            && end >= first
        {
            let _cut: Option<(u64, T)> = self.map.insert(start, (first.saturating_sub(1), held));
            if end > last {
                let _rest: Option<(u64, T)> = self.map.insert(last.saturating_add(1), (end, held));
            }
        }
        while let Some((start, (end, held))) = self
            .map
            .range(first..=last)
            .next()
            .map(|entry| (*entry.0, *entry.1))
        {
            let _covered: Option<(u64, T)> = self.map.remove(&start);
            if end > last {
                let _rest: Option<(u64, T)> = self.map.insert(last.saturating_add(1), (end, held));
            }
        }
        let _none: Option<(u64, T)> = self.map.insert(first, (last, value));
    }
}

impl<T> Default for Ranges<T> {
    fn default() -> Self {
        Self {
            map: BTreeMap::new(),
        }
    }
}

/// A `CMap`'s program being read.
struct Reading {
    /// The dictionary names the `CMap` used.
    based: bool,
    /// What it gives.
    cmap: Cmap,
    /// The codes before a CID or in a codespace range.
    codes: Vec<(u32, usize)>,
    /// Whether the token just read is a name, which [`Reader::named`] gives.
    named: bool,
    /// It uses a `CMap` not known.
    predefined: bool,
    /// The section.
    section: Section,
}

impl Reading {
    /// Reads the program in `input` to its end, the `CMaps` it uses read with `cache`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for damaged syntax or, under strict, a malformed range, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as `Job::spend`, and the errors of `input`.
    fn all(&mut self, job: &Job<'_>, cache: &mut Cache, input: Feeder<'_>) -> Result<(), PdfError> {
        let mut reader = Reader::new(input, 0, OPERATION);
        reader.set_content();
        reader.set_keep(true);
        reader.set_keep_limit(job::OPERANDS_HELD);
        reader.set_dropping();
        reader.set_names_cut();
        while let Some(token) = reader.next_token()? {
            job.spend(TOKEN_WORK)?;
            if reader.dropped() {
                let _dropped: Option<()> = job.tolerate(Err(job.capped()), "7.8.2", job::LONG)?;
                continue;
            }
            let name = mem::replace(&mut self.named, false).then(|| reader.named());
            match token {
                Token::Keyword(_) => self.keyword(job, cache, reader.word(), name)?,
                Token::Name(_) => self.named = true,
                Token::Integer(value) => {
                    if name == Some(b"WMode".as_slice()) {
                        self.cmap.vertical = value == 1;
                    } else {
                        self.number(job, value)?;
                    }
                }
                Token::String(bytes) => self.string(job, &bytes)?,
                Token::ArrayEnd
                | Token::ArrayStart
                | Token::DictionaryEnd
                | Token::DictionaryStart
                | Token::Real(_)
                | Token::Reference(_) => {}
            }
        }
        Ok(())
    }

    /// Counts one range more and takes its work; fails unless two map entries more fit beside
    /// all that is held, as a range may split another.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) under strict past [`RANGES`] ranges, else [`ErrorCode::Malformed`](crate::ErrorCode::Malformed); [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) also when they do not fit or the work runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as `Job::spend`.
    fn counted(&mut self, job: &Job<'_>) -> Result<(), PdfError> {
        self.cmap.count = self.cmap.count.saturating_add(1);
        if self.cmap.count > RANGES {
            return Err(job.capped());
        }
        job.fits(self.cmap.bytes().saturating_add(RANGE.saturating_mul(2)))?;
        job.spend(RANGE_WORK)
    }

    /// Takes the keyword that starts with `word`, after `name`, the `CMaps` it uses read with
    /// `cache`.
    ///
    /// # Errors
    ///
    /// As [`Reading::used`] for `usecmap`: [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) under strict past the ranges kept, else [`ErrorCode::Malformed`](crate::ErrorCode::Malformed); [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) also when they do not fit or the work runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as `Job::spend`.
    fn keyword(
        &mut self,
        job: &Job<'_>,
        cache: &mut Cache,
        word: &[u8],
        name: Option<&[u8]>,
    ) -> Result<(), PdfError> {
        // The reader keeps eight bytes of it; the operands tell a range from a character.
        self.section = match word {
            b"begincid" => Section::Cid,
            b"begincod" => Section::Space,
            b"beginnot" => Section::Missing,
            b"usecmap" => {
                if !self.based {
                    self.used(job, cache, name)?;
                }
                Section::Other
            }
            _ if word.starts_with(b"begin") || word.starts_with(b"end") => Section::Other,
            _ => return Ok(()),
        };
        self.codes.clear();
        Ok(())
    }

    /// A reading of nothing yet; `based` where the dictionary names the `CMap` used.
    fn new(based: bool) -> Self {
        Self {
            based,
            cmap: Cmap::default(),
            codes: Vec::new(),
            named: false,
            predefined: false,
            section: Section::Other,
        }
    }

    /// Takes the CID `value` of the codes before it.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) under strict for a malformed range, else as [`Reading::counted`]: [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) under strict past [`RANGES`] ranges, else [`ErrorCode::Malformed`](crate::ErrorCode::Malformed); [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) also when they do not fit or the work runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as `Job::spend`.
    fn number(&mut self, job: &Job<'_>, value: i64) -> Result<(), PdfError> {
        if !matches!(self.section, Section::Cid | Section::Missing) {
            return Ok(());
        }
        let ends = self.codes.first().copied().zip(self.codes.last().copied());
        self.codes.clear();
        let cid = u32::try_from(value).ok();
        let (Some(((first, length), (last, width))), Some(target)) = (ends, cid) else {
            return job.warn("9.7.5.4", "a range of a CMap is malformed");
        };
        if length != width || first > last {
            return job.warn("9.7.5.4", "a range of a CMap is malformed");
        }
        self.counted(job)?;
        let (from, until) = (keyed(first, length), keyed(last, width));
        if self.section == Section::Cid {
            self.cmap.cids.put(from, until, (from, target));
        } else {
            self.cmap.missing.put(from, until, target);
        }
        Ok(())
    }

    /// Takes the code `bytes`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) under strict for a malformed range; [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) under strict past [`SPACES`] codespace ranges, else [`ErrorCode::Malformed`](crate::ErrorCode::Malformed); [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) also when the work runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as `Job::spend`.
    fn string(&mut self, job: &Job<'_>, bytes: &[u8]) -> Result<(), PdfError> {
        if self.section == Section::Other {
            return Ok(());
        }
        if !(1..=4).contains(&bytes.len()) || self.codes.len() >= 2 {
            self.codes.clear();
            return job.warn("9.7.5.4", "a range of a CMap is malformed");
        }
        self.codes.push((number(bytes), bytes.len()));
        if self.section != Section::Space || self.codes.len() < 2 {
            return Ok(());
        }
        let ends = self.codes.first().copied().zip(self.codes.last().copied());
        self.codes.clear();
        let Some(((first, length), (last, width))) = ends else {
            return Ok(());
        };
        if length != width {
            return job.warn("9.7.5.4", "a range of a CMap is malformed");
        }
        if self.cmap.spaces.len() >= SPACES {
            return Err(job.capped());
        }
        self.cmap.spaces.push(Codespace {
            high: aligned(last, width),
            length,
            low: aligned(first, length),
        });
        Ok(())
    }

    /// Uses the predefined `CMap` `name`, read with `cache`: takes its codespace and ranges
    /// (9.7.5.3).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) under strict past [`SPACES`] codespace ranges or [`RANGES`] ranges, else [`ErrorCode::Malformed`](crate::ErrorCode::Malformed); [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) also when they do not fit or the work runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as `Job::spend`.
    fn used(
        &mut self,
        job: &Job<'_>,
        cache: &mut Cache,
        name: Option<&[u8]>,
    ) -> Result<(), PdfError> {
        let found = match name {
            Some(named) => cache.cmap(job, named)?,
            None => None,
        };
        let Some(base) = found else {
            self.predefined = true;
            return Ok(());
        };
        if self.cmap.spaces.len().saturating_add(base.spaces.len()) > SPACES {
            return Err(job.capped());
        }
        self.cmap.spaces.extend_from_slice(&base.spaces);
        for (first, &(last, value)) in &base.cids.map {
            self.counted(job)?;
            self.cmap.cids.put(*first, last, value);
        }
        for (first, &(last, value)) in &base.missing.map {
            self.counted(job)?;
            self.cmap.missing.put(*first, last, value);
        }
        Ok(())
    }
}

/// A section of a `CMap`'s program.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Section {
    /// CID ranges or characters.
    Cid,
    /// Notdef ranges or characters.
    Missing,
    /// None that counts.
    Other,
    /// Codespace ranges.
    Space,
}

/// The bytes of a code of `length` from its first.
fn aligned(code: u32, length: usize) -> [u8; 4] {
    let mut bytes = [0; 4];
    for (slot, place) in bytes.iter_mut().zip((0..length).rev()) {
        let shift = u32::try_from(place).unwrap_or(0).saturating_mul(8);
        *slot = u8::try_from(code.wrapping_shr(shift) & 0xFF).unwrap_or(0);
    }
    bytes
}

/// The key of a code of `length` bytes: lengths never meet.
fn keyed(code: u32, length: usize) -> u64 {
    u64::try_from(length).unwrap_or(0).wrapping_shl(32) | u64::from(code)
}
