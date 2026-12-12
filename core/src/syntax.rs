//! Tokens and objects read from bytes, and objects written in canonical syntax
//! (ISO 32000-2:2020, 7.2 and 7.3).

use core::ops::Range;
use core::str::from_utf8;

use crate::input::Reads;
use crate::limits::Ledger;
use crate::objects::ObjectId;
use crate::stream::Feeder;
use crate::{ErrorCode, PdfError};

/// Bytes read at a time.
const CHUNK: usize = 512;

/// The most bytes [`Reader::lookahead`] gives.
#[cfg(feature = "rendering")]
const LOOKAHEAD: usize = 256;

/// Bytes [`Reader::named`] keeps.
#[cfg(feature = "rendering")]
pub(crate) const NAMED: usize = 16;

/// Bytes kept of a name read in passing; longer names keep one more, so match no key.
const NAME_LIMIT: usize = 127;

/// Bytes of a number or keyword; longer ones are [`ErrorCode::Malformed`] outside content.
const RUN_LIMIT: usize = 255;

/// Bytes [`Reader::word`] keeps.
#[cfg(feature = "rendering")]
const WORD: usize = 8;

/// Where a direct object starts, in the source or in an object stream's decoded data.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct At {
    /// The offset of its first byte.
    offset: u64,
    /// The object stream holding it, by object number; none in the source.
    packed: Option<u32>,
}

impl At {
    /// A place in the source or, with `packed`, in that object stream's data.
    pub(crate) const fn new(offset: u64, packed: Option<u32>) -> Self {
        Self { offset, packed }
    }

    /// The offset of its first byte.
    pub(crate) const fn offset(self) -> u64 {
        self.offset
    }

    /// The object stream holding it.
    pub(crate) const fn packed(self) -> Option<u32> {
        self.packed
    }
}

/// A container being skipped or written.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Frame {
    /// An array.
    Array,
    /// A dictionary awaiting a key.
    Key,
    /// A dictionary awaiting a value.
    Value,
}

/// Bytes at an offset.
pub(crate) trait Input {
    /// Fills `buffer` from `offset`, stopping early at the end; returns the count read.
    ///
    /// # Errors
    ///
    /// Whatever the bytes' source fails with; `operation` names the operation.
    fn fill(
        &mut self,
        offset: u64,
        buffer: &mut [u8],
        operation: &'static str,
    ) -> Result<usize, PdfError>;

    /// Whether its offsets are the source's: not those of decoded data.
    fn in_source(&self) -> bool;
}

/// A keyword the library tells apart (ISO 32000-2:2020, 7.3).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Keyword {
    /// `endobj`.
    EndObj,
    /// `endstream`.
    EndStream,
    /// `false`.
    False,
    /// `null`.
    Null,
    /// `obj`.
    Obj,
    /// Any other.
    Other,
    /// `R`.
    Reference,
    /// `stream`.
    Stream,
    /// `trailer`.
    Trailer,
    /// `true`.
    True,
}

/// The bytes of the source, or of an object stream's decoded data.
pub(crate) struct Located<'data> {
    /// The object stream's decoded data, when one.
    packed: Option<Feeder<'data>>,
    /// The source.
    source: Reads<'data>,
}

impl<'data> Located<'data> {
    /// The source, or, with `packed`, that object stream's decoded data.
    pub(crate) const fn new(source: Reads<'data>, packed: Option<Feeder<'data>>) -> Self {
        Self { packed, source }
    }
}

impl Input for Located<'_> {
    fn fill(
        &mut self,
        offset: u64,
        buffer: &mut [u8],
        operation: &'static str,
    ) -> Result<usize, PdfError> {
        match self.packed.as_mut() {
            Some(feeder) => feeder.fill(offset, buffer, operation),
            None => self.source.read(offset, buffer, operation),
        }
    }

    fn in_source(&self) -> bool {
        self.packed.is_none()
    }
}

/// What a string or name past a reader's keep limit does.
#[cfg(feature = "rendering")]
#[derive(Clone, Copy, Eq, PartialEq)]
enum Long {
    /// One was dropped since last asked.
    Dropped,
    /// It is read to its end and dropped.
    Drops,
    /// It fails [`ErrorCode::LimitExceeded`].
    Fails,
}

/// Reads tokens and objects from bytes through a small window.
pub(crate) struct Reader<I> {
    /// The offset where the token read last starts.
    begun: u64,
    /// Whether the keep limit is the room left in the memory budget, past which is
    /// [`ErrorCode::BudgetExceeded`].
    budget: bool,
    /// Whether content is read, whose damaged tokens are [`Keyword::Other`].
    content: bool,
    /// The bytes of `window` read.
    filled: usize,
    /// The bytes.
    input: I,
    /// Whether strings and names are kept whole; otherwise strings are dropped and names cut.
    keep: bool,
    /// The most bytes kept of one string or name; more are [`ErrorCode::LimitExceeded`] unless
    /// dropped.
    keep_limit: usize,
    /// What a string or name past the keep limit does.
    #[cfg(feature = "rendering")]
    long: Long,
    /// The first bytes of the last name read and its length, where names are not kept, as
    /// [`Self::set_names_cut`] has it.
    #[cfg(feature = "rendering")]
    named: Option<([u8; NAMED], usize)>,
    /// The operation errors name.
    operation: &'static str,
    /// What the objects read belong to, for [`At`].
    place: At,
    /// The offset of the next byte.
    position: u64,
    /// Numbers and keywords looked at ahead and not used, where each starts, at most two, the next
    /// last.
    pushed: [Option<(Token, u64)>; 2],
    /// Tokens read since last asked.
    read: u64,
    /// The offset of `window`.
    start: u64,
    /// Bytes read at `start`.
    window: [u8; CHUNK],
    /// The first bytes of the last keyword run in content and their count.
    #[cfg(feature = "rendering")]
    word: ([u8; WORD], usize),
}

impl<I> Reader<I>
where
    I: Input,
{
    /// Moves past `count` bytes.
    fn advance(&mut self, count: usize) {
        self.position = self
            .position
            .saturating_add(u64::try_from(count).unwrap_or(u64::MAX));
    }

    /// The bytes from the next to the window's end, reading the window first when it holds none;
    /// empty at the end.
    ///
    /// # Errors
    ///
    /// Reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for damaged decoded data, [`ErrorCode::LimitExceeded`] past the decoded limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn ahead(&mut self) -> Result<&[u8], PdfError> {
        let _next = self.peek()?;
        let index = usize::try_from(self.position.saturating_sub(self.start)).unwrap_or(usize::MAX);
        Ok(self
            .window
            .get(..self.filled)
            .and_then(|read| read.get(index..))
            .unwrap_or_default())
    }

    /// Whether the next byte starts a token: neither white-space nor a comment.
    ///
    /// # Errors
    ///
    /// Reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for damaged decoded data, [`ErrorCode::LimitExceeded`] past the decoded limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn at_token(&mut self) -> Result<bool, PdfError> {
        Ok(self
            .peek()?
            .is_some_and(|byte| !is_white_space(byte) && byte != b'%'))
    }

    /// Moves past the current byte.
    const fn bump(&mut self) {
        self.position = self.position.saturating_add(1);
    }

    /// Holds in `ledger`, where given, what `out` holds past the `text` bytes held, which become
    /// what it holds, and keeps strings and names within the room then left.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] past the memory budget.
    fn charge_text(
        &mut self,
        ledger: Option<&mut Ledger<'_>>,
        out: &String,
        text: &mut usize,
    ) -> Result<(), PdfError> {
        let Some(found) = ledger else {
            return Ok(());
        };
        let more = out.capacity().saturating_sub(*text);
        *text = out.capacity();
        found.hold(u64::try_from(more).unwrap_or(u64::MAX), self.operation)?;
        self.set_budget(found.room());
        Ok(())
    }

    /// The value starting with `token`; a container is skipped when `skip`, nesting at most
    /// `depth_limit` deep.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a token that starts no value; skipping, also [`ErrorCode::Malformed`] for damaged syntax, [`ErrorCode::LimitExceeded`] nested past `depth_limit`, [`ErrorCode::LimitExceeded`] for a string or name past the keep limit, or [`ErrorCode::BudgetExceeded`] where that is the budget's room; reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for damaged decoded data, [`ErrorCode::LimitExceeded`] past the decoded limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn complete(
        &mut self,
        token: Token,
        depth_limit: u32,
        skip: bool,
    ) -> Result<Value, PdfError> {
        let (frame, back) = match token {
            Token::ArrayStart => (Frame::Array, 1),
            Token::DictionaryStart => (Frame::Key, 2),
            Token::Integer(value) => return Ok(Value::Integer(value)),
            Token::Keyword(Keyword::False) => return Ok(Value::Boolean(false)),
            Token::Keyword(Keyword::Null) => return Ok(Value::Null),
            Token::Keyword(Keyword::True) => return Ok(Value::Boolean(true)),
            Token::Name(name) => return Ok(Value::Name(name)),
            Token::Real(value) => return Ok(Value::Real(value)),
            Token::Reference(id) => return Ok(Value::Reference(id)),
            Token::String(bytes) => return Ok(Value::String(bytes)),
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
            ) => return Err(self.malformed()),
        };
        let at = At {
            offset: self.position.saturating_sub(back),
            ..self.place
        };
        if skip {
            self.skip(frame, depth_limit)?;
        }
        Ok(if frame == Frame::Array {
            Value::Array(at)
        } else {
            Value::Dictionary(at)
        })
    }

    /// Whether a string or name was dropped since last asked; keeping resumes.
    #[cfg(feature = "rendering")]
    pub(crate) fn dropped(&mut self) -> bool {
        let was = self.long == Long::Dropped;
        if was {
            self.long = Long::Drops;
            self.keep = true;
        }
        was
    }

    /// The byte a `#` escape in a name stands for, after the `#`; `None` leaves the position.
    ///
    /// # Errors
    ///
    /// Reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for damaged decoded data, [`ErrorCode::LimitExceeded`] past the decoded limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn escape(&mut self) -> Result<Option<u8>, PdfError> {
        let mark = self.position;
        let high = self.next_byte()?.and_then(hex_value);
        let low = self.next_byte()?.and_then(hex_value);
        let decoded = high
            .zip(low)
            .map(|(left, right)| left.wrapping_shl(4) | right);
        if decoded.is_none() {
            self.position = mark;
        }
        Ok(decoded)
    }

    /// The start of the token read last, where that is in the source.
    fn fault(&self) -> Option<u64> {
        self.input.in_source().then_some(self.begun)
    }

    /// Fails once more than the most kept of one string or name is, unless dropping, which stops
    /// keeping it.
    ///
    /// # Errors
    ///
    /// Unless dropping, [`ErrorCode::LimitExceeded`] past the keep limit, or [`ErrorCode::BudgetExceeded`] where that is the budget's room.
    #[cfg(feature = "rendering")]
    fn fits(&mut self, length: usize) -> Result<(), PdfError> {
        if length <= self.keep_limit {
            Ok(())
        } else if self.long == Long::Fails {
            Err(self.past_limit())
        } else {
            self.keep = false;
            self.long = Long::Dropped;
            Ok(())
        }
    }

    /// Fails once more than the most kept of one string or name is.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past the keep limit, or [`ErrorCode::BudgetExceeded`] where that is the budget's room.
    #[cfg(not(feature = "rendering"))]
    fn fits(&self, length: usize) -> Result<(), PdfError> {
        if length <= self.keep_limit {
            Ok(())
        } else {
            Err(self.past_limit())
        }
    }

    /// After an integer, the generation of the reference that `R` ends, looking ahead; otherwise the
    /// tokens looked at are kept to be read next.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for damaged syntax, [`ErrorCode::LimitExceeded`] for a string or name past the keep limit, or [`ErrorCode::BudgetExceeded`] where that is the budget's room; reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for damaged decoded data, [`ErrorCode::LimitExceeded`] past the decoded limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn generation(&mut self) -> Result<Option<i64>, PdfError> {
        let Some(second) = self.small()? else {
            return Ok(None);
        };
        let after = self.begun;
        let Token::Integer(generation) = second else {
            self.push_back(second, after);
            return Ok(None);
        };
        let Some(third) = self.small()? else {
            self.push_back(second, after);
            return Ok(None);
        };
        if third == Token::Keyword(Keyword::Reference) {
            return Ok(Some(generation));
        }
        self.push_back(third, self.begun);
        self.push_back(second, after);
        Ok(None)
    }

    /// The first value of the bytes, a container not skipped; nesting at most `depth_limit` deep.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for damaged syntax or a token that starts no value, [`ErrorCode::LimitExceeded`] for a string or name past the keep limit, or [`ErrorCode::BudgetExceeded`] where that is the budget's room; reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for damaged decoded data, [`ErrorCode::LimitExceeded`] past the decoded limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn head(&mut self, depth_limit: u32) -> Result<Value, PdfError> {
        let token = self.item()?;
        self.complete(token, depth_limit, false)
    }

    /// The rest of a hexadecimal string (ISO 32000-2:2020, 7.3.4.3).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a byte no hexadecimal digit or a missing `>`, [`ErrorCode::LimitExceeded`] for a string past the keep limit, or [`ErrorCode::BudgetExceeded`] where that is the budget's room; reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for damaged decoded data, [`ErrorCode::LimitExceeded`] past the decoded limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn hex_string(&mut self) -> Result<Token, PdfError> {
        let mut bytes = Vec::new();
        let mut high: Option<u8> = None;
        loop {
            match self.next_byte()? {
                Some(b'>') => break,
                Some(byte) if is_white_space(byte) => {}
                Some(byte) => {
                    let digit = hex_value(byte).ok_or_else(|| self.malformed())?;
                    if let Some(left) = high.take() {
                        if self.keep {
                            bytes.push(left.wrapping_shl(4) | digit);
                            self.fits(bytes.len())?;
                            #[cfg(feature = "rendering")]
                            self.shed(&mut bytes);
                        }
                    } else {
                        high = Some(digit);
                    }
                }
                None => return Err(self.malformed()),
            }
        }
        if self.keep {
            bytes.extend(high.map(|left: u8| left.wrapping_shl(4)));
        }
        Ok(Token::String(bytes))
    }

    /// The next token, a reference `number generation R` as one (ISO 32000-2:2020, 7.3.10).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for damaged syntax or a reference out of range, [`ErrorCode::LimitExceeded`] for a string or name past the keep limit, or [`ErrorCode::BudgetExceeded`] where that is the budget's room; reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for damaged decoded data, [`ErrorCode::LimitExceeded`] past the decoded limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn item(&mut self) -> Result<Token, PdfError> {
        let first = self.token()?;
        let Token::Integer(number) = first else {
            return Ok(first);
        };
        let begun = self.begun;
        let looked = self.generation()?;
        self.begun = begun;
        let Some(generation) = looked else {
            return Ok(first);
        };
        u32::try_from(number)
            .ok()
            .zip(u16::try_from(generation).ok())
            .map(|(object, version)| {
                Token::Reference(ObjectId {
                    generation: version,
                    number: object,
                })
            })
            .ok_or_else(|| self.malformed())
    }

    /// The rest of a literal string (ISO 32000-2:2020, 7.3.4.2).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a missing `)`, [`ErrorCode::LimitExceeded`] for a string past the keep limit, or [`ErrorCode::BudgetExceeded`] where that is the budget's room; reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for damaged decoded data, [`ErrorCode::LimitExceeded`] past the decoded limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn literal_string(&mut self) -> Result<Token, PdfError> {
        let mut bytes = Vec::new();
        let mut depth: u64 = 1;
        loop {
            let keep = self.keep;
            let rest = self.ahead()?;
            let mut plain = 0_usize;
            let mut closed = false;
            for &byte in rest {
                match byte {
                    b'\\' | b'\r' => break,
                    b'(' => depth = depth.saturating_add(1),
                    b')' => {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            closed = true;
                            break;
                        }
                    }
                    _ => {}
                }
                plain = plain.wrapping_add(1);
            }
            if keep {
                bytes.extend_from_slice(rest.get(..plain).unwrap_or_default());
            }
            self.advance(plain);
            self.fits(bytes.len())?;
            #[cfg(feature = "rendering")]
            self.shed(&mut bytes);
            if closed {
                self.bump();
                return Ok(Token::String(bytes));
            }
            let Some(byte) = self.next_byte()? else {
                return Err(self.malformed());
            };
            let kept = match byte {
                b'\\' => self.string_escape()?,
                b'(' => {
                    depth = depth.saturating_add(1);
                    Some(byte)
                }
                b')' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return Ok(Token::String(bytes));
                    }
                    Some(byte)
                }
                b'\r' => {
                    if self.peek()? == Some(b'\n') {
                        self.bump();
                    }
                    Some(b'\n')
                }
                _ => Some(byte),
            };
            if self.keep {
                bytes.extend(kept);
            }
        }
    }

    /// Up to `count` unread bytes, at most [`LOOKAHEAD`], without moving past them; fewer only
    /// at the end.
    ///
    /// # Errors
    ///
    /// Reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for damaged decoded data, [`ErrorCode::LimitExceeded`] past the decoded limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    #[cfg(feature = "rendering")]
    pub(crate) fn lookahead(&mut self, count: usize) -> Result<&[u8], PdfError> {
        let wanted = count.min(LOOKAHEAD);
        let _next: Option<u8> = self.peek()?;
        let mut from =
            usize::try_from(self.position.saturating_sub(self.start)).unwrap_or(usize::MAX);
        let mut held = self.filled.saturating_sub(from);
        if held > 0 && held < wanted {
            self.window.copy_within(from..self.filled, 0);
            let next = self
                .position
                .saturating_add(u64::try_from(held).unwrap_or(u64::MAX));
            let room = self.window.get_mut(held..).unwrap_or_default();
            let read = self.input.fill(next, room, self.operation)?.min(room.len());
            held = held.saturating_add(read);
            self.start = self.position;
            self.filled = held;
            from = 0;
        }
        let end = from.saturating_add(held.min(wanted));
        Ok(self.window.get(from..end).unwrap_or_default())
    }

    /// A [`ErrorCode::Malformed`] error at the start of the token read last, where that is in the
    /// source.
    pub(crate) fn malformed(&self) -> PdfError {
        PdfError {
            offset: self.fault(),
            ..PdfError::new(ErrorCode::Malformed, self.operation)
        }
    }

    /// The rest of a name (ISO 32000-2:2020, 7.3.5).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] for a name past the keep limit, or [`ErrorCode::BudgetExceeded`] where that is the budget's room; reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for damaged decoded data, [`ErrorCode::LimitExceeded`] past the decoded limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn name(&mut self) -> Result<Token, PdfError> {
        #[cfg(feature = "rendering")]
        if self.named.is_some() {
            return self.name_cut();
        }
        let mut name = Vec::new();
        loop {
            let keep = self.keep;
            let rest = self.ahead()?;
            let count = rest
                .iter()
                .position(|byte| !is_regular(*byte) || *byte == b'#')
                .unwrap_or(rest.len());
            let room = if keep {
                count
            } else {
                NAME_LIMIT.saturating_add(1).saturating_sub(name.len())
            };
            name.extend_from_slice(rest.get(..count.min(room)).unwrap_or_default());
            let next = rest.get(count).copied();
            let more = count > 0 && count == rest.len();
            self.advance(count);
            self.fits(name.len())?;
            #[cfg(feature = "rendering")]
            self.shed(&mut name);
            if next == Some(b'#') {
                self.bump();
                let decoded = self.escape()?.unwrap_or(b'#');
                if keep || name.len() <= NAME_LIMIT {
                    name.push(decoded);
                }
                continue;
            }
            if !more {
                return Ok(Token::Name(name));
            }
        }
    }

    /// The rest of a name, as [`Self::set_names_cut`] has it.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] for a name past the keep limit, or [`ErrorCode::BudgetExceeded`] where that is the budget's room; reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for damaged decoded data, [`ErrorCode::LimitExceeded`] past the decoded limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    #[cfg(feature = "rendering")]
    fn name_cut(&mut self) -> Result<Token, PdfError> {
        let mut held = ([0_u8; NAMED], 0_usize);
        let put = |name: &mut ([u8; NAMED], usize), bytes: &[u8]| {
            let free = name.0.get_mut(name.1.min(NAMED)..).unwrap_or_default();
            let kept = bytes.len().min(free.len());
            if let (Some(to), Some(from)) = (free.get_mut(..kept), bytes.get(..kept)) {
                to.copy_from_slice(from);
            }
            name.1 = name.1.saturating_add(bytes.len());
        };
        loop {
            let rest = self.ahead()?;
            let count = rest
                .iter()
                .position(|byte| !is_regular(*byte) || *byte == b'#')
                .unwrap_or(rest.len());
            put(&mut held, rest.get(..count).unwrap_or_default());
            let next = rest.get(count).copied();
            let more = count > 0 && count == rest.len();
            self.advance(count);
            if next == Some(b'#') {
                self.bump();
                put(&mut held, &[self.escape()?.unwrap_or(b'#')]);
                continue;
            }
            if !more {
                self.fits(held.1)?;
                // A name dropped leaves the one before.
                if self.long != Long::Dropped {
                    self.named = Some(held);
                }
                return Ok(Token::Name(Vec::new()));
            }
        }
    }

    /// The first [`NAMED`] bytes of the last name read, as [`Self::set_names_cut`] has it: a
    /// longer name's equal none of [`NAMED`] bytes or fewer.
    #[cfg(feature = "rendering")]
    pub(crate) fn named(&self) -> &[u8] {
        self.named
            .as_ref()
            .and_then(|found| found.0.get(..found.1.min(NAMED)))
            .unwrap_or_default()
    }

    /// A reader of `input` at `position`, failing as `operation`.
    pub(crate) const fn new(input: I, position: u64, operation: &'static str) -> Self {
        Self {
            begun: position,
            budget: false,
            content: false,
            filled: 0,
            input,
            keep: false,
            keep_limit: usize::MAX,
            #[cfg(feature = "rendering")]
            long: Long::Fails,
            #[cfg(feature = "rendering")]
            named: None,
            operation,
            place: At::new(0, None),
            position,
            pushed: [None, None],
            read: 0,
            start: 0,
            window: [0; CHUNK],
            #[cfg(feature = "rendering")]
            word: ([0; WORD], 0),
        }
    }

    /// The next byte, `None` at the end.
    ///
    /// # Errors
    ///
    /// Reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for damaged decoded data, [`ErrorCode::LimitExceeded`] past the decoded limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn next_byte(&mut self) -> Result<Option<u8>, PdfError> {
        let byte = self.peek()?;
        self.bump();
        Ok(byte)
    }

    /// The next token, `None` at the end.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for damaged syntax, [`ErrorCode::LimitExceeded`] for a string or name past the keep limit, or [`ErrorCode::BudgetExceeded`] where that is the budget's room; reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for damaged decoded data, [`ErrorCode::LimitExceeded`] past the decoded limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn next_token(&mut self) -> Result<Option<Token>, PdfError> {
        if let Some(token) = self.pop_back() {
            return Ok(Some(token));
        }
        self.read = self.read.saturating_add(1);
        self.skip_space()?;
        self.begun = self.position;
        let Some(byte) = self.next_byte()? else {
            return Ok(None);
        };
        match byte {
            b'[' => Ok(Token::ArrayStart),
            b']' => Ok(Token::ArrayEnd),
            b'<' if self.peek()? == Some(b'<') => {
                self.bump();
                Ok(Token::DictionaryStart)
            }
            b'<' => self.hex_string(),
            b'>' if self.peek()? == Some(b'>') => {
                self.bump();
                Ok(Token::DictionaryEnd)
            }
            b'(' => self.literal_string(),
            b'/' => self.name(),
            b')' | b'>' | b'{' | b'}' => self.stray(&[byte]),
            _ => self.regular(byte),
        }
        .map(Some)
    }

    /// The error of a string or name past the keep limit.
    fn past_limit(&self) -> PdfError {
        let code = if self.budget {
            ErrorCode::BudgetExceeded
        } else {
            ErrorCode::LimitExceeded
        };
        PdfError::new(code, self.operation)
    }

    /// The next byte, without moving past it.
    ///
    /// # Errors
    ///
    /// Reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for damaged decoded data, [`ErrorCode::LimitExceeded`] past the decoded limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn peek(&mut self) -> Result<Option<u8>, PdfError> {
        if let Some(byte) = self
            .position
            .checked_sub(self.start)
            .and_then(|index| usize::try_from(index).ok())
            .filter(|index| *index < self.filled)
            .and_then(|index| self.window.get(index))
        {
            return Ok(Some(*byte));
        }
        self.filled = self
            .input
            .fill(self.position, &mut self.window, self.operation)?
            .min(CHUNK);
        self.start = self.position;
        Ok(self.window.first().copied().filter(|_| self.filled > 0))
    }

    /// The token looked at ahead last, taken.
    fn pop_back(&mut self) -> Option<Token> {
        let (token, begun) = self.pushed.iter_mut().rev().find_map(Option::take)?;
        self.begun = begun;
        Some(token)
    }

    /// The offset of the next byte.
    pub(crate) const fn position(&self) -> u64 {
        self.position
    }

    /// Fills its window at its position now, as a reader that read up to here holds it.
    ///
    /// # Errors
    ///
    /// Reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for damaged decoded data, [`ErrorCode::LimitExceeded`] past the decoded limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn prime(&mut self) -> Result<(), PdfError> {
        self.peek().map(drop)
    }

    /// Keeps `token`, looked at ahead from `begun`, to be read next.
    fn push_back(&mut self, token: Token, begun: u64) {
        if let Some(slot) = self.pushed.iter_mut().find(|slot| slot.is_none()) {
            *slot = Some((token, begun));
        }
    }

    /// The rest of a run of regular characters: a number or a keyword (ISO 32000-2:2020, 7.3.2 and 7.3.3).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged real, or outside content for a run too long or no PDF syntax; reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for damaged decoded data, [`ErrorCode::LimitExceeded`] past the decoded limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn regular(&mut self, first: u8) -> Result<Token, PdfError> {
        let mut buffer = [0; RUN_LIMIT];
        buffer[0] = first;
        let mut length = 1_usize;
        let mut long = false;
        let (content, operation, fault) = (self.content, self.operation, self.fault());
        loop {
            let rest = self.ahead()?;
            let count = rest
                .iter()
                .position(|byte| !is_regular(*byte))
                .unwrap_or(rest.len());
            let end = length.saturating_add(count);
            if let Some(slot) = buffer.get_mut(length..end) {
                slot.copy_from_slice(rest.get(..count).unwrap_or_default());
                length = end;
            } else if content {
                // Too long for a number or an operator: its end is unimportant.
                long = true;
                let room = buffer.get_mut(length..).unwrap_or_default();
                for (slot, byte) in room.iter_mut().zip(rest) {
                    *slot = *byte;
                }
                length = RUN_LIMIT;
            } else {
                return Err(PdfError {
                    offset: fault,
                    ..PdfError::new(ErrorCode::Malformed, operation)
                });
            }
            let more = count > 0 && count == rest.len();
            self.advance(count);
            if !more {
                break;
            }
        }
        let run = buffer.get(..length).unwrap_or_default();
        let digits = run
            .strip_prefix(b"+")
            .or_else(|| run.strip_prefix(b"-"))
            .unwrap_or(run);
        let point = digits.iter().position(|byte| *byte == b'.');
        let text = from_utf8(run).unwrap_or_default();
        if long {
            return self.stray(run);
        }
        #[cfg(feature = "rendering")]
        if content {
            self.remember(run);
        }
        match run {
            b"R" => Ok(Token::Keyword(Keyword::Reference)),
            b"endobj" => Ok(Token::Keyword(Keyword::EndObj)),
            b"endstream" => Ok(Token::Keyword(Keyword::EndStream)),
            b"false" => Ok(Token::Keyword(Keyword::False)),
            b"null" => Ok(Token::Keyword(Keyword::Null)),
            b"obj" => Ok(Token::Keyword(Keyword::Obj)),
            b"stream" => Ok(Token::Keyword(Keyword::Stream)),
            b"trailer" => Ok(Token::Keyword(Keyword::Trailer)),
            b"true" => Ok(Token::Keyword(Keyword::True)),
            _ if !digits
                .iter()
                .all(|byte| byte.is_ascii_digit() || *byte == b'.') =>
            {
                Ok(Token::Keyword(Keyword::Other))
            }
            _ if !digits.is_empty() && point.is_none() => Ok(text.parse().map_or_else(
                |_| text.parse().map_or(Token::Real(0.0), Token::Real),
                Token::Integer,
            )),
            _ if point.is_some()
                && point == digits.iter().rposition(|byte| *byte == b'.')
                && digits.iter().any(u8::is_ascii_digit) =>
            {
                text.parse()
                    .ok()
                    .map(Token::Real)
                    .ok_or_else(|| self.malformed())
            }
            _ => self.stray(run),
        }
    }

    /// Keeps the start of the keyword run `run` for [`Reader::word`].
    #[cfg(feature = "rendering")]
    fn remember(&mut self, run: &[u8]) {
        let count = run.len().min(WORD);
        for (slot, byte) in self.word.0.iter_mut().zip(run) {
            *slot = *byte;
        }
        self.word.1 = count;
    }

    /// Takes from `ledger`, where given, what writing `token` holds if a string: its bytes,
    /// decrypted, and its text, at most twice as long; its bytes.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] past the memory budget.
    fn room_for(&self, ledger: Option<&mut Ledger<'_>>, token: &Token) -> Result<u64, PdfError> {
        let Token::String(ref bytes) = *token else {
            return Ok(0);
        };
        let length = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        if let Some(found) = ledger {
            found.need(length.saturating_mul(4).saturating_add(2), self.operation)?;
        }
        Ok(length)
    }

    /// Moves to `position`; only forward over decoded stream data.
    pub(crate) fn seek(&mut self, position: u64) {
        self.position = position;
        self.pushed = [None, None];
    }

    /// Keeps at most `room` bytes of a string or name, the room left in the memory budget; a
    /// longer one is [`ErrorCode::BudgetExceeded`] unless dropped.
    pub(crate) fn set_budget(&mut self, room: u64) {
        self.keep_limit = usize::try_from(room).unwrap_or(usize::MAX);
        self.budget = true;
    }

    /// Reads a content stream from now on: a stray `)`, `>`, `{` or `}`, a run too long and a
    /// damaged number are [`Keyword::Other`], whose bytes [`Reader::word`] gives
    /// (ISO 32000-2:2020, 7.8.2).
    #[cfg(feature = "rendering")]
    pub(crate) const fn set_content(&mut self) {
        self.content = true;
    }

    /// Reads a string or name past the keep limit to its end and drops it, which [`Self::dropped`]
    /// tells.
    #[cfg(feature = "rendering")]
    pub(crate) const fn set_dropping(&mut self) {
        self.long = Long::Drops;
    }

    /// Keeps strings and names whole from now on, or not.
    pub(crate) const fn set_keep(&mut self, keep: bool) {
        self.keep = keep;
    }

    /// Keeps at most `bytes` of a string or name; a longer one is [`ErrorCode::LimitExceeded`]
    /// unless dropped.
    pub(crate) const fn set_keep_limit(&mut self, bytes: usize) {
        self.keep_limit = bytes;
    }

    /// Gives names empty from now on, their first [`NAMED`] bytes and length kept for
    /// [`Self::named`], so that none is held.
    #[cfg(feature = "rendering")]
    pub(crate) const fn set_names_cut(&mut self) {
        self.named = Some(([0; NAMED], 0));
    }

    /// Sets the object stream whose data is read, by object number.
    pub(crate) const fn set_place(&mut self, packed: Option<u32>) {
        self.place = At::new(0, packed);
    }

    /// Empties `bytes` of a string or name being dropped, so they count as nothing.
    #[cfg(feature = "rendering")]
    fn shed(&self, bytes: &mut Vec<u8>) {
        if self.long == Long::Dropped {
            bytes.clear();
        }
    }

    /// Skips the rest of a container opened as `frame`, nesting at most `depth_limit` deep;
    /// dictionary keys must be names.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for damaged syntax or a key no name, [`ErrorCode::LimitExceeded`] nested past `depth_limit`, [`ErrorCode::LimitExceeded`] for a string or name past the keep limit, or [`ErrorCode::BudgetExceeded`] where that is the budget's room; reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for damaged decoded data, [`ErrorCode::LimitExceeded`] past the decoded limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn skip(&mut self, frame: Frame, depth_limit: u32) -> Result<(), PdfError> {
        let limit = usize::try_from(depth_limit).unwrap_or(usize::MAX);
        let mut frames = Vec::new();
        frames.push(frame);
        while let Some(&top) = frames.last() {
            let token = self.item()?;
            if top == Frame::Key {
                match token {
                    Token::DictionaryEnd => drop(frames.pop()),
                    Token::Name(_) => frames.push(Frame::Value),
                    Token::ArrayEnd
                    | Token::ArrayStart
                    | Token::DictionaryStart
                    | Token::Integer(_)
                    | Token::Keyword(_)
                    | Token::Real(_)
                    | Token::Reference(_)
                    | Token::String(_) => return Err(self.malformed()),
                }
                continue;
            }
            if top == Frame::Value {
                let _closed = frames.pop();
            }
            match token {
                Token::ArrayEnd if top == Frame::Array => drop(frames.pop()),
                Token::ArrayStart | Token::DictionaryStart if frames.len() >= limit => {
                    return Err(PdfError::new(ErrorCode::LimitExceeded, self.operation));
                }
                Token::ArrayStart => frames.push(Frame::Array),
                Token::DictionaryStart => frames.push(Frame::Key),
                Token::Integer(_)
                | Token::Keyword(Keyword::False | Keyword::Null | Keyword::True)
                | Token::Name(_)
                | Token::Real(_)
                | Token::Reference(_)
                | Token::String(_) => {}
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
                ) => return Err(self.malformed()),
            }
        }
        Ok(())
    }

    /// Skips white-space and comments (ISO 32000-2:2020, 7.2.3 and 7.2.4).
    ///
    /// # Errors
    ///
    /// Reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for damaged decoded data, [`ErrorCode::LimitExceeded`] past the decoded limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn skip_space(&mut self) -> Result<(), PdfError> {
        let mut comment = false;
        loop {
            let rest = self.ahead()?;
            let Some(&first) = rest.first() else {
                return Ok(());
            };
            comment = comment || first == b'%';
            let count = if comment {
                let end = rest.iter().position(|byte| matches!(byte, b'\r' | b'\n'));
                comment = end.is_none();
                end.unwrap_or(rest.len())
            } else {
                let count = rest
                    .iter()
                    .position(|byte| !is_white_space(*byte))
                    .unwrap_or(rest.len());
                // A token next in the window ends it with no more look.
                let ends = rest.get(count).is_some_and(|byte| *byte != b'%');
                if count == 0 || ends {
                    self.advance(count);
                    return Ok(());
                }
                count
            };
            self.advance(count);
        }
    }

    /// Skips white-space only.
    ///
    /// # Errors
    ///
    /// Reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for damaged decoded data, [`ErrorCode::LimitExceeded`] past the decoded limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn skip_white_space(&mut self) -> Result<(), PdfError> {
        while self.peek()?.is_some_and(is_white_space) {
            self.bump();
        }
        Ok(())
    }

    /// The next token if it is a number, a keyword or `>>`; `None` before another or at the end.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for damaged syntax, [`ErrorCode::LimitExceeded`] for a string or name past the keep limit, or [`ErrorCode::BudgetExceeded`] where that is the budget's room; reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for damaged decoded data, [`ErrorCode::LimitExceeded`] past the decoded limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn small(&mut self) -> Result<Option<Token>, PdfError> {
        if let Some(token) = self.pop_back() {
            return Ok(Some(token));
        }
        self.skip_space()?;
        match self.peek()? {
            Some(byte) if is_regular(byte) || matches!(byte, b')' | b'>' | b'{' | b'}') => {
                self.next_token()
            }
            Some(_) | None => Ok(None),
        }
    }

    /// A token that is no PDF syntax: a keyword in content, else [`ErrorCode::Malformed`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] outside content.
    #[cfg(feature = "rendering")]
    fn stray(&mut self, run: &[u8]) -> Result<Token, PdfError> {
        if !self.content {
            return Err(self.malformed());
        }
        self.remember(run);
        Ok(Token::Keyword(Keyword::Other))
    }

    /// A token that is no PDF syntax: [`ErrorCode::Malformed`] without content to read.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`], always.
    #[cfg(not(feature = "rendering"))]
    fn stray(&self, run: &[u8]) -> Result<Token, PdfError> {
        let _: &[u8] = run;
        Err(self.malformed())
    }

    /// The start of a stream's data after its dictionary: `stream` and LF or CR LF
    /// (ISO 32000-2:2020, 7.3.8.1); the offset, and whether only a CR ended the line.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for damaged syntax, no `stream` or no end of line after it, [`ErrorCode::LimitExceeded`] for a string or name past the keep limit, or [`ErrorCode::BudgetExceeded`] where that is the budget's room; reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for damaged decoded data, [`ErrorCode::LimitExceeded`] past the decoded limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn stream_start(&mut self) -> Result<(u64, bool), PdfError> {
        if self.token()? != Token::Keyword(Keyword::Stream) {
            return Err(self.malformed());
        }
        let lone_cr = match self.next_byte()? {
            Some(b'\n') => false,
            Some(b'\r') if self.peek()? == Some(b'\n') => {
                self.bump();
                false
            }
            Some(b'\r') => true,
            Some(_) | None => return Err(self.malformed()),
        };
        Ok((self.position, lone_cr))
    }

    /// The byte a `\` escape in a literal string stands for, after the `\`; `None` for a line
    /// continuation (ISO 32000-2:2020, 7.3.4.2).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] at the end of the bytes; reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for damaged decoded data, [`ErrorCode::LimitExceeded`] past the decoded limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn string_escape(&mut self) -> Result<Option<u8>, PdfError> {
        let Some(byte) = self.next_byte()? else {
            return Err(self.malformed());
        };
        Ok(match byte {
            b'n' => Some(b'\n'),
            b'r' => Some(b'\r'),
            b't' => Some(b'\t'),
            b'b' => Some(0x08),
            b'f' => Some(0x0C),
            b'\r' => {
                if self.peek()? == Some(b'\n') {
                    self.bump();
                }
                None
            }
            b'\n' => None,
            b'0'..=b'7' => {
                let mut value = byte.wrapping_sub(b'0');
                for _ in 0_u8..2 {
                    match self.peek()? {
                        Some(digit @ b'0'..=b'7') => {
                            self.bump();
                            value = value.wrapping_shl(3) | digit.wrapping_sub(b'0');
                        }
                        Some(_) | None => break,
                    }
                }
                Some(value)
            }
            _ => Some(byte),
        })
    }

    /// Copies unread bytes into `out` as they are; returns the count, 0 only at the end.
    ///
    /// # Errors
    ///
    /// Reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for damaged decoded data, [`ErrorCode::LimitExceeded`] past the decoded limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    #[cfg(feature = "rendering")]
    pub(crate) fn take(&mut self, out: &mut [u8]) -> Result<usize, PdfError> {
        let rest = self.ahead()?;
        let count = rest.len().min(out.len());
        for (slot, byte) in out.iter_mut().zip(rest) {
            *slot = *byte;
        }
        self.advance(count);
        Ok(count)
    }

    /// The next token; the end of the bytes is [`ErrorCode::Malformed`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for damaged syntax or at the end of the bytes, [`ErrorCode::LimitExceeded`] for a string or name past the keep limit, or [`ErrorCode::BudgetExceeded`] where that is the budget's room; reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for damaged decoded data, [`ErrorCode::LimitExceeded`] past the decoded limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn token(&mut self) -> Result<Token, PdfError> {
        self.next_token()?.ok_or_else(|| self.malformed())
    }

    /// The tokens read since last asked.
    pub(crate) const fn tokens(&mut self) -> u64 {
        let count = self.read;
        self.read = 0;
        count
    }

    /// The next value, a container skipped; nesting at most `depth_limit` deep.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for damaged syntax or a token that starts no value, [`ErrorCode::LimitExceeded`] nested past `depth_limit`, [`ErrorCode::LimitExceeded`] for a string or name past the keep limit, or [`ErrorCode::BudgetExceeded`] where that is the budget's room; reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for damaged decoded data, [`ErrorCode::LimitExceeded`] past the decoded limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn value(&mut self, depth_limit: u32) -> Result<Value, PdfError> {
        let token = self.item()?;
        self.complete(token, depth_limit, true)
    }

    /// Where its window starts and how many bytes it holds.
    pub(crate) const fn window(&self) -> (u64, usize) {
        (self.start, self.filled)
    }

    /// The first 8 bytes of the last keyword run read in content.
    #[cfg(feature = "rendering")]
    pub(crate) fn word(&self) -> &[u8] {
        self.word.0.get(..self.word.1).unwrap_or_default()
    }

    /// The next value in canonical syntax, its strings through `strings` but a signature
    /// dictionary's `Contents` (ISO 32000-2:2020, 7.6.2).
    ///
    /// Nesting at most `depth_limit` deep; what it holds charged to `ledger`, where given.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for damaged syntax or a token that starts no value, [`ErrorCode::LimitExceeded`] nested past `depth_limit`, [`ErrorCode::LimitExceeded`] for a string or name past the keep limit, or [`ErrorCode::BudgetExceeded`] where that is the budget's room, [`ErrorCode::BudgetExceeded`] past the memory budget through `ledger`, those of `strings` (decrypting, [`ErrorCode::Malformed`] for a key the cipher does not take); reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for damaged decoded data, [`ErrorCode::LimitExceeded`] past the decoded limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn write(
        &mut self,
        depth_limit: u32,
        strings: &mut dyn FnMut(Vec<u8>) -> Result<Vec<u8>, PdfError>,
        mut ledger: Option<&mut Ledger<'_>>,
    ) -> Result<String, PdfError> {
        let limit = usize::try_from(depth_limit).unwrap_or(usize::MAX);
        self.keep = true;
        let mut out = String::new();
        let mut frames = Vec::new();
        let mut dictionaries: Vec<Signed> = Vec::new();
        let mut open = true;
        // The bytes of `out` held.
        let mut text = 0;
        loop {
            self.charge_text(ledger.as_deref_mut(), &out, &mut text)?;
            let token = self.item()?;
            let string = self.room_for(ledger.as_deref_mut(), &token)?;
            let top = frames.last().copied();
            if !open && token != Token::ArrayEnd {
                out.push(' ');
            }
            open = false;
            if top == Some(Frame::Key) {
                match token {
                    Token::DictionaryEnd => {
                        let _closed = frames.pop();
                        let ended = dictionaries.pop().unwrap_or_default();
                        ended.end(&mut out, strings)?;
                        out.push_str(">>");
                    }
                    Token::Name(name) => {
                        if let Some(found) = dictionaries.last_mut() {
                            found.key(&name);
                        }
                        write_name(&mut out, &name);
                        frames.push(Frame::Value);
                    }
                    Token::ArrayEnd
                    | Token::ArrayStart
                    | Token::DictionaryStart
                    | Token::Integer(_)
                    | Token::Keyword(_)
                    | Token::Real(_)
                    | Token::Reference(_)
                    | Token::String(_) => return Err(self.malformed()),
                }
            } else {
                let closed = (top == Some(Frame::Value)).then(|| frames.pop());
                let owner = dictionaries.last_mut().filter(|_| closed.is_some());
                let Some(item) = Signed::value(owner, token, &mut out) else {
                    // Kept until its dictionary ends.
                    if let Some(found) = ledger.as_deref_mut() {
                        found.hold(string, self.operation)?;
                    }
                    continue;
                };
                match item {
                    Token::ArrayEnd if top == Some(Frame::Array) => {
                        let _closed = frames.pop();
                        out.push(']');
                    }
                    Token::ArrayStart | Token::DictionaryStart if frames.len() >= limit => {
                        return Err(PdfError::new(ErrorCode::LimitExceeded, self.operation));
                    }
                    Token::ArrayStart => {
                        frames.push(Frame::Array);
                        out.push('[');
                        open = true;
                    }
                    Token::DictionaryStart => {
                        frames.push(Frame::Key);
                        dictionaries.push(Signed::default());
                        out.push_str("<<");
                    }
                    Token::Integer(value) => out.push_str(&value.to_string()),
                    Token::Keyword(Keyword::False) => out.push_str("false"),
                    Token::Keyword(Keyword::Null) => out.push_str("null"),
                    Token::Keyword(Keyword::True) => out.push_str("true"),
                    Token::Name(name) => write_name(&mut out, &name),
                    Token::Real(value) => write_real(&mut out, value),
                    Token::Reference(id) => {
                        out.push_str(&id.number.to_string());
                        out.push(' ');
                        out.push_str(&id.generation.to_string());
                        out.push_str(" R");
                    }
                    Token::String(bytes) => write_string(&mut out, &strings(bytes)?),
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
                    ) => return Err(self.malformed()),
                }
            }
            if frames.is_empty() {
                self.charge_text(ledger.as_deref_mut(), &out, &mut text)?;
                return Ok(out);
            }
        }
    }
}

impl Input for Reads<'_> {
    fn fill(
        &mut self,
        offset: u64,
        buffer: &mut [u8],
        operation: &'static str,
    ) -> Result<usize, PdfError> {
        self.read(offset, buffer, operation)
    }

    fn in_source(&self) -> bool {
        true
    }
}

/// A dictionary being written: whether it is a signature dictionary, and its `Contents` strings,
/// written as stored, to decrypt at its end unless it is one (ISO 32000-2:2020, 7.6.2, 12.8.1).
#[derive(Default)]
struct Signed {
    /// Whether the value next is `Contents`'.
    contents: bool,
    /// Whether it is a signature dictionary.
    signature: bool,
    /// Its `Contents` strings: where their text is in the output, and their bytes.
    stored: Vec<(Range<usize>, Vec<u8>)>,
    /// Whether the value next is `Type`'s.
    typed: bool,
}

impl Signed {
    /// Writes into `out` its `Contents` strings through `strings`, unless a signature dictionary's.
    ///
    /// # Errors
    ///
    /// The first error of `strings`: decrypting, [`ErrorCode::Malformed`] for a key the cipher does not take.
    fn end(
        self,
        out: &mut String,
        strings: &mut dyn FnMut(Vec<u8>) -> Result<Vec<u8>, PdfError>,
    ) -> Result<(), PdfError> {
        if !self.signature {
            for (place, bytes) in self.stored.into_iter().rev() {
                let mut text = String::new();
                write_string(&mut text, &strings(bytes)?);
                out.replace_range(place, &text);
            }
        }
        Ok(())
    }

    /// Takes key `name`, whose value is next.
    fn key(&mut self, name: &[u8]) {
        self.contents = name == b"Contents";
        self.typed = name == b"Type";
        self.signature |= name == b"ByteRange";
    }

    /// `token`, a value of `owner`'s where given, unless taken: `Contents`' string, written into
    /// `out` as stored.
    fn value(owner: Option<&mut Self>, token: Token, out: &mut String) -> Option<Token> {
        let Some(found) = owner else {
            return Some(token);
        };
        if found.contents
            && let Token::String(bytes) = token
        {
            let start = out.len();
            write_string(out, &bytes);
            found.stored.push((start..out.len(), bytes));
            return None;
        }
        if found.typed
            && let Token::Name(ref name) = token
        {
            found.signature |= matches!(name.as_slice(), b"Sig" | b"DocTimeStamp");
        }
        Some(token)
    }
}

/// A token, or a reference read as one (ISO 32000-2:2020, 7.2 and 7.3.10).
#[derive(Debug, PartialEq)]
pub(crate) enum Token {
    /// `]`.
    ArrayEnd,
    /// `[`.
    ArrayStart,
    /// `>>`.
    DictionaryEnd,
    /// `<<`.
    DictionaryStart,
    /// An integer.
    Integer(i64),
    /// A keyword.
    Keyword(Keyword),
    /// A name, `#` escapes decoded.
    Name(Vec<u8>),
    /// A real.
    Real(f64),
    /// `number generation R`, from [`Reader::item`] only.
    Reference(ObjectId),
    /// A string's bytes, escapes decoded; empty unless kept.
    String(Vec<u8>),
}

/// A direct object; arrays and dictionaries are read again where they start (ISO 32000-2:2020, 7.3).
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Value {
    /// An array.
    Array(At),
    /// A boolean.
    Boolean(bool),
    /// A dictionary.
    Dictionary(At),
    /// An integer.
    Integer(i64),
    /// A name.
    Name(Vec<u8>),
    /// The null object.
    Null,
    /// A real.
    Real(f64),
    /// An indirect reference.
    Reference(ObjectId),
    /// A string's bytes.
    String(Vec<u8>),
}

impl Value {
    /// Where the array starts, when this is one.
    pub(crate) const fn array(&self) -> Option<At> {
        if let Self::Array(at) = *self {
            Some(at)
        } else {
            None
        }
    }

    /// Where the dictionary starts, when this is one.
    pub(crate) const fn dictionary(&self) -> Option<At> {
        if let Self::Dictionary(at) = *self {
            Some(at)
        } else {
            None
        }
    }

    /// The integer, when this is one.
    pub(crate) const fn integer(&self) -> Option<i64> {
        if let Self::Integer(value) = *self {
            Some(value)
        } else {
            None
        }
    }

    /// Whether this is the name `name`.
    pub(crate) fn is_name(&self, name: &[u8]) -> bool {
        matches!(self, Self::Name(found) if found.as_slice() == name)
    }

    /// The reference, when this is one.
    pub(crate) const fn reference(&self) -> Option<ObjectId> {
        if let Self::Reference(id) = *self {
            Some(id)
        } else {
            None
        }
    }
}

/// The value of a hexadecimal digit.
pub(crate) fn hex_value(byte: u8) -> Option<u8> {
    let value = char::from(byte).to_digit(16)?;
    u8::try_from(value).ok()
}

/// Whether `byte` is a regular character (ISO 32000-2:2020, 7.2.3).
pub(crate) const fn is_regular(byte: u8) -> bool {
    !is_white_space(byte)
        && !matches!(
            byte,
            b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
        )
}

/// Whether `byte` is white-space (ISO 32000-2:2020, 7.2.3).
pub(crate) const fn is_white_space(byte: u8) -> bool {
    matches!(byte, 0 | b'\t' | b'\n' | 0x0C | b'\r' | b' ')
}

/// The bytes of `word` that equal `byte`, each as its top bit, by arithmetic alone.
pub(crate) fn matching(word: u64, byte: u8) -> u64 {
    const LOW: u64 = 0x7F7F_7F7F_7F7F_7F7F;
    let differ = word ^ 0x0101_0101_0101_0101_u64.wrapping_mul(u64::from(byte));
    !((differ & LOW).wrapping_add(LOW) | differ | LOW)
}

/// Appends the hexadecimal digits of `byte`, uppercase when `upper`.
fn push_hex(out: &mut String, byte: u8, upper: bool) {
    for nibble in [byte.wrapping_shr(4), byte & 0x0F] {
        let digit = char::from_digit(u32::from(nibble), 16).unwrap_or('0');
        out.push(if upper {
            digit.to_ascii_uppercase()
        } else {
            digit
        });
    }
}

/// Eight bytes as a word, the first most significant: one load, not eight.
pub(crate) fn word(group: [u8; 8]) -> u64 {
    group
        .into_iter()
        .fold(0, |word, byte| (word << 8_u8) | u64::from(byte))
}

/// Appends `name` in canonical syntax: `#xx` for bytes outside `!` to `~` and delimiters
/// (ISO 32000-2:2020, 7.3.5).
pub(crate) fn write_name(out: &mut String, name: &[u8]) {
    out.push('/');
    for &byte in name {
        if byte.is_ascii_graphic() && is_regular(byte) && byte != b'#' {
            out.push(char::from(byte));
        } else {
            out.push('#');
            push_hex(out, byte, true);
        }
    }
}

/// Appends `number` in canonical syntax, as read back: 0 when not finite, else when longer
/// than a number read, the nearest that is not (ISO 32000-2:2020, 7.3.3).
pub(crate) fn write_real(out: &mut String, number: f64) {
    let text = number.to_string();
    if !number.is_finite() {
        out.push('0');
    } else if text.len() <= RUN_LIMIT {
        out.push_str(&text);
    } else {
        let sign = if number.is_sign_negative() { "-" } else { "" };
        let room = RUN_LIMIT.saturating_sub(sign.len());
        if number.abs() >= 1.0_f64 {
            // Past the largest integer part room holds: all nines.
            out.push_str(sign);
            out.push_str(&"9".repeat(room));
        } else {
            // Without the leading 0, rounded to the places left after the point.
            let places = room.saturating_sub(1);
            let rounded = format!("{:.places$}", number.abs());
            let fraction = rounded.trim_start_matches('0').trim_end_matches('0');
            if fraction.len() > 1 {
                out.push_str(sign);
                out.push_str(fraction);
            } else {
                out.push('0');
            }
        }
    }
}

/// Appends `bytes` in canonical syntax: literal when all printable ASCII, else hexadecimal
/// (ISO 32000-2:2020, 7.3.4).
pub(crate) fn write_string(out: &mut String, bytes: &[u8]) {
    if bytes.iter().all(|byte| (0x20..=0x7E).contains(byte)) {
        out.push('(');
        for &byte in bytes {
            if matches!(byte, b'\\' | b'(' | b')') {
                out.push('\\');
            }
            out.push(char::from(byte));
        }
        out.push(')');
    } else {
        out.push('<');
        for &byte in bytes {
            push_hex(out, byte, false);
        }
        out.push('>');
    }
}
