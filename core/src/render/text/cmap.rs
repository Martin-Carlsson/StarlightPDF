//! Embedded and supplied `CMaps` and maps of ranges (ISO 32000-2:2020, 9.7.5, 9.7.6).

use alloc::collections::BTreeMap;
use core::mem;

use crate::PdfError;
use crate::input::Reads;
use crate::overlay::Object;
use crate::pull::number;
use crate::render::OPERATION;
use crate::render::data::{self, Resolved};
use crate::render::interpret::Run;
use crate::render::job::{self, Job};
use crate::stream::Feeder;
use crate::syntax::{Input, Reader, Token};

/// How far `UseCMap` nests.
const DEPTH: u8 = 8;

/// The bytes a range takes.
pub(super) const RANGE: u64 = 64;

/// The most ranges of a `CMap` and those it uses.
const RANGES: u64 = 0x4_0000;

/// Work of putting a range in a map, which may split others.
const RANGE_WORK: u64 = 64;

/// Work of holding a range against a text.
const SEEK_WORK: u64 = 2;

/// The most codespace ranges, as each code is held against all.
const SPACES: usize = 256;

/// The longest text a code maps to, in bytes (9.10.3).
const TEXT: usize = 512;

/// Work of a token.
const TOKEN_WORK: u64 = 6;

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
    /// `ToUnicode`'s text by code: the code its range starts at, and where in `units` (9.10.3).
    texts: Ranges<(u64, usize, usize)>,
    /// The UTF-16 code units of the texts.
    units: Vec<u16>,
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
            .saturating_add(self.texts.bytes())
            .saturating_add(
                u64::try_from(self.units.capacity())
                    .unwrap_or(u64::MAX)
                    .saturating_mul(2),
            )
    }

    /// The keys whose text is `wanted`, ascending: found in each range, not by going through it
    /// (9.10.3).
    pub(super) fn codes(&self, wanted: &[u16]) -> impl Iterator<Item = u64> {
        self.texts
            .map
            .iter()
            .filter_map(|(first, &(last, (origin, start, length)))| {
                let units = self.units.get(start..start.saturating_add(length))?;
                let ((base, before), (end, lead)) = (units.split_last()?, wanted.split_last()?);
                if before != lead {
                    return None;
                }
                // The last unit counts up modulo 65,536.
                let step = u64::from(end.wrapping_sub(*base));
                let past = origin.wrapping_add(step).wrapping_sub(*first) & 0xFFFF;
                Some((first.saturating_add(past)..=last).step_by(0x1_0000))
            })
            .flatten()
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

    /// The predefined `CMap` `name`; `None` when it is not Identity-H or Identity-V (9.7.5.2).
    fn identity(name: &[u8]) -> Option<Self> {
        let vertical = match name {
            b"Identity-H" => false,
            b"Identity-V" => true,
            _ => return None,
        };
        let mut cmap = Self::default();
        cmap.identify(vertical);
        Some(cmap)
    }

    /// Whether it writes downwards.
    pub(super) const fn is_vertical(&self) -> bool {
        self.vertical
    }

    /// Whether the code `bytes` is in the codespace and has a CID (9.7.6.2, 9.7.6.3).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) when the work runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as `Job::spend`.
    pub(super) fn maps(&self, job: &Job<'_>, bytes: &[u8]) -> Result<bool, PdfError> {
        job.spend(u64::try_from(self.spaces.len()).unwrap_or(u64::MAX))?;
        let length = bytes.len();
        let whole = |space: &Codespace| space.length == length && space.matched(bytes) == length;
        let code = keyed(number(bytes), length);
        Ok(self.spaces.iter().any(whole) && self.cids.find(code).is_some())
    }

    /// The predefined `CMap` `name`, Identity-H, Identity-V or one supplied, as
    /// [`Cmap::supplied`] `below`; `None` for another (9.7.5.2).
    ///
    /// # Errors
    ///
    /// As [`Cmap::supplied`]: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed), [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded), [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded), [`ErrorCode::Io`](crate::ErrorCode::Io), [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
    pub(super) fn named(
        job: &Job<'_>,
        name: &[u8],
        below: (u8, u64),
    ) -> Result<Option<Self>, PdfError> {
        Self::identity(name).map_or_else(|| Self::supplied(job, name, below), |cmap| Ok(Some(cmap)))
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
            let matched = space.matched(bytes);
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
        let Some(mut cmap) = Self::used(run, stream, 0, Kind::Encoding)? else {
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

    /// The work of [`Cmap::codes`].
    pub(super) fn sought(&self) -> u64 {
        let ranges = u64::try_from(self.texts.map.len()).unwrap_or(u64::MAX);
        ranges.saturating_mul(SEEK_WORK)
    }

    /// The file supplied as `name`, `depth` down, with `held` bytes held above it, over those it
    /// uses; `None` when it or one it uses is not supplied.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed), strict or not, when it is no `CMap`, and under strict for a damaged one; [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past [`DEPTH`] levels, a limit or the work, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Io`](crate::ErrorCode::Io) when the file cannot be read, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as `Job::spend`.
    fn supplied(
        job: &Job<'_>,
        name: &[u8],
        (depth, held): (u8, u64),
    ) -> Result<Option<Self>, PdfError> {
        let Some(source) = job.objects.cmap(name) else {
            return Ok(None);
        };
        if depth >= DEPTH {
            return Err(job.limit());
        }
        let mut reading = Reading::new(false, Kind::Encoding, (depth, held));
        let input = Supplied {
            job,
            reads: Reads::new(source, job.objects.work()),
        };
        let read = reading.all(job, input);
        let _read: Option<()> = job.tolerate(read, "9.7.5.3", "a CMap is damaged")?;
        if reading.predefined {
            return Ok(None);
        }
        if reading.cmap.spaces.is_empty() {
            // Not a CMap: no warning, so that nothing tolerates it.
            job.refused.set(true);
            return Err(job.objects.malformed());
        }
        Ok(Some(reading.cmap))
    }

    /// The text of the code `bytes`, as a `ToUnicode` `CMap` maps it; none where it does not
    /// (9.10.3).
    pub(super) fn text(&self, bytes: &[u8]) -> Option<String> {
        let code = keyed(number(bytes), bytes.len());
        let (origin, start, length) = self.texts.find(code)?;
        let mut units = self
            .units
            .get(start..start.saturating_add(length))?
            .to_vec();
        // A range's last byte counts up.
        let step = u16::try_from(code.saturating_sub(origin) & 0xFFFF).unwrap_or(0);
        if let Some(last) = units.last_mut() {
            *last = last.wrapping_add(step);
        }
        Some(
            char::decode_utf16(units)
                .map(|unit| unit.unwrap_or(char::REPLACEMENT_CHARACTER))
                .collect(),
        )
    }

    /// The `ToUnicode` `CMap` in `stream`; `None` when it uses one not known (9.10.3).
    ///
    /// # Errors
    ///
    /// As [`Cmap::read`].
    pub(super) fn unicode(
        run: &mut Run<'_, '_>,
        stream: &Resolved,
    ) -> Result<Option<Self>, PdfError> {
        Self::used(run, stream, 0, Kind::Unicode)
    }

    /// The bytes of the code of `key`, from the first, and their count.
    pub(super) fn unkeyed(key: u64) -> ([u8; 4], usize) {
        let length = usize::try_from(key >> 32_u32).unwrap_or(0);
        let code = u32::try_from(key & 0xFFFF_FFFF).unwrap_or(0);
        (aligned(code, length), length)
    }

    /// The `CMap` in `stream` over those it uses, `depth` down; as `kind` reads it.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) under strict past [`DEPTH`] levels of `UseCMap`; [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object or, under strict, a damaged `CMap`, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter, [`ErrorCode::Io`](crate::ErrorCode::Io) when the file cannot be read, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as `Job::spend`.
    fn used(
        run: &mut Run<'_, '_>,
        stream: &Resolved,
        depth: u8,
        kind: Kind,
    ) -> Result<Option<Self>, PdfError> {
        let job = run.job;
        let owner = stream.value();
        let base = data::entry(job, owner, b"UseCMap")?;
        let mut reading = Reading::new(true, kind, (depth, 0));
        if let Some(name) = data::name(base.value()) {
            reading.used(job, Some(name))?;
            if reading.predefined {
                return Ok(None);
            }
        } else if matches!(*base.value(), Object::Stream(..)) && depth.saturating_add(1) < DEPTH {
            let Some(below) = Self::used(run, &base, depth.saturating_add(1), kind)? else {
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
        let read = reading.all(job, Feeder::new(input));
        let clause = match kind {
            Kind::Encoding => "9.7.5.3",
            Kind::Unicode => "9.10.3",
        };
        let _read: Option<()> = job.tolerate(read, clause, "a CMap is damaged")?;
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

impl Codespace {
    /// How many of the bytes that start `bytes` it holds.
    fn matched(&self, bytes: &[u8]) -> usize {
        bytes
            .iter()
            .take(self.length)
            .zip(self.low.iter().zip(&self.high))
            .take_while(|pair| (*pair.1.0..=*pair.1.1).contains(pair.0))
            .count()
    }
}

/// What a `CMap` maps codes to.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Kind {
    /// CIDs: an encoding (9.7.5).
    Encoding,
    /// Text: `ToUnicode` (9.10.3).
    Unicode,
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
    /// The codes before a CID, a text or in a codespace range.
    codes: Vec<(u32, usize)>,
    /// The levels of `UseCMap` above.
    depth: u8,
    /// The bytes the readings above hold.
    held: u64,
    /// What it reads.
    kind: Kind,
    /// In a `bfrange` array, the key of the next code and of the last.
    listing: Option<(u64, u64)>,
    /// Whether the token just read is a name, which [`Reader::named`] gives.
    named: bool,
    /// It uses a predefined `CMap` other than Identity.
    predefined: bool,
    /// The section.
    section: Section,
}

impl Reading {
    /// Reads the program in `input` to its end.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for damaged syntax or, under strict, a malformed range, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as `Job::spend`, and the errors of `input`.
    fn all<I>(&mut self, job: &Job<'_>, input: I) -> Result<(), PdfError>
    where
        I: Input,
    {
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
                Token::Keyword(_) => self.keyword(job, reader.word(), name)?,
                Token::Name(_) => {
                    self.named = true;
                    // A text is a string.
                    if matches!(self.section, Section::Text | Section::Texts) {
                        self.codes.clear();
                    }
                }
                Token::Integer(value) => {
                    if name == Some(b"WMode".as_slice()) {
                        self.cmap.vertical = value == 1;
                    } else {
                        self.number(job, value)?;
                    }
                }
                Token::String(bytes) => self.string(job, &bytes)?,
                Token::ArrayStart => self.array(job, true)?,
                Token::ArrayEnd => self.array(job, false)?,
                Token::DictionaryEnd
                | Token::DictionaryStart
                | Token::Real(_)
                | Token::Reference(_) => {}
            }
        }
        Ok(())
    }

    /// Begins a `bfrange` array where `start`, after its codes; else ends one (9.10.3).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) under strict for malformed codes; [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) when the work runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as `Job::spend`.
    fn array(&mut self, job: &Job<'_>, start: bool) -> Result<(), PdfError> {
        self.listing = None;
        if !start || self.section != Section::Texts {
            return Ok(());
        }
        let ends = self.codes.first().copied().zip(self.codes.last().copied());
        let taken = mem::take(&mut self.codes).len();
        match ends {
            Some(((first, length), (last, width)))
                if taken == 2 && length == width && first <= last =>
            {
                self.listing = Some((keyed(first, length), keyed(last, width)));
                Ok(())
            }
            _ => job.warn("9.10.3", "a range of a CMap is malformed"),
        }
    }

    /// Counts one range more and takes its work; fails unless two map entries more fit beside
    /// all that is held, above too, as a range may split another.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) under strict past [`RANGES`] ranges, else [`ErrorCode::Malformed`](crate::ErrorCode::Malformed); [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) also when they do not fit or the work runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as `Job::spend`.
    fn counted(&mut self, job: &Job<'_>) -> Result<(), PdfError> {
        self.counted_with(job, 0)
    }

    /// As [`Reading::counted`], with `more` bytes beside.
    ///
    /// # Errors
    ///
    /// As [`Reading::counted`].
    fn counted_with(&mut self, job: &Job<'_>, more: u64) -> Result<(), PdfError> {
        self.cmap.count = self.cmap.count.saturating_add(1);
        if self.cmap.count > RANGES {
            return Err(job.capped());
        }
        let needed = self
            .cmap
            .bytes()
            .saturating_add(self.held)
            .saturating_add(RANGE.saturating_mul(2));
        job.fits(needed.saturating_add(more))?;
        job.spend(RANGE_WORK)
    }

    /// Takes the keyword that starts with `word`, after `name`.
    ///
    /// # Errors
    ///
    /// As [`Reading::used`] for `usecmap`: [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) under strict past the ranges kept, else [`ErrorCode::Malformed`](crate::ErrorCode::Malformed); [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) also when they do not fit or the work runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as `Job::spend`.
    fn keyword(&mut self, job: &Job<'_>, word: &[u8], name: Option<&[u8]>) -> Result<(), PdfError> {
        // The reader keeps eight bytes of it; the operands tell a range from a character.
        self.section = match word {
            b"beginbfc" if self.kind == Kind::Unicode => Section::Text,
            b"beginbfr" if self.kind == Kind::Unicode => Section::Texts,
            b"begincid" => Section::Cid,
            b"begincod" => Section::Space,
            b"beginnot" => Section::Missing,
            b"usecmap" => {
                if !self.based {
                    self.used(job, name)?;
                }
                Section::Other
            }
            _ if word.starts_with(b"begin") || word.starts_with(b"end") => Section::Other,
            _ => return Ok(()),
        };
        self.codes.clear();
        self.listing = None;
        Ok(())
    }

    /// Takes `bytes`, a code of a `bfchar` or `bfrange`, or the text of those before (9.10.3).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) under strict for a malformed range, else as [`Reading::counted`]: [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) under strict past [`RANGES`] ranges, else [`ErrorCode::Malformed`](crate::ErrorCode::Malformed); [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) also when they do not fit or the work runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as `Job::spend`.
    fn mapped(&mut self, job: &Job<'_>, bytes: &[u8]) -> Result<(), PdfError> {
        if let Some((next, last)) = self.listing {
            if next > last {
                self.listing = None;
                return job.warn("9.10.3", "a range of a CMap is malformed");
            }
            self.listing = Some((next.saturating_add(1), last));
            return self.text(job, (next, next), bytes);
        }
        let wanted = if self.section == Section::Text { 1 } else { 2 };
        if self.codes.len() < wanted {
            if !(1..=4).contains(&bytes.len()) {
                self.codes.clear();
                return job.warn("9.10.3", "a range of a CMap is malformed");
            }
            self.codes.push((number(bytes), bytes.len()));
            return Ok(());
        }
        let ends = self.codes.first().copied().zip(self.codes.last().copied());
        self.codes.clear();
        match ends {
            Some(((first, length), (last, width))) if length == width && first <= last => {
                self.text(job, (keyed(first, length), keyed(last, width)), bytes)
            }
            _ => job.warn("9.10.3", "a range of a CMap is malformed"),
        }
    }

    /// A reading of nothing yet of a `kind` `CMap`, `depth` down, with `held` bytes held above
    /// it; `based` where the dictionary names the `CMap` used.
    fn new(based: bool, kind: Kind, (depth, held): (u8, u64)) -> Self {
        Self {
            based,
            cmap: Cmap::default(),
            codes: Vec::new(),
            depth,
            held,
            kind,
            listing: None,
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
        match self.section {
            Section::Other => return Ok(()),
            Section::Text | Section::Texts => return self.mapped(job, bytes),
            Section::Cid | Section::Missing | Section::Space => {}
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

    /// Maps the codes `first` to `last`, keys, to the UTF-16BE text `bytes` (9.10.3).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) under strict for a malformed text, else as [`Reading::counted`]: [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) under strict past [`RANGES`] ranges, else [`ErrorCode::Malformed`](crate::ErrorCode::Malformed); [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) also when they do not fit or the work runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as `Job::spend`.
    fn text(
        &mut self,
        job: &Job<'_>,
        (first, last): (u64, u64),
        bytes: &[u8],
    ) -> Result<(), PdfError> {
        if bytes.len() > TEXT || !bytes.len().is_multiple_of(2) {
            return job.warn("9.10.3", "a text of a CMap is malformed");
        }
        self.counted_with(job, u64::try_from(bytes.len()).unwrap_or(u64::MAX))?;
        let start = self.cmap.units.len();
        for pair in bytes.as_chunks::<2>().0 {
            self.cmap
                .units
                .push(u16::try_from(number(pair)).unwrap_or_default());
        }
        let length = self.cmap.units.len().saturating_sub(start);
        self.cmap.texts.put(first, last, (first, start, length));
        Ok(())
    }

    /// Uses `name`, Identity-H, Identity-V or, in an encoding, one supplied: takes its codespace
    /// and ranges; another is predefined (9.7.5.3).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) under strict past [`SPACES`] codespace ranges or [`RANGES`] ranges, else [`ErrorCode::Malformed`](crate::ErrorCode::Malformed); [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) also when they do not fit or the work runs out; as [`Cmap::named`]: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed), [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded), [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded), [`ErrorCode::Io`](crate::ErrorCode::Io), [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
    fn used(&mut self, job: &Job<'_>, name: Option<&[u8]>) -> Result<(), PdfError> {
        let below = (
            self.depth.saturating_add(1),
            self.held.saturating_add(self.cmap.bytes()),
        );
        let found = match (name, self.kind) {
            (Some(named), Kind::Encoding) => Cmap::named(job, named, below)?,
            // A supplied file maps to CIDs, not text.
            (Some(named), Kind::Unicode) => Cmap::identity(named),
            (None, _) => None,
        };
        let Some(base) = found else {
            self.predefined = true;
            return Ok(());
        };
        if self.cmap.spaces.len().saturating_add(base.spaces.len()) > SPACES {
            return Err(job.capped());
        }
        self.cmap.spaces.extend_from_slice(&base.spaces);
        let size = base.bytes();
        for (first, &(last, value)) in &base.cids.map {
            self.counted_with(job, size)?;
            self.cmap.cids.put(*first, last, value);
        }
        for (first, &(last, value)) in &base.missing.map {
            self.counted_with(job, size)?;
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
    /// `bfchar`.
    Text,
    /// `bfrange`.
    Texts,
}

/// A supplied `CMap` file, its bytes taken as work as an embedded one's.
struct Supplied<'job, 'doc> {
    /// The job.
    job: &'job Job<'doc>,
    /// The file.
    reads: Reads<'doc>,
}

impl Input for Supplied<'_, '_> {
    fn fill(
        &mut self,
        offset: u64,
        buffer: &mut [u8],
        operation: &'static str,
    ) -> Result<usize, PdfError> {
        let count = self.reads.read(offset, buffer, operation)?;
        self.job.spend(u64::try_from(count).unwrap_or(u64::MAX))?;
        Ok(count)
    }

    fn in_source(&self) -> bool {
        false
    }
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
