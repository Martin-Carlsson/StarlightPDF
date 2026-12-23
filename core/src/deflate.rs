//! Deflate (RFC 1951) in zlib's wrapper (RFC 1950): lazy matching along hash chains, each block
//! written stored, with fixed codes or with dynamic codes, whichever is smallest.

use crate::inflate::Adler32;
#[cfg(feature = "work-count")]
use crate::work;

/// How far the window slides.
const CHUNK: usize = 0x7000;

/// The bytes held: the window and those not yet compressed.
const FULL: usize = 0xF000;

/// The bits that index the hash tables.
const HASH: u32 = 12;

/// The bytes hashed to chain places.
const KEY: usize = 4;

/// How far back chains reach.
const LINKS: usize = 0x4000;

/// The longest match (3.2.5).
const LONGEST: usize = 258;

/// The bytes past a place its match and the next's may need.
const LOOKAHEAD: usize = 262;

/// The order code length code lengths are written in (3.2.7).
const ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

/// The shortest match (3.2.5).
const SHORTEST: usize = 3;

/// The most bytes a block's symbols take: a literal 1, a match 3.
const SPACE: usize = 0x2000;

/// zlib's level 9 while [`WORK`] lasts, its header saying so (RFC 1950, 2.2).
#[cfg(feature = "rendering")]
const THOROUGH: Effort = Effort {
    chain: 4096,
    good: 32,
    header: [0x78, 0xDA],
    lazy: 258,
    nice: 258,
    work: WORK,
};

/// The farthest a shortest match is taken from.
const TOO_FAR: usize = 0x1000;

/// zlib's level 6, its default, at a quarter of its chain, its header saying so (RFC 1950, 2.2).
const USUAL: Effort = Effort {
    chain: 32,
    good: 8,
    header: [0x78, 0x9C],
    lazy: 16,
    nice: 128,
    work: i64::MAX,
};

/// The farthest a match reaches back (3.2).
const WINDOW: usize = 0x8000;

/// How many earlier places each byte lets [`THOROUGH`] seek matches at before it takes
/// [`USUAL`]'s chain and lazy matching: about twice what [`USUAL`] spends on brief matches.
#[cfg(feature = "rendering")]
const WORK: i64 = 32;

/// Bits not yet written, the first lowest.
struct Bits {
    /// How many `value` holds.
    count: u32,
    /// The bits.
    value: u64,
}

impl Bits {
    /// Pads to the end of a byte.
    fn align(&mut self, out: &mut Vec<u8>) {
        self.push(0, self.count.wrapping_neg() & 7, out);
    }

    /// Writes the `width` bits of `value`, lowest first.
    fn push(&mut self, value: u32, width: u32, out: &mut Vec<u8>) {
        self.value |= u64::from(value).wrapping_shl(self.count);
        self.count = self.count.saturating_add(width);
        while self.count >= 8 {
            out.push(u8::try_from(self.value & 0xFF).unwrap_or_default());
            self.value = self.value.wrapping_shr(8);
            self.count = self.count.saturating_sub(8);
        }
    }
}

/// A Huffman code (3.2.2).
struct Code {
    /// Each symbol's code, its first bit lowest.
    codes: [u16; 288],
    /// Each symbol's width, 0 when it has no code.
    widths: [u8; 288],
}

impl Code {
    /// The bits of symbols used `frequencies` times.
    fn cost(&self, frequencies: &[u32]) -> u64 {
        frequencies
            .iter()
            .zip(&self.widths)
            .fold(0_u64, |sum, (&frequency, &width)| {
                sum.saturating_add(u64::from(frequency).saturating_mul(u64::from(width)))
            })
    }

    /// The fixed distance code (3.2.6).
    fn fixed_distances() -> Self {
        let mut widths = [0_u8; 288];
        for width in widths.iter_mut().take(30) {
            *width = 5;
        }
        Self::new(&widths)
    }

    /// The fixed literal/length code (3.2.6).
    fn fixed_literals() -> Self {
        let mut widths = [0_u8; 288];
        for (symbol, width) in widths.iter_mut().enumerate() {
            *width = match symbol {
                144..=255 => 9,
                256..=279 => 7,
                _ => 8,
            };
        }
        Self::new(&widths)
    }

    /// The canonical code of `widths`.
    fn new(widths: &[u8; 288]) -> Self {
        let mut counts = [0_u16; 16];
        for &width in widths {
            if width > 0
                && let Some(count) = counts.get_mut(usize::from(width))
            {
                *count = count.saturating_add(1);
            }
        }
        let mut next = [0_u16; 16];
        let mut code = 0_u16;
        for (slot, &count) in next.iter_mut().skip(1).zip(&counts) {
            code = code.wrapping_add(count).wrapping_shl(1);
            *slot = code;
        }
        let mut codes = [0_u16; 288];
        for (slot, &width) in codes.iter_mut().zip(widths) {
            if width > 0
                && let Some(following) = next.get_mut(usize::from(width))
            {
                let unused = 16_u32.saturating_sub(u32::from(width));
                *slot = following.reverse_bits().wrapping_shr(unused);
                *following = following.wrapping_add(1);
            }
        }
        Self {
            codes,
            widths: *widths,
        }
    }

    /// Writes `symbol`.
    fn put(&self, symbol: usize, bits: &mut Bits, out: &mut Vec<u8>) {
        let code = self.codes.get(symbol).copied().unwrap_or_default();
        let width = self.widths.get(symbol).copied().unwrap_or_default();
        bits.push(u32::from(code), u32::from(width), out);
    }
}

/// Bytes being compressed.
pub(crate) struct Deflate {
    /// The checksum of the input.
    adler: Adler32,
    /// A longer match at `done` than the one before it, found looking ahead.
    ahead: Option<(usize, usize)>,
    /// The last two matches' distances, the latest first; 0 for none.
    back: [usize; 2],
    /// The first byte of `held` in the block, unless it is no longer held.
    begun: Option<usize>,
    /// Bits not yet written.
    bits: Bits,
    /// How many symbols the block has.
    count: usize,
    /// How many more earlier places matches may be sought at; below 0 once overspent.
    credit: i64,
    /// How often the block uses each distance code.
    distances: [u32; 30],
    /// The first byte of `held` not compressed.
    done: usize,
    /// How hard matches are sought.
    effort: Effort,
    /// The extra bits of the block's matches.
    extra: u64,
    /// The first byte of `held` not hashed.
    hashed: usize,
    /// The last place of each hash of [`KEY`] bytes, plus 1; 0 for none.
    head: Vec<u16>,
    /// The window, then bytes not compressed.
    held: Vec<u8>,
    /// Whether each symbol of the block is a match, eight a byte, the first lowest.
    kinds: Vec<u8>,
    /// The match the block's last symbol is, and how often that symbol repeats it, when a match.
    last: Option<(usize, usize, u16)>,
    /// Each place's previous of its hash, as in `head`, by its place in the window.
    links: Vec<u16>,
    /// How often the block uses each literal/length code.
    literals: [u32; 286],
    /// The last place of each hash of [`SHORTEST`] bytes, as in `head`.
    recent: Vec<u16>,
    /// The block's symbols: each literal's byte; each match's length less 3 and distance less 1,
    /// highest byte first; or for a match repeated, how often, low byte first around 0x80.
    symbols: Vec<u8>,
    /// How many earlier places matches were sought at.
    tries: i64,
    /// Where the start of `held` falls in `links`.
    turn: usize,
}

impl Deflate {
    /// A stream begun in `out` that seeks matches as `effort` says.
    fn begin(effort: Effort, out: &mut Vec<u8>) -> Self {
        out.extend_from_slice(&effort.header);
        Self {
            adler: Adler32::new(),
            ahead: None,
            back: [0; 2],
            begun: Some(0),
            bits: Bits { count: 0, value: 0 },
            count: 0,
            credit: 0,
            distances: [0; 30],
            done: 0,
            effort,
            extra: 0,
            hashed: 0,
            head: vec![0; 1_usize << HASH],
            held: Vec::with_capacity(FULL),
            kinds: Vec::with_capacity(SPACE.wrapping_shr(3)),
            last: None,
            links: vec![0; LINKS],
            literals: ended(),
            recent: vec![0; 1_usize << HASH],
            symbols: Vec::with_capacity(SPACE),
            tries: 0,
            turn: 0,
        }
    }

    /// Writes the block, which ends at `end` of `held`, the last when `last` (3.2.3).
    fn block(&mut self, end: usize, last: bool, out: &mut Vec<u8>) {
        let literal = Code::new(&widths(&self.literals, 15));
        let distance = Code::new(&widths(&self.distances, 15));
        let header = Header::new(&literal, &distance);
        let (fixed_literal, fixed_distance) = (Code::fixed_literals(), Code::fixed_distances());
        let body = |literals: &Code, distances: &Code| {
            literals
                .cost(&self.literals)
                .saturating_add(distances.cost(&self.distances))
                .saturating_add(self.extra)
        };
        let dynamic = header.cost().saturating_add(body(&literal, &distance));
        let fixed = body(&fixed_literal, &fixed_distance);
        let padding = self.bits.count.saturating_add(3).wrapping_neg() & 7;
        let data = self
            .begun
            .and_then(|begun| self.held.get(begun..end))
            .filter(|data| {
                let stored = u64::try_from(data.len()).unwrap_or(u64::MAX);
                let bits = stored
                    .saturating_mul(8)
                    .saturating_add(u64::from(padding).saturating_add(32));
                data.len() <= 0xFFFF && bits < fixed.min(dynamic)
            });
        let final_bit = u32::from(last);
        let symbols = Symbols {
            bytes: &self.symbols,
            count: self.count,
            kinds: &self.kinds,
        };
        if let Some(stored) = data {
            let length = u32::try_from(stored.len()).unwrap_or_default();
            self.bits.push(final_bit, 3, out);
            self.bits.align(out);
            self.bits.push(length | (!length).wrapping_shl(16), 32, out);
            out.extend_from_slice(stored);
        } else if dynamic < fixed {
            self.bits.push(final_bit | 4, 3, out);
            header.write(&mut self.bits, out);
            symbols.write(&literal, &distance, &mut self.bits, out);
        } else {
            self.bits.push(final_bit | 2, 3, out);
            symbols.write(&fixed_literal, &fixed_distance, &mut self.bits, out);
        }
        self.begun = Some(end);
        self.count = 0;
        self.distances = [0; 30];
        self.extra = 0;
        self.kinds.clear();
        self.last = None;
        self.literals = ended();
        self.symbols.clear();
    }

    /// Compresses the bytes held, all of them when `last`.
    fn compress(&mut self, last: bool, out: &mut Vec<u8>) {
        let limit = if last {
            self.held.len()
        } else {
            self.held.len().saturating_sub(LOOKAHEAD)
        };
        let mut at = self.done;
        while at < limit {
            // Each byte earns credit when reached, or when a match takes it.
            self.credit = self.credit.saturating_add(self.effort.work);
            let effort = if self.credit > 0 { self.effort } else { USUAL };
            let (chain, good, lazy) = (effort.chain, effort.good, effort.lazy);
            let found = self.ahead.take().or_else(|| self.search(at, chain));
            let next = at.saturating_add(1);
            if let Some((length, distance)) = found {
                if length < lazy {
                    let budget = if length >= good {
                        chain.wrapping_shr(2)
                    } else {
                        chain
                    };
                    self.ahead = self
                        .search(next, budget)
                        .filter(|&(longer, _)| longer > length);
                }
                if self.ahead.is_none() {
                    self.record(length, distance);
                    let rest = i64::try_from(length.saturating_sub(1)).unwrap_or(i64::MAX);
                    self.credit = self
                        .credit
                        .saturating_add(rest.saturating_mul(self.effort.work));
                    // Enters only the last places of a long match.
                    if length >= lazy {
                        self.hashed = self
                            .hashed
                            .max(at.saturating_add(length).saturating_sub(KEY));
                    }
                    at = at.saturating_add(length);
                    self.spill(at, out);
                    continue;
                }
            }
            let byte = self.held.get(at).copied().unwrap_or_default();
            #[cfg(feature = "work-count")]
            work::step(1);
            self.mark(false);
            self.last = None;
            self.symbols.push(byte);
            if let Some(count) = self.literals.get_mut(usize::from(byte)) {
                *count = count.saturating_add(1);
            }
            at = next;
            self.spill(at, out);
        }
        self.done = at;
    }

    /// Ends the stream.
    pub(crate) fn finish(&mut self, out: &mut Vec<u8>) {
        self.compress(true, out);
        self.block(self.done, true, out);
        self.bits.align(out);
        out.extend_from_slice(&word(self.adler.value()));
    }

    /// Hashes each place of `held` before `end`.
    fn insert(&mut self, end: usize) {
        while self.hashed < end {
            let place = self.hashed;
            self.hashed = place.saturating_add(1);
            let entry = u16::try_from(place.saturating_add(1)).unwrap_or_default();
            let rest = self.held.get(place..).unwrap_or_default();
            let Some(slot) = rest
                .get(..SHORTEST)
                .and_then(|key| self.recent.get_mut(hash(key)))
            else {
                break;
            };
            #[cfg(feature = "work-count")]
            work::step(1);
            *slot = entry;
            let Some(head) = rest.get(..KEY).and_then(|key| self.head.get_mut(hash(key))) else {
                break;
            };
            #[cfg(feature = "work-count")]
            work::step(1);
            let before = *head;
            *head = entry;
            let link = place.wrapping_add(self.turn) & LINKS.wrapping_sub(1);
            if let Some(previous) = self.links.get_mut(link) {
                *previous = before;
            }
        }
    }

    /// Adds a symbol to the block, a match when `matched`.
    fn mark(&mut self, matched: bool) {
        let bit = u32::try_from(self.count & 7).unwrap_or_default();
        if bit == 0 {
            self.kinds.push(0);
        }
        if matched && let Some(kind) = self.kinds.last_mut() {
            *kind |= 1_u8.wrapping_shl(bit);
        }
        self.count = self.count.saturating_add(1);
    }

    /// A stream begun in `out`.
    pub(crate) fn new(out: &mut Vec<u8>) -> Self {
        Self::begin(USUAL, out)
    }

    /// Adds a match of `length` bytes, `distance` back, to the block (3.2.5).
    fn record(&mut self, length: usize, distance: usize) {
        #[cfg(feature = "work-count")]
        work::step(1);
        if self.back[0] != distance {
            self.back = [distance, self.back[0]];
        }
        let (symbol, width, _) = length_code(length);
        let (code, more, _) = distance_code(distance);
        if let Some(count) = self.literals.get_mut(symbol) {
            *count = count.saturating_add(1);
        }
        if let Some(count) = self.distances.get_mut(code) {
            *count = count.saturating_add(1);
        }
        self.extra = self
            .extra
            .saturating_add(u64::from(width.saturating_add(more)));
        let Some(times) = self
            .last
            .filter(|&(before, back, _)| (before, back) == (length, distance))
            .map(|(_, _, times)| times)
        else {
            self.mark(true);
            let back = distance.saturating_sub(1);
            self.symbols.extend_from_slice(
                &[length.saturating_sub(SHORTEST), back.wrapping_shr(8), back]
                    .map(|part| u8::try_from(part & 0xFF).unwrap_or_default()),
            );
            self.last = Some((length, distance, 0));
            return;
        };
        let again = times.checked_add(1).filter(|_| times > 0);
        if again.is_some() {
            self.symbols.truncate(self.symbols.len().saturating_sub(3));
        } else {
            self.mark(true);
        }
        let count = again.unwrap_or(1);
        self.last = Some((length, distance, count));
        self.symbols.extend_from_slice(
            &[count & 0xFF, 0x80, count.wrapping_shr(8)]
                .map(|part| u8::try_from(part).unwrap_or_default()),
        );
    }

    /// The longest match at `at` among a few likely places and `budget` chained ones: its length and distance.
    fn search(&mut self, at: usize, budget: usize) -> Option<(usize, usize)> {
        self.insert(at);
        let key = self.held.get(at..)?.get(..SHORTEST)?;
        let recent = usize::from(*self.recent.get(hash(key))?);
        self.insert(at.saturating_add(1));
        let rest = self.held.get(at..)?;
        let most = rest.len().min(LONGEST);
        let ahead = rest.get(..most)?;
        let mut best = (0_usize, 0_usize);
        let enough = most.min(self.effort.nice);
        // The last place of the first bytes' hash, and the last two matches' distances, nearest first.
        let mut first = [
            at.wrapping_sub(recent).wrapping_add(1),
            self.back[0],
            self.back[1],
        ];
        first.sort_unstable();
        for distance in first {
            let Some(near) = at
                .checked_sub(distance)
                .filter(|_| (1..WINDOW).contains(&distance) && distance != best.1 && best.0 < most)
            else {
                continue;
            };
            #[cfg(feature = "work-count")]
            work::step(1);
            if let Some(length) = longer(ahead, self.held.get(near..).unwrap_or_default(), best.0) {
                best = (length, distance);
            }
        }
        let link = at.wrapping_add(self.turn) & LINKS.wrapping_sub(1);
        let mut after = usize::from(*self.links.get(link)?);
        let had = self.credit;
        for _ in 0..budget {
            if best.0 >= enough {
                break;
            }
            self.credit = self.credit.saturating_sub(1);
            let Some((near, distance)) = after
                .checked_sub(1)
                .and_then(|near| Some((near, at.checked_sub(near)?)))
                .filter(|&(_, distance)| (1..LINKS).contains(&distance))
            else {
                break;
            };
            #[cfg(feature = "work-count")]
            work::step(1);
            let behind = self.held.get(near..).unwrap_or_default();
            if let Some(length) = longer(ahead, behind, best.0) {
                best = (length, distance);
            }
            let link_back = near.wrapping_add(self.turn) & LINKS.wrapping_sub(1);
            after = usize::from(self.links.get(link_back).copied().unwrap_or_default());
            if after > near {
                break;
            }
        }
        self.tries = self.tries.saturating_add(had.saturating_sub(self.credit));
        let (length, distance) = best;
        (length > SHORTEST || (length == SHORTEST && distance <= TOO_FAR)).then_some(best)
    }

    /// Drops the oldest bytes held.
    fn slide(&mut self) {
        self.held.copy_within(CHUNK.., 0);
        self.held.truncate(WINDOW);
        self.begun = self.begun.and_then(|begun| begun.checked_sub(CHUNK));
        self.done = self.done.saturating_sub(CHUNK);
        self.hashed = self.hashed.saturating_sub(CHUNK);
        let lowered = u16::try_from(CHUNK).unwrap_or_default();
        for place in self
            .head
            .iter_mut()
            .chain(self.links.iter_mut())
            .chain(self.recent.iter_mut())
        {
            *place = place.saturating_sub(lowered);
        }
        #[cfg(feature = "work-count")]
        work::step(
            self.head
                .len()
                .saturating_add(self.links.len())
                .saturating_add(self.recent.len())
                .div_ceil(16),
        );
        self.turn = self.turn.wrapping_add(CHUNK) & LINKS.wrapping_sub(1);
    }

    /// Writes the block, which ends at `end`, when its symbols have no room for a match.
    fn spill(&mut self, end: usize, out: &mut Vec<u8>) {
        if self.symbols.len().saturating_add(3) > SPACE {
            self.block(end, false, out);
        }
    }

    /// [`Self::new`], seeking matches harder, as zlib's level 9 while [`WORK`] lasts.
    #[cfg(feature = "rendering")]
    pub(crate) fn thorough(out: &mut Vec<u8>) -> Self {
        Self::begin(THOROUGH, out)
    }

    /// How many earlier places it sought matches at so far, about 12 ns each and most of its time
    /// but some 1 ns a byte.
    pub(crate) fn tries(&self) -> u64 {
        u64::try_from(self.tries).unwrap_or_default()
    }

    /// Takes `data`, compressing all but the bytes a match may still need.
    pub(crate) fn write(&mut self, data: &[u8], out: &mut Vec<u8>) {
        self.adler.update(data);
        let mut rest = data;
        while !rest.is_empty() {
            let room = FULL.saturating_sub(self.held.len()).min(rest.len());
            let (taken, later) = rest.split_at_checked(room).unwrap_or_default();
            self.held.extend_from_slice(taken);
            rest = later;
            self.compress(false, out);
            if self.held.len() >= FULL {
                self.slide();
            }
        }
    }
}

/// How hard matches are sought.
#[derive(Clone, Copy)]
struct Effort {
    /// The most earlier places a match is sought at.
    chain: usize,
    /// A match long enough that a longer one after it is sought at fewer places.
    good: usize,
    /// The zlib header.
    header: [u8; 2],
    /// A match long enough that no longer one after it is sought.
    lazy: usize,
    /// A match long enough to end its search.
    nice: usize,
    /// How many earlier places each byte taken lets matches be sought at.
    work: i64,
}

/// A dynamic block's codes, as its header writes them (3.2.7).
struct Header {
    /// The code length code.
    code: Code,
    /// How many of `runs` are written.
    count: usize,
    /// How many distance code lengths are written.
    distances: usize,
    /// How many code length code lengths are written.
    lengths: usize,
    /// How many literal/length code lengths are written.
    literals: usize,
    /// The code lengths, run-length coded: each symbol and its extra bits.
    runs: [(u8, u8); 316],
}

impl Header {
    /// Its bits.
    fn cost(&self) -> u64 {
        let runs = self.runs.get(..self.count).unwrap_or_default().iter().fold(
            0_u64,
            |sum, &(symbol, _)| {
                let width = self.code.widths.get(usize::from(symbol)).copied();
                sum.saturating_add(u64::from(width.unwrap_or_default()))
                    .saturating_add(u64::from(extra(symbol)))
            },
        );
        let lengths = u64::try_from(self.lengths).unwrap_or_default();
        lengths
            .saturating_mul(3)
            .saturating_add(14)
            .saturating_add(runs)
    }

    /// The header of `literal` and `distance`.
    fn new(literal: &Code, distance: &Code) -> Self {
        let literals = coded(literal.widths.get(..286).unwrap_or_default(), 257);
        let distances = coded(distance.widths.get(..30).unwrap_or_default(), 1);
        let mut runs = [(0_u8, 0_u8); 316];
        let mut count = 0_usize;
        let mut add = |symbol: u8, more: usize| {
            if let Some(slot) = runs.get_mut(count) {
                *slot = (symbol, u8::try_from(more).unwrap_or_default());
                count = count.saturating_add(1);
            }
        };
        repeats(literal.widths.get(..literals).unwrap_or_default(), &mut add);
        repeats(
            distance.widths.get(..distances).unwrap_or_default(),
            &mut add,
        );
        let mut frequencies = [0_u32; 19];
        for &(symbol, _) in runs.get(..count).unwrap_or_default() {
            if let Some(frequency) = frequencies.get_mut(usize::from(symbol)) {
                *frequency = frequency.saturating_add(1);
            }
        }
        let code = Code::new(&widths(&frequencies, 7));
        let lengths = ORDER
            .iter()
            .rposition(|&slot| code.widths.get(slot).is_some_and(|&width| width > 0))
            .map_or(0, |found| found.saturating_add(1))
            .max(4);
        Self {
            code,
            count,
            distances,
            lengths,
            literals,
            runs,
        }
    }

    /// Writes it.
    fn write(&self, bits: &mut Bits, out: &mut Vec<u8>) {
        let counted = |value: usize, least: usize| {
            u32::try_from(value.saturating_sub(least)).unwrap_or_default()
        };
        bits.push(counted(self.literals, 257), 5, out);
        bits.push(counted(self.distances, 1), 5, out);
        bits.push(counted(self.lengths, 4), 4, out);
        for &slot in ORDER.iter().take(self.lengths) {
            let width = self.code.widths.get(slot).copied().unwrap_or_default();
            bits.push(u32::from(width), 3, out);
        }
        for &(symbol, more) in self.runs.get(..self.count).unwrap_or_default() {
            self.code.put(usize::from(symbol), bits, out);
            bits.push(u32::from(more), u32::from(extra(symbol)), out);
        }
    }
}

/// A block's symbols.
struct Symbols<'block> {
    /// Their bytes.
    bytes: &'block [u8],
    /// How many there are.
    count: usize,
    /// Whether each is a match.
    kinds: &'block [u8],
}

impl Symbols<'_> {
    /// Writes them with `literal` and `distance`, then the block's end.
    fn write(&self, literal: &Code, distance: &Code, bits: &mut Bits, out: &mut Vec<u8>) {
        let mut bytes = self.bytes.iter().copied();
        let mut previous = (0_usize, 0_usize);
        for index in 0..self.count {
            let bit = u32::try_from(index & 7).unwrap_or_default();
            let kind = self
                .kinds
                .get(index.wrapping_shr(3))
                .copied()
                .unwrap_or_default();
            let first = usize::from(bytes.next().unwrap_or_default());
            if kind.wrapping_shr(bit) & 1 == 0 {
                literal.put(first, bits, out);
                continue;
            }
            let high = usize::from(bytes.next().unwrap_or_default());
            let low = usize::from(bytes.next().unwrap_or_default());
            let times = if high & 0x80 == 0 {
                previous = (first.saturating_add(SHORTEST), high.wrapping_shl(8) | low);
                1
            } else {
                low.wrapping_shl(8) | first
            };
            let (symbol, width, value) = length_code(previous.0);
            let (code, more, rest) = distance_code(previous.1.saturating_add(1));
            for _ in 0..times {
                literal.put(symbol, bits, out);
                bits.push(value, width, out);
                distance.put(code, bits, out);
                bits.push(rest, more, out);
            }
        }
        literal.put(256, bits, out);
    }
}

/// How many of `widths` are written: through the last not 0, at least `least`.
fn coded(widths: &[u8], least: usize) -> usize {
    widths
        .iter()
        .rposition(|&width| width > 0)
        .map_or(0, |last| last.saturating_add(1))
        .max(least)
}

/// How many leading bytes the two share.
fn common(left: &[u8], right: &[u8]) -> usize {
    let (wide, narrow) = (left.as_chunks::<16>().0, right.as_chunks::<16>().0);
    let same = wide
        .iter()
        .zip(narrow)
        .take_while(|&(one, other)| one == other)
        .count()
        .saturating_mul(16);
    let rest = left.iter().zip(right).skip(same);
    let length = same.saturating_add(rest.take_while(|&(one, other)| one == other).count());
    #[cfg(feature = "work-count")]
    work::step(
        length
            .saturating_add(1)
            .min(left.len().min(right.len()))
            .div_ceil(16),
    );
    length
}

/// How many of `sorted` leaves, least used first, a Huffman code at most `limit` bits long
/// gives each width.
fn depths(sorted: &[(u32, usize)], limit: u32) -> [usize; 16] {
    let used = sorted.len();
    let mut weights = [0_u32; 288];
    let mut parents = [0_usize; 288];
    let mut uppers = [0_usize; 288];
    let (mut leaf, mut node) = (0_usize, 0_usize);
    for made in 0..used.saturating_sub(1) {
        let mut sum = 0_u32;
        for _ in 0_u8..2 {
            let light = sorted.get(leaf).map(|&(weight, _)| weight);
            let inner = weights.get(node).copied().filter(|_| node < made);
            if light.is_some_and(|weight| inner.is_none_or(|other| weight <= other)) {
                sum = sum.saturating_add(light.unwrap_or_default());
                if let Some(upper) = uppers.get_mut(leaf) {
                    *upper = made;
                }
                leaf = leaf.saturating_add(1);
            } else {
                sum = sum.saturating_add(inner.unwrap_or_default());
                if let Some(parent) = parents.get_mut(node) {
                    *parent = made;
                }
                node = node.saturating_add(1);
            }
        }
        if let Some(weight) = weights.get_mut(made) {
            *weight = sum;
        }
    }
    let mut levels = [0_usize; 288];
    for index in (0..used.saturating_sub(2)).rev() {
        let above = parents.get(index).and_then(|&parent| levels.get(parent));
        let level = above.copied().unwrap_or_default().saturating_add(1);
        if let Some(slot) = levels.get_mut(index) {
            *slot = level;
        }
    }
    let top = usize::try_from(limit).unwrap_or_default();
    let mut counts = [0_usize; 16];
    for &upper in uppers.get(..used).unwrap_or_default() {
        let level = levels.get(upper).copied().unwrap_or_default();
        if let Some(count) = counts.get_mut(level.saturating_add(1).min(top)) {
            *count = count.saturating_add(1);
        }
    }
    let mut total = counts
        .iter()
        .enumerate()
        .skip(1)
        .fold(0_usize, |sum, (width, &count)| {
            let shift = limit.saturating_sub(u32::try_from(width).unwrap_or_default());
            sum.saturating_add(count.wrapping_shl(shift))
        });
    while total > 1_usize.wrapping_shl(limit) {
        if let Some(count) = counts.get_mut(top) {
            *count = count.saturating_sub(1);
        }
        let split = (1..top)
            .rev()
            .find(|&width| counts.get(width).is_some_and(|&count| count > 0));
        if let Some(width) = split {
            if let Some(count) = counts.get_mut(width) {
                *count = count.saturating_sub(1);
            }
            if let Some(count) = counts.get_mut(width.saturating_add(1)) {
                *count = count.saturating_add(2);
            }
        }
        total = total.saturating_sub(1);
    }
    counts
}

/// A distance's code, and its extra bits' width and value (3.2.5).
fn distance_code(distance: usize) -> (usize, u32, u32) {
    let back = u32::try_from(distance.saturating_sub(1)).unwrap_or_default();
    if back < 4 {
        return (usize::try_from(back).unwrap_or_default(), 0, 0);
    }
    let width = back.ilog2().saturating_sub(1);
    let code = width
        .saturating_mul(2)
        .saturating_add(back.wrapping_shr(width));
    (
        usize::try_from(code).unwrap_or_default(),
        width,
        lowest(back, width),
    )
}

/// The literal/length counts of an empty block: its end alone (3.2.5).
fn ended() -> [u32; 286] {
    let mut counts = [0; 286];
    if let Some(end) = counts.get_mut(256) {
        *end = 1;
    }
    counts
}

/// The extra bits of a code length symbol (3.2.7).
const fn extra(symbol: u8) -> u8 {
    match symbol {
        16 => 2,
        17 => 3,
        18 => 7,
        _ => 0,
    }
}

/// The hash of `key`, at most 4 bytes.
fn hash(key: &[u8]) -> usize {
    let value = key
        .iter()
        .fold(0_u32, |sum, byte| sum.wrapping_shl(8) | u32::from(*byte));
    let mixed = value.wrapping_mul(0x9E37_79B1);
    usize::try_from(mixed.wrapping_shr(32_u32.saturating_sub(HASH))).unwrap_or_default()
}

/// A match length's symbol, and its extra bits' width and value (3.2.5).
fn length_code(length: usize) -> (usize, u32, u32) {
    let over = u32::try_from(length.saturating_sub(SHORTEST)).unwrap_or_default();
    if length >= LONGEST {
        return (285, 0, 0);
    }
    if over < 8 {
        return (
            usize::try_from(over.saturating_add(257)).unwrap_or_default(),
            0,
            0,
        );
    }
    let width = over.ilog2().saturating_sub(2);
    let symbol = width
        .saturating_mul(4)
        .saturating_add(257)
        .saturating_add(over.wrapping_shr(width));
    (
        usize::try_from(symbol).unwrap_or_default(),
        width,
        lowest(over, width),
    )
}

/// How many leading bytes `ahead` and `behind` share, where more than `best`.
fn longer(ahead: &[u8], behind: &[u8], best: usize) -> Option<usize> {
    if behind.get(best) != ahead.get(best) {
        return None;
    }
    let length = common(ahead, behind);
    (length > best).then_some(length)
}

/// The `width` lowest bits of `value`.
pub(crate) const fn lowest(value: u32, width: u32) -> u32 {
    value & 1_u32.wrapping_shl(width).saturating_sub(1)
}

/// Gives `add` each run-length coded symbol of `widths` and its extra bits (3.2.7).
fn repeats(widths: &[u8], add: &mut dyn FnMut(u8, usize)) {
    let mut index = 0_usize;
    while let Some(&width) = widths.get(index) {
        let run = widths
            .get(index..)
            .unwrap_or_default()
            .iter()
            .take_while(|&&other| other == width)
            .count();
        index = index.saturating_add(run);
        let mut left = run;
        if width == 0 {
            while left >= 11 {
                let taken = left.min(138);
                add(18, taken.saturating_sub(11));
                left = left.saturating_sub(taken);
            }
            if left >= 3 {
                add(17, left.saturating_sub(3));
                left = 0;
            }
        } else {
            add(width, 0);
            left = left.saturating_sub(1);
            while left >= 3 {
                let taken = left.min(6);
                add(16, taken.saturating_sub(3));
                left = left.saturating_sub(taken);
            }
        }
        for _ in 0..left {
            add(width, 0);
        }
    }
}

/// The widths of a code at most `limit` bits long for symbols used `frequencies` times, at least
/// two coded so that it is complete (3.2.2).
fn widths(frequencies: &[u32], limit: u32) -> [u8; 288] {
    let mut leaves = [(0_u32, 0_usize); 288];
    let mut used = 0_usize;
    let coded_already = frequencies
        .iter()
        .filter(|&&frequency| frequency > 0)
        .count();
    let mut missing = 2_usize.saturating_sub(coded_already);
    for (symbol, &frequency) in frequencies.iter().enumerate() {
        let weight = if frequency == 0 && missing > 0 {
            missing = missing.saturating_sub(1);
            1
        } else {
            frequency
        };
        if let Some(leaf) = leaves.get_mut(used).filter(|_| weight > 0) {
            *leaf = (weight, symbol);
            used = used.saturating_add(1);
        }
    }
    let sorted = leaves.get_mut(..used).unwrap_or_default();
    sorted.sort_unstable();
    let counts = depths(sorted, limit);
    let mut found = [0_u8; 288];
    let mut order = sorted.iter();
    for (width, &count) in counts.iter().enumerate().rev() {
        for _ in 0..count {
            if let Some(slot) = order.next().and_then(|&(_, symbol)| found.get_mut(symbol)) {
                *slot = u8::try_from(width).unwrap_or_default();
            }
        }
    }
    found
}

/// The bytes of `value`, highest first.
pub(crate) fn word(value: u32) -> [u8; 4] {
    [24_u32, 16, 8, 0]
        .map(|shift| u8::try_from(value.wrapping_shr(shift) & 0xFF).unwrap_or_default())
}
