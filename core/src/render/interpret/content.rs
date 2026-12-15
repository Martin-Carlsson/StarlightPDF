//! Content streams as operations (ISO 32000-2:2020, 7.7.3.3, 7.8.2).

use alloc::rc::Rc;
use core::cell::RefCell;
use core::ops::ControlFlow;

use crate::overlay::{Dictionary, Object};
use crate::pull::Pull;
use crate::render::OPERATION;
use crate::render::data::{self, Resolved};
use crate::render::interpret::{Run, inline};
use crate::render::job::{self, Job};
use crate::stream::Feeder;
use crate::syntax::{Keyword, Reader, Token, is_white_space};
use crate::writer::size;
use crate::{ErrorCode, PdfError};

/// How deep operands nest, the policy permitting.
const DEPTH: u32 = 64;

/// The bytes of an operator's operands held uncounted while it runs: nesting keeps a few levels'.
const OPERANDS_LENT: usize = 0x4000;

/// Work of an operand, an item or a key: its token and holding it.
const OPERAND_WORK: u64 = 5;

/// The room past a string or name it may keep beside twice its bytes.
const SPARE: usize = 0x1000;

/// The deviation of an operation whose operands cannot be read.
pub(crate) const UNREAD: &str = "an operand is malformed";

/// The deviation of an operation that cannot run.
pub(crate) const UNRUN: &str = "an operator or its objects are malformed";

/// A stream's data that ends at damage, warned, so that what comes before it runs (7.8.2).
pub(crate) struct Ending<'run, 'doc, 'data> {
    /// The data.
    data: Box<dyn Pull + 'data>,
    /// Whether damage ended it.
    ended: bool,
    /// The render.
    job: &'run Job<'doc>,
}

impl<'run, 'doc, 'data> Ending<'run, 'doc, 'data> {
    /// `data`, ending at damage.
    pub(crate) const fn new(job: &'run Job<'doc>, data: Box<dyn Pull + 'data>) -> Self {
        Self {
            data,
            ended: false,
            job,
        }
    }
}

impl Pull for Ending<'_, '_, '_> {
    fn pass(&mut self, _count: u64) -> Result<u64, PdfError> {
        Ok(0)
    }

    fn pull(&mut self, buf: &mut [u8]) -> Result<usize, PdfError> {
        if self.ended {
            return Ok(0);
        }
        let read =
            self.job
                .tolerate(self.data.pull(buf), "7.8.2", "a content stream is damaged")?;
        self.ended = read.is_none();
        if self.ended {
            self.job.damaged.set(true);
        }
        Ok(read.unwrap_or(0))
    }
}

/// The streams a [`Joined`] reads: its own, or its caller's.
enum Items<'run> {
    /// Its own.
    Held(Resolved),
    /// Its caller's.
    Lent(&'run [Object]),
}

/// A page's content streams as one, white space between them, from so many bytes into the first;
/// where each one's data lies noted where tracked (7.8.2).
pub(crate) struct Joined<'run, 'doc> {
    /// The stream being read.
    current: Option<Box<dyn Pull + 'doc>>,
    /// The streams.
    items: Items<'run>,
    /// The render.
    job: &'run Job<'doc>,
    /// The stream after it.
    next: usize,
    /// The bytes given.
    read: u64,
    /// The bytes of the first stream not given.
    skip: u64,
    /// Where each stream's data lies.
    track: Option<&'run RefCell<Track>>,
}

impl<'run, 'doc> Joined<'run, 'doc> {
    /// The streams `items`, in order.
    pub(crate) const fn new(job: &'run Job<'doc>, items: Resolved) -> Self {
        Self::of(job, Items::Held(items), 0, None)
    }

    /// The streams `items` of `job` from `skip` bytes into the first, noted in `track` where
    /// given.
    const fn of(
        job: &'run Job<'doc>,
        items: Items<'run>,
        skip: u64,
        track: Option<&'run RefCell<Track>>,
    ) -> Self {
        Self {
            current: None,
            items,
            job,
            next: 0,
            read: 0,
            skip,
            track,
        }
    }

    /// The streams `items` from `skip` bytes into the first, noted in `track`.
    pub(crate) const fn tracked(
        job: &'run Job<'doc>,
        (items, skip): (&'run [Object], u64),
        track: &'run RefCell<Track>,
    ) -> Self {
        Self::of(job, Items::Lent(items), skip, Some(track))
    }
}

impl Pull for Joined<'_, '_> {
    fn pass(&mut self, _count: u64) -> Result<u64, PdfError> {
        Ok(0)
    }

    fn pull(&mut self, buf: &mut [u8]) -> Result<usize, PdfError> {
        if buf.is_empty() {
            return Ok(0);
        }
        let job = self.job;
        let damaged = "a content stream is damaged";
        loop {
            if let Some(data) = self.current.as_mut() {
                // Damage ends that stream, not those after it.
                let read = job.tolerate(data.pull(buf), "7.8.2", damaged)?;
                if let Some(count @ 1..) = read {
                    let dropped = usize::try_from(self.skip).unwrap_or(usize::MAX).min(count);
                    self.skip = self.skip.saturating_sub(size(dropped));
                    if dropped == count {
                        continue;
                    }
                    if dropped > 0 {
                        buf.copy_within(dropped..count, 0);
                    }
                    let given = count.saturating_sub(dropped);
                    self.read = self.read.saturating_add(size(given));
                    return Ok(given);
                }
                if read.is_none() {
                    job.damaged.set(true);
                }
                (self.current, self.skip) = (None, 0);
                if let Some(track) = self.track {
                    let spans = &mut track.borrow_mut().spans;
                    if let Some(end) = spans.last_mut().and_then(|span| span.get_mut(1)) {
                        *end = self.read;
                    }
                }
                if let Some(slot) = buf.first_mut() {
                    *slot = b'\n';
                    self.read = self.read.saturating_add(1);
                    return Ok(1);
                }
            }
            let listed = match self.items {
                Items::Held(ref found) => data::items(found.value()).unwrap_or_default(),
                Items::Lent(found) => found,
            };
            let Some(item) = listed.get(self.next).cloned() else {
                return Ok(0);
            };
            self.next = self.next.saturating_add(1);
            job.spend(1)?;
            let opened = job.tolerate(begun(job, item), "7.8.2", damaged)?;
            let unopened = opened.is_none();
            if unopened {
                job.damaged.set(true);
            }
            self.current = opened.flatten();
            if self.current.is_none() {
                self.skip = 0;
            }
            if let Some(track) = self.track {
                let mut noted = track.borrow_mut();
                noted.unopened |= unopened;
                let end = if self.current.is_some() {
                    u64::MAX
                } else {
                    self.read
                };
                noted.spans.push([self.read, end]);
            }
        }
    }
}

/// An operation a scan looks at: its name and operands, or why it cannot be read.
pub(crate) type Looked<'operation> = Result<(&'operation [u8], &'operation [Object]), PdfError>;

/// An operator's name, as much as tells it apart.
#[derive(Clone, Copy)]
pub(crate) struct Name {
    /// Its first bytes.
    bytes: [u8; 8],
    /// How many count.
    length: usize,
}

impl Name {
    /// Its bytes.
    pub(crate) fn bytes(&self) -> &[u8] {
        self.bytes.get(..self.length).unwrap_or_default()
    }

    /// The name that starts with `word`.
    fn new(word: &[u8]) -> Self {
        let mut bytes = [0; 8];
        for (slot, byte) in bytes.iter_mut().zip(word) {
            *slot = *byte;
        }
        Self {
            bytes,
            length: word.len().min(8),
        }
    }
}

/// One stream's operations.
pub(crate) struct Operations<'data> {
    /// Where the last operation starts.
    begun: u64,
    /// The bytes of the operands held.
    held: usize,
    /// The arrays and dictionaries open.
    open: u32,
    /// The tokens.
    reader: Reader<Feeder<'data>>,
    /// The bytes each operand counts.
    weights: Vec<usize>,
}

impl<'data> Operations<'data> {
    /// Where the last operation starts: its first operand, or else its operator.
    pub(crate) const fn begun(&self) -> u64 {
        self.begun
    }

    /// Passes over what is left of an inline image's entries: whether its data follows, at `ID`
    /// and one white space; else `EI` or the end came first (8.9.7).
    ///
    /// # Errors
    ///
    /// Those of reading the data, a damaged token passed over: [`ErrorCode::Malformed`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Unsupported`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
    pub(crate) fn data(&mut self, job: &Job<'_>) -> Result<bool, PdfError> {
        loop {
            job.spend(OPERAND_WORK)?;
            let token = match self.reader.next_token() {
                Ok(Some(token)) => token,
                Ok(None) => return Ok(false),
                // Each takes a byte at least.
                Err(error) if error.code() == ErrorCode::Malformed => continue,
                Err(error) => return Err(error),
            };
            let _dropped: bool = self.reader.dropped();
            if matches!(token, Token::Keyword(Keyword::Other)) {
                match self.reader.word() {
                    b"ID" => break,
                    b"EI" => return Ok(false),
                    _ => {}
                }
            }
        }
        if self
            .reader
            .lookahead(1)?
            .first()
            .is_some_and(|byte| is_white_space(*byte))
        {
            let _space: usize = self.reader.take(&mut [0])?;
        }
        Ok(true)
    }

    /// The bytes the operator's operands hold.
    pub(crate) const fn held(&self) -> usize {
        self.held
    }

    /// Counts `payload` and an object to the operator's operands.
    ///
    /// # Errors
    ///
    /// Past [`job::OPERANDS_HELD`] bytes, [`ErrorCode::LimitExceeded`] under strict, else [`ErrorCode::Malformed`]; else as [`Job::spend`]: [`ErrorCode::LimitExceeded`] when the work runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    fn hold(&mut self, job: &Job<'_>, payload: usize) -> Result<(), PdfError> {
        self.held = self
            .held
            .saturating_add(payload)
            .saturating_add(size_of::<Object>());
        if self.held > job::OPERANDS_HELD {
            return Err(job.capped());
        }
        job.spend(OPERAND_WORK)
    }

    /// An inline image's entries, read up to `ID` (8.9.7).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a key that is no name, [`ErrorCode::LimitExceeded`] under strict, else [`ErrorCode::Malformed`] for operands past a cap, else those of reading the data: [`ErrorCode::Malformed`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Unsupported`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
    pub(crate) fn image_entries(&mut self, job: &Job<'_>) -> Result<Dictionary, PdfError> {
        (self.held, self.open) = (0, 0);
        let depth = job.objects.depth_limit().min(DEPTH);
        let mut entries = Vec::new();
        loop {
            let token = self.reader.token()?;
            if matches!(token, Token::Keyword(Keyword::Other)) && self.reader.word() == b"ID" {
                return Ok(entries);
            }
            let Token::Name(key) = token else {
                return Err(job.objects.malformed());
            };
            self.hold(job, key.len())?;
            let first = self.reader.token()?;
            let value = self.value(job, first, depth)?;
            if self.reader.dropped() {
                return Err(job.capped());
            }
            entries.push((key, value));
        }
    }

    /// The tokens, for an inline image.
    pub(crate) const fn input(&mut self) -> &mut Reader<Feeder<'data>> {
        &mut self.reader
    }

    /// The operations in `data`.
    pub(crate) fn new(data: Box<dyn Pull + 'data>) -> Self {
        let mut reader = Reader::new(Feeder::new(data), 0, OPERATION);
        reader.set_content();
        reader.set_keep(true);
        reader.set_keep_limit(job::OPERANDS_HELD);
        reader.set_dropping();
        Self {
            begun: 0,
            held: 0,
            open: 0,
            reader,
            weights: Vec::new(),
        }
    }

    /// The next operator, its operands put in `operands`; `None` at the end.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for operands that cannot be read, else those of reading the data: [`ErrorCode::Malformed`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Unsupported`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
    pub(crate) fn next(
        &mut self,
        job: &Job<'_>,
        operands: &mut Vec<Object>,
    ) -> Result<Option<Name>, PdfError> {
        operands.clear();
        self.weights.clear();
        self.held = 0;
        let depth = job.objects.depth_limit().min(DEPTH);
        // Past the most operands, each replaces the oldest, here.
        let mut oldest = 0_usize;
        let mut warned = false;
        self.reader.skip_space()?;
        self.begun = self.reader.position();
        self.open = 0;
        loop {
            let token = match self.reader.next_token() {
                Ok(Some(token)) => token,
                Ok(None) => return Ok(None),
                Err(error) => return Err(self.skipped(job, operands, error)?),
            };
            match token {
                Token::Keyword(
                    Keyword::EndObj
                    | Keyword::EndStream
                    | Keyword::Obj
                    | Keyword::Other
                    | Keyword::Reference
                    | Keyword::Stream
                    | Keyword::Trailer,
                ) => {
                    operands.rotate_left(oldest);
                    return Ok(Some(Name::new(self.reader.word())));
                }
                Token::ArrayEnd | Token::DictionaryEnd => {
                    // Charged as the operator it stands for.
                    job.spend(job::OPERATOR_WORK)?;
                    job.warn("7.8.2", "a delimiter closes nothing")?;
                }
                Token::ArrayStart
                | Token::DictionaryStart
                | Token::Integer(_)
                | Token::Keyword(Keyword::False | Keyword::Null | Keyword::True)
                | Token::Name(_)
                | Token::Real(_)
                | Token::Reference(_)
                | Token::String(_) => {
                    let before = self.held;
                    let value = match self.value(job, token, depth) {
                        Ok(value) => value,
                        Err(error) => return Err(self.skipped(job, operands, error)?),
                    };
                    if self.reader.dropped() {
                        self.held = before;
                        let _dropped: Option<()> =
                            job.tolerate(Err(job.capped()), "7.8.2", job::LONG)?;
                        continue;
                    }
                    let weight = self.held.saturating_sub(before);
                    let full = operands.len() >= job::OPERANDS;
                    if full && !warned {
                        job.warn("7.8.2", "an operator has too many operands")?;
                        warned = true;
                    }
                    if full {
                        let old = self.weights.get(oldest).copied().unwrap_or(0);
                        self.held = self.held.saturating_sub(old);
                    }
                    if full
                        && let (Some(slot), Some(kept)) =
                            (operands.get_mut(oldest), self.weights.get_mut(oldest))
                    {
                        *slot = value;
                        *kept = weight;
                        let next = oldest.saturating_add(1);
                        oldest = if next < job::OPERANDS { next } else { 0 };
                    } else {
                        self.weights.push(weight);
                        operands.push(value);
                    }
                }
            }
        }
    }

    /// `error`, of an operation's operands, after the rest of the operation, its operator
    /// included, where lenient and `error` is malformed: so that the next operation follows
    /// (7.8.2). Its start stays [`Self::begun`].
    ///
    /// # Errors
    ///
    /// Those of reading on, as [`Self::data`] and [`inline::over`]: [`ErrorCode::Malformed`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Unsupported`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
    fn skipped(
        &mut self,
        job: &Job<'_>,
        operands: &mut Vec<Object>,
        error: PdfError,
    ) -> Result<PdfError, PdfError> {
        operands.clear();
        self.weights.clear();
        self.held = 0;
        if error.code() != ErrorCode::Malformed || job.objects.strict() {
            return Ok(error);
        }
        let mut open = self.open;
        loop {
            job.spend(OPERAND_WORK)?;
            let token = match self.reader.next_token() {
                Ok(Some(token)) => token,
                Ok(None) => break,
                // Each takes a byte at least.
                Err(again) if again.code() == ErrorCode::Malformed => continue,
                Err(again) => return Err(again),
            };
            let _dropped: bool = self.reader.dropped();
            match token {
                Token::ArrayStart | Token::DictionaryStart => open = open.saturating_add(1),
                Token::ArrayEnd | Token::DictionaryEnd => open = open.saturating_sub(1),
                Token::Keyword(
                    Keyword::EndObj
                    | Keyword::EndStream
                    | Keyword::Obj
                    | Keyword::Other
                    | Keyword::Reference
                    | Keyword::Stream
                    | Keyword::Trailer,
                ) if open == 0 => {
                    // An inline image it ends at is passed over too.
                    if self.reader.word() == b"BI" && self.data(job)? {
                        inline::over(job, self)?;
                    }
                    break;
                }
                Token::Integer(_)
                | Token::Keyword(_)
                | Token::Name(_)
                | Token::Real(_)
                | Token::Reference(_)
                | Token::String(_) => {}
            }
        }
        Ok(error)
    }

    /// The value that starts with `token`, nesting at most `depth` deep.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a token that starts no value, [`ErrorCode::LimitExceeded`] under strict, else [`ErrorCode::Malformed`] past `depth` or [`job::OPERANDS_HELD`] bytes, else those of reading the data: [`ErrorCode::Malformed`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Unsupported`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
    fn value(&mut self, job: &Job<'_>, token: Token, depth: u32) -> Result<Object, PdfError> {
        // What is open, for skipping it where malformed.
        match token {
            Token::ArrayStart | Token::DictionaryStart => self.open = self.open.saturating_add(1),
            Token::ArrayEnd | Token::DictionaryEnd => self.open = self.open.saturating_sub(1),
            Token::Integer(_)
            | Token::Keyword(_)
            | Token::Name(_)
            | Token::Real(_)
            | Token::Reference(_)
            | Token::String(_) => {}
        }
        self.hold(job, 0)?;
        let below = || depth.checked_sub(1).ok_or_else(|| job.capped());
        Ok(match token {
            Token::ArrayStart => {
                let inner = below()?;
                let mut items = Vec::new();
                loop {
                    let item = self.reader.token()?;
                    if item == Token::ArrayEnd {
                        self.open = self.open.saturating_sub(1);
                        break Object::Array(items);
                    }
                    items.push(self.value(job, item, inner)?);
                }
            }
            Token::DictionaryStart => {
                let inner = below()?;
                let mut entries = Vec::new();
                loop {
                    match self.reader.token()? {
                        Token::DictionaryEnd => {
                            self.open = self.open.saturating_sub(1);
                            break Object::Dictionary(entries);
                        }
                        Token::Name(read) => {
                            let key = trimmed(read);
                            self.hold(job, key.capacity())?;
                            let item = self.reader.token()?;
                            entries.push((key, self.value(job, item, inner)?));
                        }
                        Token::ArrayEnd => {
                            self.open = self.open.saturating_sub(1);
                            return Err(job.objects.malformed());
                        }
                        Token::ArrayStart | Token::DictionaryStart => {
                            self.open = self.open.saturating_add(1);
                            return Err(job.objects.malformed());
                        }
                        Token::Integer(_)
                        | Token::Keyword(_)
                        | Token::Real(_)
                        | Token::Reference(_)
                        | Token::String(_) => return Err(job.objects.malformed()),
                    }
                }
            }
            Token::Integer(value) => Object::Integer(value),
            Token::Keyword(Keyword::False) => Object::Boolean(false),
            Token::Keyword(Keyword::Null) => Object::Null,
            Token::Keyword(Keyword::True) => Object::Boolean(true),
            Token::Name(bytes) => {
                let name = trimmed(bytes);
                self.hold(job, name.capacity())?;
                Object::Name(name)
            }
            Token::Real(value) => Object::Real(value),
            Token::String(bytes) => {
                let text = trimmed(bytes);
                self.hold(job, text.capacity())?;
                Object::String(text)
            }
            Token::ArrayEnd
            | Token::DictionaryEnd
            | Token::Keyword(
                Keyword::EndObj
                | Keyword::EndStream
                | Keyword::Obj
                | Keyword::Other
                | Keyword::Reference
                | Keyword::Stream
                | Keyword::Trailer,
            )
            | Token::Reference(_) => return Err(job.objects.malformed()),
        })
    }
}

/// An operation read: its name, none at the end, or why it cannot be read.
pub(crate) type Read = Result<Option<Name>, PdfError>;

/// A walk that only looks: each operation, or why one cannot be read, given to `0`.
struct Scan<F>(F);

impl<F> Walker for Scan<F>
where
    F: FnMut(
        &mut Run<'_, '_>,
        &mut Operations<'_>,
        Looked<'_>,
    ) -> Result<ControlFlow<()>, PdfError>,
{
    const CHARGED: bool = false;

    type Stepped = Result<ControlFlow<()>, PdfError>;

    fn operation(
        &mut self,
        run: &mut Run<'_, '_>,
        operations: &mut Operations<'_>,
        named: (&[u8], &[Object]),
    ) -> Self::Stepped {
        (self.0)(run, operations, Ok(named))
    }

    fn read(
        &mut self,
        run: &mut Run<'_, '_>,
        operations: &mut Operations<'_>,
        read: Read,
    ) -> Result<ControlFlow<()>, PdfError> {
        match read {
            Ok(Some(_)) => Ok(ControlFlow::Continue(())),
            Ok(None) => Ok(ControlFlow::Break(())),
            Err(error) => (self.0)(run, operations, Err(error)),
        }
    }

    fn stepped(
        &mut self,
        _run: &mut Run<'_, '_>,
        _operations: &mut Operations<'_>,
        _name: &[u8],
        stepped: Self::Stepped,
    ) -> Result<ControlFlow<()>, PdfError> {
        stepped
    }
}

/// Where the data of each content stream a [`Joined`] read lies among the bytes it gave.
#[derive(Default)]
pub(crate) struct Track {
    /// Per stream, the offsets of its first byte and of the one after its last; the most until
    /// known.
    pub spans: Vec<[u64; 2]>,
    /// Some stream could not be opened.
    pub unopened: bool,
}

impl Track {
    /// Where the data of the stream at `place` lies; the most for an end not read, or for a stream
    /// not reached.
    pub(crate) fn span(&self, place: usize) -> [u64; 2] {
        self.spans.get(place).copied().unwrap_or([u64::MAX; 2])
    }
}

/// What a walk of content does with the operations [`drive`] reads.
pub(crate) trait Walker {
    /// Each operator is charged its work and lends its operands while it runs; a scan that only
    /// looks does neither.
    const CHARGED: bool = true;

    /// What an operation's step gives the work after it.
    type Stepped;

    /// The operation `named`, a name and operands, runs, read by `operations`, its operands lent.
    fn operation(
        &mut self,
        run: &mut Run<'_, '_>,
        operations: &mut Operations<'_>,
        named: (&[u8], &[Object]),
    ) -> Self::Stepped;

    /// An operation is `read`, `operations` past it where malformed, before one is charged:
    /// whether to go on, which at the end it does not.
    ///
    /// # Errors
    ///
    /// The error that ends the walk, which [`drive`] passes on.
    fn read(
        &mut self,
        run: &mut Run<'_, '_>,
        operations: &mut Operations<'_>,
        read: Read,
    ) -> Result<ControlFlow<()>, PdfError>;

    /// The operation `name` ran, giving `stepped`, its operands no longer lent: whether to go on.
    ///
    /// # Errors
    ///
    /// The error that ends the walk, which [`drive`] passes on.
    fn stepped(
        &mut self,
        run: &mut Run<'_, '_>,
        operations: &mut Operations<'_>,
        name: &[u8],
        stepped: Self::Stepped,
    ) -> Result<ControlFlow<()>, PdfError>;
}

/// The data of the content stream `item`; none when null.
///
/// # Errors
///
/// As [`data::resolved`] and [`data::content`]: [`ErrorCode::Malformed`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Unsupported`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
fn begun<'doc>(job: &Job<'doc>, item: Object) -> Result<Option<Box<dyn Pull + 'doc>>, PdfError> {
    let stream = data::resolved(job, item)?;
    if matches!(*stream.value(), Object::Null) {
        return Ok(None);
    }
    data::content(job, &stream).map(Some)
}

/// Reads `operations` to their end, or until `walker` stops, running each with `walker`: the one
/// loop over content (7.8.2).
///
/// # Errors
///
/// Those `walker` gives, else as [`lend`]: [`ErrorCode::LimitExceeded`] if the operands do not fit or the work runs out, [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
pub(crate) fn drive<W>(
    run: &mut Run<'_, '_>,
    operations: &mut Operations<'_>,
    walker: &mut W,
) -> Result<(), PdfError>
where
    W: Walker,
{
    let job = run.job;
    let mut operands = Vec::new();
    loop {
        let read = operations.next(job, &mut operands);
        let next = read.as_ref().ok().copied();
        if walker.read(run, operations, read)?.is_break() {
            return Ok(());
        }
        // One that cannot be read is passed over.
        let Some(found) = next else {
            continue;
        };
        let Some(name) = found else {
            return Ok(());
        };
        let lent = if W::CHARGED {
            job.spend(job::OPERATOR_WORK)?;
            lend(job, operations)?
        } else {
            None
        };
        let stepped = walker.operation(run, operations, (name.bytes(), &operands));
        drop(lent);
        if walker
            .stepped(run, operations, name.bytes(), stepped)?
            .is_break()
        {
            return Ok(());
        }
    }
}

/// What counts the operands `operations` holds past [`OPERANDS_LENT`] while alive: they stay while
/// their operator runs, and content it nests runs inside.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] if they do not fit or the work runs out, [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
pub(crate) fn lend(job: &Job<'_>, operations: &Operations<'_>) -> Result<Option<Rc<()>>, PdfError> {
    let held = operations.held();
    if held <= OPERANDS_LENT {
        return Ok(None);
    }
    let token = Rc::new(());
    job.lend(&token, u64::try_from(held).unwrap_or(u64::MAX))?;
    Ok(Some(token))
}

/// Whether to go on past `read`, passing over an operation malformed, as the renderer does.
///
/// # Errors
///
/// `read`'s error, [`ErrorCode::Malformed`] only under strict, else as [`Job::warn`]: [`ErrorCode::LimitExceeded`] when the work runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn passed(job: &Job<'_>, read: Read) -> Result<ControlFlow<()>, PdfError> {
    Ok(match job.tolerate(read, "7.8.2", UNREAD)? {
        Some(None) => ControlFlow::Break(()),
        Some(Some(_)) | None => ControlFlow::Continue(()),
    })
}

/// The operations of `data`, which ends at damage; boxed, as content nests and the stack is small
/// on WebAssembly.
pub(crate) fn read<'data>(
    job: &'data Job<'_>,
    data: Box<dyn Pull + 'data>,
) -> Box<Operations<'data>> {
    Box::new(Operations::new(Box::new(Ending::new(job, data))))
}

/// Reads `data` to its end, or until `look` stops, giving each operation, or why one cannot be
/// read, to `look`, which charges no work for it.
///
/// # Errors
///
/// Those `look` gives.
pub(crate) fn scan<F>(
    run: &mut Run<'_, '_>,
    data: Box<dyn Pull + '_>,
    look: F,
) -> Result<(), PdfError>
where
    F: FnMut(
        &mut Run<'_, '_>,
        &mut Operations<'_>,
        Looked<'_>,
    ) -> Result<ControlFlow<()>, PdfError>,
{
    let mut operations = read(run.job, data);
    drive(run, &mut operations, &mut Scan(look))
}

/// `bytes`, given up the room past them where it is more than they take: so one dropped holds
/// nothing.
fn trimmed(mut bytes: Vec<u8>) -> Vec<u8> {
    if bytes.capacity() > bytes.len().saturating_mul(2).saturating_add(SPARE) {
        bytes.shrink_to_fit();
    }
    bytes
}
