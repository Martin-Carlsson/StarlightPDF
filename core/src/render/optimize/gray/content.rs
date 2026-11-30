//! Content streams turned grey: each colour operator replaced by `g` or `G` of the grey of the
//! colour the renderer sets, the rest copied as it is but for what the renderer does not keep
//! (ISO 32000-2:2020, 7.8.2, 8.6.8).

use alloc::collections::BTreeMap;
use alloc::rc::Rc;
use alloc::sync::Arc;
use core::cell::{Cell, RefCell};
use core::mem;

use crate::PdfError;
use crate::crypto::sha2::sha256;
use crate::objects::ObjectId;
use crate::overlay::{Data, Dictionary, Object, Overlay};
use crate::progress::Progress;
use crate::pull::Pull;
use crate::render::colour::Intent;
use crate::render::data::{self, Category, Resolved, Scope};
use crate::render::geometry::{Area, Matrix};
use crate::render::interpret::content::{Ending, Joined, Operations, Track};
use crate::render::interpret::state::{self, Fill, Selected, State};
use crate::render::interpret::{self, Run, name_operand, paint};
use crate::render::job::{self, Job};
use crate::render::optimize::counted;
use crate::render::optimize::gray::picture::{self, Inline};
use crate::render::optimize::gray::{decimal, grey, readable, run_on};
use crate::render::optimize::resample::{Coding, Packed};
use crate::render::optimize::walk::{
    Begun, GLYPH_WORK, LONGEST, begins, procedural, stated, within,
};
use crate::render::text::Font;
use crate::store::Objects;
use crate::stream::{self, as_stored, staged};
use crate::syntax::{is_regular, write_name};
use crate::writer::{Body, CHUNK, Make, Rewrite, since, size};

/// The bytes read and not let go past which the oldest are, given or not: an operation of
/// [`LONGEST`] bytes and what the reader reads ahead of it.
const HELD: usize = 0x1_0400;

/// The bytes of the window kept before what was given is let go.
const KEPT: usize = 0x1_0000;

/// What of a graphics state turning content grey reads: its colours, and its Type 3 font, whose
/// glyphs may paint in them (8.4.1, 8.6.8, 9.6.4).
#[derive(Clone)]
pub(super) struct Colours {
    /// What fills.
    fill: Fill,
    /// The space `sc` fills in.
    fill_space: Selected,
    /// The Type 3 font.
    font: Option<Rc<Font>>,
    /// The rendering intent.
    intent: Intent,
    /// What strokes.
    stroke: Fill,
    /// The space `SC` strokes in.
    stroke_space: Selected,
}

/// How a content stream is drawn: with these resources, from this state.
#[derive(Clone)]
pub(super) struct Context {
    /// The rendering intent its resources turn their named spaces grey with, where they do.
    pub named: Option<Intent>,
    /// The JPEG quality asked of its inline images.
    pub quality: Option<u8>,
    /// Its resources.
    pub resources: Object,
    /// The state it begins with.
    pub start: Start,
}

/// What turning a page grey makes of one of its content streams (7.8.2).
#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Fate {
    /// It lies within an operation replaced where that begins, in a stream before: nothing.
    Emptied,
    /// No operation replaced reaches it: itself.
    Kept,
    /// It is rewritten.
    Rewritten,
}

/// What turning a content stream grey gives.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Outcome {
    /// None of its data decodes: it stays as stored.
    Broken,
    /// Other content.
    Changed,
    /// The same content.
    Same,
}

/// Of the colours, the fill's then the stroke's, those the stream set itself as they are, and
/// those of the states it saved, the last last; those it begins with are its caller's (8.4.2).
#[derive(Default)]
struct Own {
    /// Now.
    now: [bool; 2],
    /// Of the states saved.
    saved: Vec<[bool; 2]>,
}

/// How inline images may be coded: deflated, the JPEG quality asked, and the rendering intent the
/// resources turn their named spaces grey with, where they do.
type Codings = (bool, Option<u8>, Option<Intent>);

/// Glyph procedures by number: whether each begins with `d1`, once read (9.6.4).
pub(super) type Glyphs = BTreeMap<u32, bool>;

/// What replaces an operation.
enum Replaced {
    /// It, between these.
    Around(Vec<u8>, Vec<u8>),
    /// An inline image grey.
    Image(Box<Inline>),
    /// This content.
    Text(Vec<u8>),
}

/// A content stream turned grey, the same bytes each time.
pub(super) struct Recoloured<'run> {
    /// How its data is coded.
    coding: Coding,
    /// How it is drawn.
    context: Context,
    /// The data as stored.
    data: Data,
    /// Inline images may be deflated (7.4.4).
    deflates: bool,
    /// The filters undone.
    filters: Vec<(Vec<u8>, Object)>,
    /// The source's objects.
    objects: Objects<'run>,
    /// The changes.
    overlay: Arc<Overlay>,
    /// Told of progress, and may cancel.
    progress: Option<&'run dyn Progress>,
}

/// A saved state's colours over those saved before, shared by the streams that begin under it
/// (8.4.2).
pub(super) struct Saved {
    /// Those saved before.
    below: Option<Rc<Self>>,
    /// Its colours.
    colours: Colours,
    /// Counted as held.
    counted: Cell<bool>,
    /// The states saved, it the last.
    depth: usize,
}

/// A [`Tee`] shared, so that its data can be read on past the operations.
struct Shared<'run, 'doc, 'data>(Rc<RefCell<Tee<'run, 'doc, 'data>>>);

/// The state a content stream begins with; for a page's, what those before it leave (7.8.2).
#[derive(Clone)]
pub(super) struct Start {
    /// The colours.
    pub colours: Colours,
    /// How deeply it nests in what is drawn, as the renderer counts, which saves fewer states
    /// deeper (8.4.2).
    pub depth: u8,
    /// For a page's: what turning the page grey makes of it.
    pub fate: Fate,
    /// It is a form's, whose caller sets the colours it begins with (8.6.5.6, 8.10.1).
    pub form: bool,
    /// It is a Type 3 glyph's, which begins with `d0` or `d1` (9.6.4).
    pub glyph: bool,
    /// Colour may not be given there, as in an uncoloured pattern's cell (8.7.3.3).
    pub locked: bool,
    /// For a page's: where the renderer begins to read it.
    pub page: Option<Begun>,
    /// The saved states.
    pub saved: Option<Rc<Saved>>,
}

/// A stream's data read on, kept from where it was last given.
struct Tee<'run, 'doc, 'data> {
    /// The data.
    data: Box<dyn Pull + 'data>,
    /// Counts what is held whole.
    job: &'run Job<'doc>,
    /// What was read.
    window: Rc<RefCell<Window>>,
}

/// Bytes read and not yet given or let go.
#[derive(Default)]
struct Window {
    /// The bytes.
    bytes: Vec<u8>,
    /// The offset of the first byte neither given nor passed; where before `start`, those
    /// between were let go unread.
    given: u64,
    /// The last byte given is a regular character, which one written next would join (7.2.3).
    joined: bool,
    /// The offset of the first of `bytes`.
    start: u64,
    /// Every byte read is held: an inline image's.
    whole: bool,
}

impl Colours {
    /// Those of `state`.
    pub(super) fn of(state: &State) -> Self {
        Self {
            fill: state.fill.clone(),
            fill_space: state.fill_space.clone(),
            font: state.text.font.clone(),
            intent: state.intent,
            stroke: state.stroke.clone(),
            stroke_space: state.stroke_space.clone(),
        }
    }

    /// Sets them in `state`.
    pub(super) fn onto(&self, state: &mut State) {
        state.fill.clone_from(&self.fill);
        state.fill_space.clone_from(&self.fill_space);
        state.text.font.clone_from(&self.font);
        state.intent = self.intent;
        state.stroke.clone_from(&self.stroke);
        state.stroke_space.clone_from(&self.stroke_space);
    }
}

impl Drop for Saved {
    fn drop(&mut self) {
        // In turn, not nested: the stack is small on WebAssembly.
        let mut next = self.below.take();
        while let Some(found) = next {
            next = Rc::try_unwrap(found)
                .ok()
                .and_then(|mut owned| owned.below.take());
        }
    }
}

impl Saved {
    /// The states saved of `top` not yet counted as held: now counted.
    pub(super) fn count(top: Option<&Rc<Self>>) -> usize {
        let (mut count, mut next) = (0_usize, top);
        while let Some(found) = next
            && !found.counted.replace(true)
        {
            count = count.saturating_add(1);
            next = found.below.as_ref();
        }
        count
    }

    /// The states saved in `top`.
    pub(super) fn depth(top: Option<&Rc<Self>>) -> usize {
        top.map_or(0, |found| found.depth)
    }

    /// The colours saved last on `top`, taken off.
    pub(super) fn pop(top: &mut Option<Rc<Self>>) -> Option<Colours> {
        let found = top.take()?;
        top.clone_from(&found.below);
        Some(found.colours.clone())
    }

    /// Saves `colours` on `top`.
    pub(super) fn push(top: &mut Option<Rc<Self>>, colours: Colours) {
        let depth = Self::depth(top.as_ref()).saturating_add(1);
        *top = Some(Rc::new(Self {
            below: top.take(),
            colours,
            counted: Cell::new(false),
            depth,
        }));
    }
}

impl Start {
    /// As content begins (8.4.1).
    pub(super) fn initial() -> Self {
        Self {
            colours: Colours::of(&State::new(Matrix::identity(), Area::default())),
            depth: 0,
            fate: Fate::Rewritten,
            form: false,
            glyph: false,
            locked: false,
            page: None,
            saved: None,
        }
    }
}

impl Make for Recoloured<'_> {
    fn write(&self, out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>) -> Result<(), PdfError> {
        if self.coding == Coding::Plain {
            return self.emit(out).map(|_outcome| ());
        }
        let mut packed = Packed::new(self.coding, out);
        let _outcome: Outcome = self.emit(&mut |bytes| packed.write(bytes))?;
        packed.finish()
    }
}

impl Recoloured<'_> {
    /// Writes it to `out`; what that gives.
    fn emit(
        &self,
        out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>,
    ) -> Result<Outcome, PdfError> {
        let start = &self.context.start;
        if start.page.is_some() && start.fate != Fate::Rewritten {
            return Ok(if start.fate == Fate::Kept {
                Outcome::Same
            } else {
                Outcome::Changed
            });
        }
        within(self.objects, &self.overlay, self.progress, |job| {
            run_on(job, &self.context.resources, |run| {
                start.colours.onto(&mut run.state);
                (run.depth, run.locked_color) = (start.depth, start.locked);
                let mut saved = start.saved.clone();
                let codings = (self.deflates, self.context.quality, self.context.named);
                if let Some(begun) = start.page.as_ref() {
                    return joined(run, (&mut saved, begun), out, codings);
                }
                let Some(opened) = readable(self.open(job))? else {
                    return Ok(Outcome::Broken);
                };
                rewrite(
                    run,
                    (&mut saved, start.form, start.glyph),
                    opened,
                    out,
                    codings,
                )
            })
        })
    }

    /// Its data, decoded.
    fn open<'job>(&self, job: &Job<'job>) -> Result<Box<dyn Pull + 'job>, PdfError> {
        let objects = job.objects;
        let stored = as_stored(objects, &self.data)?;
        Ok(staged(objects, &job.overlay, stored, self.filters.clone())?.0)
    }
}

impl Pull for Shared<'_, '_, '_> {
    fn pull(&mut self, buf: &mut [u8]) -> Result<usize, PdfError> {
        self.0.borrow_mut().pull(buf)
    }
}

impl Pull for Tee<'_, '_, '_> {
    fn pull(&mut self, buf: &mut [u8]) -> Result<usize, PdfError> {
        let count = self.data.pull(buf)?;
        self.window
            .borrow_mut()
            .take(self.job, buf.get(..count).unwrap_or_default())?;
        Ok(count)
    }
}

impl Window {
    /// Whether no byte was read.
    const fn empty(&self) -> bool {
        self.start == 0 && self.bytes.is_empty()
    }

    /// Gives the bytes not given up to offset `to` that lie in `span` to `out`, or where some
    /// before them were let go unread a line end for them, and lets them go.
    fn give(
        &mut self,
        to: u64,
        span: [u64; 2],
        out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>,
    ) -> Result<(), PdfError> {
        let [first, end] = span;
        let (low, high) = (self.given.max(first), to.min(end).min(self.read()));
        if low < high {
            if self.given < self.start {
                // White space and comments, the renderer passes over (7.2.3, 7.2.4).
                out(b"\n")?;
                self.joined = false;
            } else {
                let bytes = self
                    .bytes
                    .get(self.place(low)..self.place(high))
                    .unwrap_or_default();
                out(bytes)?;
                self.joined = bytes.last().copied().is_some_and(is_regular);
            }
        }
        self.skip(to);
        Ok(())
    }

    /// Writes white space to `out` where what is written next would join the last byte given
    /// (7.2.3).
    fn part(&mut self, out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>) -> Result<(), PdfError> {
        if mem::take(&mut self.joined) {
            out(b" ")?;
        }
        Ok(())
    }

    /// Where in `bytes` offset `at` is.
    fn place(&self, at: u64) -> usize {
        usize::try_from(at.saturating_sub(self.start))
            .unwrap_or(usize::MAX)
            .min(self.bytes.len())
    }

    /// The offset after the last byte read.
    fn read(&self) -> u64 {
        self.start.saturating_add(size(self.bytes.len()))
    }

    /// Writes with `write` to `out` what replaces an operation; what is written next joins it
    /// where it ends in a regular character (7.2.3).
    fn replace<F>(
        &mut self,
        out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>,
        write: F,
    ) -> Result<(), PdfError>
    where
        F: FnOnce(&mut dyn FnMut(&[u8]) -> Result<(), PdfError>) -> Result<(), PdfError>,
    {
        let mut last = None;
        let written = write(&mut |bytes: &[u8]| {
            if let Some(&byte) = bytes.last() {
                last = Some(byte);
            }
            out(bytes)
        });
        if let Some(byte) = last {
            self.joined = is_regular(byte);
        }
        written
    }

    /// Lets the bytes up to offset `to` go, not given.
    fn skip(&mut self, to: u64) {
        self.given = self.given.max(to.min(self.read()));
        let end = self.place(self.given);
        if end >= KEPT {
            drop(self.bytes.drain(..end));
            self.start = self.start.saturating_add(size(end));
        }
    }

    /// Damage stops the content at the operation begun at offset `at`: where it begins in `span`
    /// and some of it was let go unread, what stops the renderer as well is given in its place
    /// (7.8.2).
    fn stop(
        &mut self,
        at: u64,
        span: [u64; 2],
        out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>,
    ) -> Result<(), PdfError> {
        let [first, end] = span;
        if at >= self.start || !(first..end).contains(&at) {
            return Ok(());
        }
        self.give(at, span, out)?;
        // A dictionary whose key is no name (7.3.7).
        out(b"<<0>>")?;
        self.skip(u64::MAX);
        Ok(())
    }

    /// Takes in `fresh`, held whole and counted in `job` while [`Self::whole`], else the oldest
    /// let go past [`HELD`] bytes.
    fn take(&mut self, job: &Job<'_>, fresh: &[u8]) -> Result<(), PdfError> {
        let length = self.bytes.len().saturating_add(fresh.len());
        if self.whole {
            job.reserve(size(length))?;
        }
        self.bytes.extend_from_slice(fresh);
        if !self.whole && length > HELD.saturating_mul(2) {
            let cut = length.saturating_sub(HELD);
            drop(self.bytes.drain(..cut));
            self.start = self.start.saturating_add(size(cut));
        }
        Ok(())
    }
}

/// Writes the operation `name` of `operands` to `out` anew, as the renderer keeps it: no
/// comment, and of its operands those it keeps (7.2.4, 7.8.2).
fn anew(
    operands: &[Object],
    name: &[u8],
    out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>,
) -> Result<(), PdfError> {
    for operand in operands {
        let mut text = String::new();
        operand.clone().syntax(&mut text);
        text.push(' ');
        out(text.as_bytes())?;
    }
    out(name)
}

/// What replaces the colour operator `name` the stream runs, as `replaced`, stroking where
/// `stroking`, the grey it painted with `before`: nothing for a grey written that the stream set
/// and still paints with, which `own` tells and is told of (8.4.2, 8.6.8).
fn again(
    run: &Run<'_, '_>,
    (own, stroking): (&mut Own, bool),
    (name, before): (&[u8], Option<String>),
    replaced: Option<Replaced>,
) -> Option<Replaced> {
    let written = matches!(replaced, Some(Replaced::Text(ref text)) if !text.is_empty());
    // As it is, it sets the grey.
    let kept = replaced.is_none() && !run.locked_color && matches!(name, b"g" | b"G");
    let Some(slot) = own.now.get_mut(usize::from(stroking)) else {
        return replaced;
    };
    let set = mem::replace(slot, *slot || written || kept);
    if set && written && before.is_some() && before == solid(&run.state, stroking) {
        return Some(Replaced::Text(Vec::new()));
    }
    replaced
}

/// The content stream `entries` and `data` of `run` and `overlay` drawn in `context`, grey,
/// `changed` its entries grey; none where neither changes. Deflated where smaller, from PDF 1.2,
/// else coded with LZW where smaller (7.4.4).
pub(super) fn change<'run>(
    run: &Rewrite<'run>,
    overlay: &Arc<Overlay>,
    (entries, changed): (&Dictionary, Option<Dictionary>),
    data: &Data,
    context: Context,
) -> Result<Option<(Dictionary, Body<'run>)>, PdfError> {
    let keep = |found: Option<Dictionary>| Ok(found.map(|made| (made, Body::Kept(data.clone()))));
    // FlateDecode is PDF 1.2 (7.4.4).
    let allowed = since(run.version, 2);
    let given = (run.objects, run.progress, allowed);
    let Some(mut made) = made(given, overlay, (entries, data), context)? else {
        return keep(changed);
    };
    let coding = if allowed { Coding::Flate } else { Coding::Lzw };
    let (mut plain, mut coded) = (0_u64, 0_u64);
    let mut counted = |bytes: &[u8]| {
        coded = coded.saturating_add(size(bytes.len()));
        Ok(())
    };
    let mut packed = Packed::new(coding, &mut counted);
    let measured = made.emit(&mut |bytes| {
        plain = plain.saturating_add(size(bytes.len()));
        packed.write(bytes)
    });
    if readable(measured)?.is_none_or(|outcome| outcome != Outcome::Changed) {
        return keep(changed);
    }
    packed.finish()?;
    drop(packed);
    if coded.saturating_add(coding.beside(0, (1, 8))) < plain {
        made.coding = coding;
    }
    let own = changed.unwrap_or_else(|| entries.clone());
    let mut written: Dictionary = own
        .into_iter()
        .filter(|pair| !matches!(pair.0.as_slice(), b"DL" | b"DecodeParms" | b"Filter"))
        .collect();
    if let Some(name) = made.coding.filter() {
        written.push((b"Filter".to_vec(), Object::Name(name.to_vec())));
    }
    let length = if made.coding == Coding::Plain {
        plain
    } else {
        coded
    };
    Ok(Some((written, Body::Made(length, Box::new(made)))))
}

/// The digest of what the content stream `entries` and `data` of `objects` and `overlay`
/// drawn in `context` becomes grey: of its data as stored where it stays. `progress` may
/// cancel.
pub(super) fn digest(
    (objects, progress): (Objects<'_>, Option<&dyn Progress>),
    overlay: &Arc<Overlay>,
    (entries, data): (&Dictionary, &Data),
    context: Context,
) -> Result<[u8; 32], PdfError> {
    // Inline images plain, alike where deflated ones are.
    let Some(made) = made(
        (objects, progress, false),
        overlay,
        (entries, data),
        context,
    )?
    else {
        return Ok([0; 32]);
    };
    // Each block's digest chained, so that little is held.
    let (mut chained, mut block) = ([0_u8; 32], Vec::new());
    let fold = |gathered: &mut Vec<u8>, state: &mut [u8; 32]| {
        let mut joined = state.to_vec();
        joined.extend_from_slice(&sha256(gathered));
        *state = sha256(&joined);
        gathered.clear();
    };
    let outcome = readable(made.emit(&mut |bytes| {
        block.extend_from_slice(bytes);
        if block.len() >= CHUNK {
            fold(&mut block, &mut chained);
        }
        Ok(())
    }))?;
    match outcome {
        None | Some(Outcome::Broken) => return Ok([0; 32]),
        // Alike wherever it stays.
        Some(Outcome::Same) => return Ok([0xFF; 32]),
        Some(Outcome::Changed) => {}
    }
    fold(&mut block, &mut chained);
    Ok(chained)
}

/// The content stream `entries` and `data` of `objects` and `overlay` drawn in `context`, to
/// be turned grey, its inline images deflated where `deflates`; none where its data is external
/// or its filters cannot be read, and so stays (7.3.8.2). `progress` may cancel.
fn made<'run>(
    (objects, progress, deflates): (Objects<'run>, Option<&'run dyn Progress>, bool),
    overlay: &Arc<Overlay>,
    (entries, data): (&Dictionary, &Data),
    context: Context,
) -> Result<Option<Recoloured<'run>>, PdfError> {
    if entries.iter().any(|pair| pair.0 == b"F") {
        return Ok(None);
    }
    let Some(filters) = readable(stream::filters(objects, overlay, entries.clone()))? else {
        return Ok(None);
    };
    Ok(Some(Recoloured {
        coding: Coding::Plain,
        context,
        data: data.clone(),
        deflates,
        filters,
        objects,
        overlay: Arc::clone(overlay),
        progress,
    }))
}

/// A colour operator `name` of `operands` run; what replaces it: `g` or `G` of the grey of the
/// colour set, for an uncoloured pattern its grey and name, or in a space that paints nothing,
/// which turns one of one component, one operand; nothing for `sc`, `SC`, `scn` or `SCN`
/// that the renderer refuses, whose operands a grey space might take; none where it stays
/// (8.6.6.4, 8.6.8, 8.7.3.3).
pub(super) fn colour(
    run: &mut Run<'_, '_>,
    name: &[u8],
    operands: &[Object],
) -> Result<Option<Vec<u8>>, PdfError> {
    // Ignored where colour may not be given (8.7.3.3, 9.6.4).
    if run.locked_color {
        return Ok(None);
    }
    let set = paint::color(run, name, operands);
    if matches!(name, b"sc" | b"SC" | b"scn" | b"SCN") {
        let message = "an operator or its objects are malformed";
        if run.job.tolerate(set, "8.6.8", message)?.is_none() {
            return Ok(Some(Vec::new()));
        }
    } else {
        set?;
    }
    // `g` stays unless a default space maps it (8.6.5.6).
    if matches!(name, b"g" | b"G")
        && data::named(run.job, &run.scope, Category::ColorSpace, b"DefaultGray")?.is_none()
    {
        return Ok(None);
    }
    let stroking = name.first().is_some_and(u8::is_ascii_uppercase);
    let state: &State = &run.state;
    let (fill, selected) = if stroking {
        (&state.stroke, &state.stroke_space)
    } else {
        (&state.fill, &state.fill_space)
    };
    let setting = if stroking { "G" } else { "g" };
    if matches!(*selected, Selected::Pattern(_)) && matches!(name, b"cs" | b"CS") {
        return Ok(None);
    }
    Ok(match *fill {
        Fill::Solid(found) => Some(format!("{} {setting}", decimal(grey(found))).into_bytes()),
        Fill::Pattern(ref found) => {
            let key = operands.last().and_then(data::name);
            match (found.color, key, operands.len() > 1) {
                (Some(tint), Some(pattern), true) => {
                    let mut text = decimal(grey(tint));
                    text.push(' ');
                    write_name(&mut text, pattern);
                    text.push(' ');
                    text.push_str(if stroking { "SCN" } else { "scn" });
                    Some(text.into_bytes())
                }
                _ => None,
            }
        }
        Fill::None
            if matches!(*selected, Selected::Space(_))
                && matches!(name, b"sc" | b"SC" | b"scn" | b"SCN") =>
        {
            let mut text = b"0 ".to_vec();
            text.extend_from_slice(name);
            Some(text)
        }
        Fill::None => None,
    })
}

/// `Do` of `operands`, a state saved where `room`: for a form whose resources give the colours
/// still initial another grey, what sets that grey for it alone: `q`, the `g` or `G` of each, the
/// operation and `Q`; none where none does (8.6.5.6, 8.10.1).
pub(super) fn form(
    run: &mut Run<'_, '_>,
    operands: &[Object],
    room: bool,
) -> Result<Option<Vec<u8>>, PdfError> {
    let job = run.job;
    let initial = [&run.state.fill_space, &run.state.stroke_space]
        .map(|space| matches!(*space, Selected::Initial));
    if !room || initial == [false; 2] {
        return Ok(None);
    }
    let key = name_operand(job, operands, 0)?;
    let Some(found) = data::named(job, &run.scope, Category::XObject, key)? else {
        return Ok(None);
    };
    let kind = data::entry(job, found.value(), b"Subtype")?;
    let resources = data::entry(job, found.value(), b"Resources")?;
    if data::name(kind.value()) != Some(b"Form".as_slice())
        || matches!(*resources.value(), Object::Null)
        || resources.same(&run.scope.resources)
    {
        return Ok(None);
    }
    // Converted as the form begins, which changes only those initial.
    let caller = (run.state.clone(), Rc::clone(&run.scope));
    run.scope = Rc::new(Scope::new(resources));
    let set = opening(run);
    (run.state, run.scope) = caller;
    let Some(text) = set? else {
        return Ok(None);
    };
    let mut made = b"q\n".to_vec();
    made.extend_from_slice(&text);
    anew(operands, b"Do", &mut |bytes| {
        made.extend_from_slice(bytes);
        Ok(())
    })?;
    made.extend_from_slice(b"\nQ");
    Ok(Some(made))
}

/// `gs` or `ri` of `operands` run as far as colour needs: the rendering intent it sets, which
/// converts the colours again (8.4.5, 8.6.5.8); what follows it: the `g`, `G`, `scn` or `SCN`
/// of each colour whose grey that changes, none where none.
pub(super) fn intent(
    run: &mut Run<'_, '_>,
    name: &[u8],
    operands: &[Object],
) -> Result<Option<Vec<u8>>, PdfError> {
    let before = [run.state.fill.clone(), run.state.stroke.clone()];
    if name == b"gs" {
        let job = run.job;
        let key = name_operand(job, operands, 0)?;
        if let Some(found) = data::named(job, &run.scope, Category::ExtGState, key)? {
            // As the walk sets it.
            let font = stated(run, found.id(), data::stored(found.value(), b"Font"));
            let message = "a graphics state parameter is malformed";
            let _set: Option<()> = job.tolerate(font, "8.4.5", message)?;
            state::parameter(run, found.id(), b"RI", data::stored(found.value(), b"RI"))?;
        }
    } else {
        state::operator(run, &mut Vec::new(), name, operands)?;
    }
    regreyed(run, &before)
}

/// Runs a page's content from where `begun` tells on `run`, its saved states in `saved`, giving
/// the stream `begun` places grey to `out`, its inline images coded as `codings` allow; what
/// that gives. The content is read as the renderer reads it, the stream's part of each operation
/// copied, or the replacement where it begins; where the content stops, the rest stays, so that it
/// stops there again (7.8.2).
fn joined(
    run: &mut Run<'_, '_>,
    (saved, begun): (&mut Option<Rc<Saved>>, &Begun),
    out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>,
    codings: Codings,
) -> Result<Outcome, PdfError> {
    let job = run.job;
    let track = RefCell::new(Track::default());
    let items = begun.items.get(begun.from..).unwrap_or_default();
    let parts = Box::new(Joined::tracked(job, (items, begun.skip), &track));
    let place = begun.index.saturating_sub(begun.from);
    let span = || {
        let read = track.borrow();
        let [start, end] = read.span(place);
        let [next, _] = read.span(place.saturating_add(1));
        [start, end, next]
    };
    let window = Rc::new(RefCell::new(Window::default()));
    let tee = Rc::new(RefCell::new(Tee {
        data: Box::new(Ending::new(job, parts)),
        job,
        window: Rc::clone(&window),
    }));
    // Boxed: the stack is small on WebAssembly.
    let mut operations = Box::new(Operations::new(Box::new(Shared(Rc::clone(&tee)))));
    let (mut operands, mut outcome) = (Vec::new(), Outcome::Same);
    let mut first = begun.initial;
    let (mut glyphs, mut own) = (Glyphs::new(), Own::default());
    loop {
        let read = operations.next(job, &mut operands);
        let Some(next) = job.tolerate(read, "7.8.2", "a content stream is damaged")? else {
            let [start, end, _] = span();
            window
                .borrow_mut()
                .stop(operations.begun(), [start, end], out)?;
            let mut buffer = [0; 0x400];
            while span().get(1) == Some(&u64::MAX) && tee.borrow_mut().pull(&mut buffer)? > 0 {
                let [low, high, _] = span();
                window.borrow_mut().give(u64::MAX, [low, high], out)?;
            }
            break;
        };
        let Some(name) = next else {
            break;
        };
        let from = begins(&mut operations, name.bytes());
        let [_, ending, _] = span();
        if from >= ending {
            break;
        }
        let given = (name.bytes(), operands.as_slice(), from);
        let reading = (&mut *operations, &*window);
        let state = (
            &mut *saved,
            &mut glyphs,
            &mut own,
            codings,
            mem::take(&mut first),
        );
        if operate(run, state, reading, given, &span, &mut *out)? {
            outcome = Outcome::Changed;
        }
        let [_, ended, _] = span();
        if operations.input().position() >= ended {
            break;
        }
    }
    let [start, end, _] = span();
    window.borrow_mut().give(u64::MAX, [start, end], out)?;
    Ok(outcome)
}

/// The name the resources of `run` give `pattern` by; none where none does (7.8.3).
fn keyed(run: &Run<'_, '_>, pattern: &Resolved) -> Result<Option<Vec<u8>>, PdfError> {
    let Some(id) = pattern.id() else {
        return Ok(None);
    };
    let listed = data::entry(run.job, run.scope.resources.value(), b"Pattern")?;
    let pairs = data::pairs(listed.value()).map_or(&[][..], Vec::as_slice);
    Ok(pairs
        .iter()
        .find(|pair| matches!(pair.1, Object::Reference(found) if found == id))
        .map(|pair| pair.0.clone()))
}

/// Content begins: its colours converted again, as the renderer converts them there, which a
/// default space may change (8.6.5.6); the `g` or `G` of each whose grey that changes, none
/// where none.
pub(super) fn opening(run: &mut Run<'_, '_>) -> Result<Option<Vec<u8>>, PdfError> {
    let before = [run.state.fill.clone(), run.state.stroke.clone()];
    paint::retint(run)?;
    regreyed(run, &before)
}

/// Runs the operation `name` of `operands`, begun at offset `from`, read by `operations`,
/// giving it grey to `out` from `window` as far as it lies in the stream `span` gives where
/// its data begins and ends and the next begins, its inline images coded as `codings` allow,
/// the colours content begins with set before it where `first`, what was read of Type 3 glyphs
/// in `glyphs`; whether that changes it. One longer than [`LONGEST`] is written anew (7.8.2).
fn operate(
    run: &mut Run<'_, '_>,
    (saved, glyphs, own, codings, first): (
        &mut Option<Rc<Saved>>,
        &mut Glyphs,
        &mut Own,
        Codings,
        bool,
    ),
    (operations, window): (&mut Operations<'_>, &RefCell<Window>),
    (name, operands, from): (&[u8], &[Object], u64),
    span: &dyn Fn() -> [u64; 3],
    out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>,
) -> Result<bool, PdfError> {
    let job = run.job;
    job.spend(job::OPERATOR_WORK)?;
    let message = "an operator or its objects are malformed";
    let set = if first {
        job.tolerate(opening(run), "8.6.5.6", message)?.flatten()
    } else {
        None
    };
    let inline = name == b"BI";
    // It may stay as it is.
    window.borrow_mut().whole = inline;
    let stroking = side(name);
    let painted = stroking.and_then(|found| solid(&run.state, found));
    let stepped = step(
        run,
        (saved, glyphs, own, codings),
        operations,
        (name, operands),
    );
    let ran = stepped.is_ok();
    let tolerated = job.tolerate(stepped, "7.8.2", message)?.flatten();
    let after = operations.input().position();
    let [start, end, next] = span();
    let mut held = window.borrow_mut();
    held.whole = false;
    let mine = (start..end).contains(&from);
    let replaced = match stroking {
        Some(found) if mine && ran => again(run, (own, found), (name, painted), tolerated),
        Some(_) | None => tolerated,
    };
    held.give(from, [start, end], out)?;
    if mine && let Some(text) = set.as_ref() {
        held.part(out)?;
        held.replace(out, |put| put(text))?;
    }
    // An inline image across streams stays as it is.
    let within = start <= from && after <= next;
    let made = replaced.filter(|found| within || !matches!(*found, Replaced::Image(_)));
    let short = after.saturating_sub(from) <= LONGEST;
    if made.is_none() && (inline || short) {
        held.give(after, [start, end], out)?;
        return Ok(mine && set.is_some());
    }
    if let Some(Replaced::Around(before, behind)) = made {
        if mine {
            held.part(out)?;
            held.replace(out, |put| put(&before))?;
        }
        if within && short {
            held.give(after, [start, end], out)?;
        } else {
            if mine {
                held.part(out)?;
                held.replace(out, |put| anew(operands, name, put))?;
            }
            held.skip(after);
        }
        if mine {
            held.replace(out, |put| put(&behind))?;
        }
        return Ok(from < end && start < after);
    }
    // Written anew, it changes the stream only where it crosses an end.
    let crossing = made.is_some() || from < start || after > end;
    let changes = (mine && set.is_some()) || (from < end && start < after && crossing);
    if mine {
        // Nothing written needs no white space before it.
        if !matches!(made, Some(Replaced::Text(ref text)) if text.is_empty()) {
            held.part(out)?;
        }
        match made {
            Some(Replaced::Image(image)) => held.replace(out, |put| image.write(run, put))?,
            Some(Replaced::Text(text)) => held.replace(out, |put| put(&text))?,
            Some(Replaced::Around(..)) | None => {
                held.replace(out, |put| anew(operands, name, put))?;
            }
        }
    }
    held.skip(after);
    Ok(changes)
}

/// What sets the colours of `run` that paint another grey than `before`, the fill's and the
/// stroke's: `g` or `G`, for an uncoloured pattern its grey and name and `scn` or `SCN`; none
/// where none does (8.6.8, 8.7.3.3).
fn regreyed(run: &Run<'_, '_>, before: &[Fill; 2]) -> Result<Option<Vec<u8>>, PdfError> {
    let state = &run.state;
    let mut text = String::new();
    let current = [(&state.fill, false), (&state.stroke, true)];
    for (earlier, (now, stroking)) in before.iter().zip(current) {
        let tone = toned(now).map(decimal);
        if tone == toned(earlier).map(decimal) {
            continue;
        }
        let Some(found) = tone else {
            continue;
        };
        let setting = match *now {
            Fill::Pattern(ref paint) => {
                let Some(key) = keyed(run, &paint.pattern)? else {
                    continue;
                };
                let mut named = String::new();
                write_name(&mut named, &key);
                format!("{named} {}", if stroking { "SCN" } else { "scn" })
            }
            Fill::None | Fill::Solid(_) => String::from(if stroking { "G" } else { "g" }),
        };
        text.push_str(&found);
        text.push(' ');
        text.push_str(&setting);
        text.push('\n');
    }
    Ok((!text.is_empty()).then(|| text.into_bytes()))
}

/// Runs the content `data` on `run`, its saved states in `saved`, a form's where `form`, a
/// glyph's where `glyph`, giving it grey to `out`, its inline images coded as `codings` allow,
/// cut after its last operation where damage ends it; what that gives. Data that stops decoding
/// ends there, as the renderer ends it (7.8.2).
fn rewrite(
    run: &mut Run<'_, '_>,
    (saved, form, glyph): (&mut Option<Rc<Saved>>, bool, bool),
    data: Box<dyn Pull + '_>,
    out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>,
    codings: Codings,
) -> Result<Outcome, PdfError> {
    let job = run.job;
    let earlier = job.damaged.replace(false);
    let window = Rc::new(RefCell::new(Window::default()));
    let tee = Tee {
        data: Box::new(Ending::new(job, data)),
        job,
        window: Rc::clone(&window),
    };
    // Boxed: the stack is small on WebAssembly.
    let mut operations = Box::new(Operations::new(Box::new(tee)));
    let mut operands = Vec::new();
    let whole = || [0, u64::MAX, u64::MAX];
    // A form's caller sets the colours it begins with, which are converted here unwritten.
    let (mut outcome, mut cut, mut first, mut unwritten) = (Outcome::Same, false, !form, form);
    let (mut glyphs, mut own) = (Glyphs::new(), Own::default());
    loop {
        let read = operations.next(job, &mut operands);
        let Some(next) = job.tolerate(read, "7.8.2", "a content stream is damaged")? else {
            cut = true;
            break;
        };
        let Some(name) = next else {
            break;
        };
        if mem::take(&mut unwritten) {
            let message = "an operator or its objects are malformed";
            let _set: Option<Option<Vec<u8>>> = job.tolerate(opening(run), "8.6.5.6", message)?;
        }
        let from = begins(&mut operations, name.bytes());
        // A glyph's colours are set after `d0`; after `d1`, which takes them away, its caller
        // sets them (9.6.4).
        let metrics = glyph && matches!(name.bytes(), b"d0" | b"d1");
        if metrics && name.bytes() == b"d1" && operands.len() >= 6 {
            run.locked_color = true;
        }
        let opens = !metrics && mem::take(&mut first);
        let given = (name.bytes(), operands.as_slice(), from);
        let reading = (&mut *operations, &*window);
        let state = (&mut *saved, &mut glyphs, &mut own, codings, opens);
        if operate(run, state, reading, given, &whole, &mut *out)? {
            outcome = Outcome::Changed;
        }
    }
    let mut held = window.borrow_mut();
    if job.damaged.replace(earlier) && held.empty() {
        return Ok(Outcome::Broken);
    }
    if cut {
        return Ok(Outcome::Changed);
    }
    held.give(u64::MAX, [0, u64::MAX], out)?;
    Ok(outcome)
}

/// Runs the operator `name` as far as colour needs, the colours saved in `saved`, what was read
/// of Type 3 glyphs in `glyphs`, inline images coded as `codings` allow; what replaces it, none
/// where it stays.
fn step(
    run: &mut Run<'_, '_>,
    (saved, glyphs, own, codings): (&mut Option<Rc<Saved>>, &mut Glyphs, &mut Own, Codings),
    operations: &mut Operations<'_>,
    (name, operands): (&[u8], &[Object]),
) -> Result<Option<Replaced>, PdfError> {
    let Some(count) = interpret::arity(name) else {
        return Ok(None);
    };
    let Some(surplus) = operands.len().checked_sub(count) else {
        return Ok(None);
    };
    let all = matches!(name, b"sc" | b"SC" | b"scn" | b"SCN");
    let given = operands
        .get(if all { 0 } else { surplus }..)
        .unwrap_or_default();
    match name {
        b"q" => {
            // As the renderer caps them (8.4.2).
            if Saved::depth(saved.as_ref()) >= job::SAVED >> run.depth.min(6) {
                return Err(run.job.capped());
            }
            Saved::push(saved, Colours::of(&run.state));
            own.saved.push(own.now);
            Ok(None)
        }
        b"Q" => {
            match Saved::pop(saved) {
                Some(colours) => {
                    colours.onto(&mut run.state);
                    own.now = own.saved.pop().unwrap_or_default();
                }
                None => run.job.warn("8.4.2", "Q without q")?,
            }
            Ok(None)
        }
        b"gs" | b"ri" => {
            let Some(after) = intent(run, name, given)? else {
                return Ok(None);
            };
            let mut text = Vec::new();
            anew(given, name, &mut |bytes| {
                text.extend_from_slice(bytes);
                Ok(())
            })?;
            text.push(b'\n');
            text.extend_from_slice(&after);
            Ok(Some(Replaced::Text(text)))
        }
        b"cs" | b"CS" | b"g" | b"G" | b"k" | b"K" | b"rg" | b"RG" | b"sc" | b"SC" | b"scn"
        | b"SCN" => Ok(colour(run, name, given)?.map(Replaced::Text)),
        b"Do" => {
            let room = Saved::depth(saved.as_ref()) < job::SAVED >> run.depth.min(6);
            Ok(form(run, given, room)?.map(Replaced::Text))
        }
        b"BI" => Ok(picture::inline(run, operations, codings)?
            .map(|found| Replaced::Image(Box::new(found)))),
        b"Tf" => {
            procedural(run, given)?;
            Ok(None)
        }
        b"'" | b"\"" | b"Tj" | b"TJ" => Ok(shown(run, glyphs, name, given)?
            .map(|[before, behind]| Replaced::Around(before, behind))),
        _ => Ok(None),
    }
}

/// `name` of `operands` showing a `d1` glyph of a Type 3 font with resources of its own (9.6.4):
/// what sets its greys before it and `run`'s after, none where alike; `glyphs` holds those read.
pub(super) fn shown(
    run: &mut Run<'_, '_>,
    glyphs: &mut Glyphs,
    name: &[u8],
    operands: &[Object],
) -> Result<Option<[Vec<u8>; 2]>, PdfError> {
    let job = run.job;
    let Some(font) = run.state.text.font.as_ref().map(Rc::clone) else {
        return Ok(None);
    };
    let Some(procedures) = font.procedures() else {
        return Ok(None);
    };
    let Some(resources) = procedures
        .resources()
        .filter(|found| !found.same(&run.scope.resources))
        .cloned()
    else {
        return Ok(None);
    };
    // Converted as a glyph begins: only the colours still initial change (8.6.5.6).
    let before = [run.state.fill.clone(), run.state.stroke.clone()];
    let scope = mem::replace(&mut run.scope, Rc::new(Scope::new(resources)));
    let retinted = paint::retint(run);
    run.scope = scope;
    let set = retinted.and_then(|()| regreyed(run, &before));
    let [fill, stroke] = before;
    let after = [
        mem::replace(&mut run.state.fill, fill),
        mem::replace(&mut run.state.stroke, stroke),
    ];
    let Some(setting) = set? else {
        return Ok(None);
    };
    let strings: Vec<&[u8]> = if name == b"TJ" {
        operands
            .first()
            .and_then(data::items)
            .unwrap_or_default()
            .iter()
            .filter_map(data::text)
            .collect()
    } else {
        operands.last().and_then(data::text).into_iter().collect()
    };
    for bytes in strings {
        let mut rest = bytes;
        while !rest.is_empty() {
            job.spend(GLYPH_WORK)?;
            let Some(code) = font.next(job, rest)? else {
                break;
            };
            rest = rest.get(code.length.max(1)..).unwrap_or_default();
            if let Some(id) = procedures.stream(code.selector)
                && taken(run, glyphs, id)?
            {
                // On lines of their own, apart from what is around them.
                let mut ahead = b"\n".to_vec();
                ahead.extend_from_slice(&setting);
                let mut back = b"\n".to_vec();
                back.extend_from_slice(&regreyed(run, &after)?.unwrap_or_default());
                return Ok(Some([ahead, back]));
            }
        }
    }
    Ok(None)
}

/// Whether the glyph procedure `id` begins with `d1`, taking the colours away, as `glyphs`
/// holds once read; one that cannot be read does not (9.6.4).
fn taken(run: &mut Run<'_, '_>, glyphs: &mut Glyphs, id: ObjectId) -> Result<bool, PdfError> {
    if let Some(&known) = glyphs.get(&id.number) {
        return Ok(known);
    }
    let job = run.job;
    let read = data::resolved(job, Object::Reference(id)).and_then(|found| {
        if !matches!(*found.value(), Object::Stream(..)) {
            return Ok(false);
        }
        let opened = data::open(job, &mut run.caches.streams, &found)?;
        let mut operations = Box::new(Operations::new(Box::new(Ending::new(job, opened))));
        let first = operations.next(job, &mut Vec::new())?;
        Ok(first.is_some_and(|name| name.bytes() == b"d1"))
    });
    let begins = readable(read)?.unwrap_or(false);
    counted(job.objects, glyphs.len())?;
    let _before: Option<bool> = glyphs.insert(id.number, begins);
    Ok(begins)
}

/// Whether the colour operator `name` strokes; none for another operator (8.6.8).
pub(super) fn side(name: &[u8]) -> Option<bool> {
    matches!(
        name,
        b"cs" | b"CS" | b"g" | b"G" | b"k" | b"K" | b"rg" | b"RG" | b"sc" | b"SC" | b"scn" | b"SCN"
    )
    .then(|| name.first().is_some_and(u8::is_ascii_uppercase))
}

/// The grey, as written, of the colour `state` strokes with where `stroking`, else fills with;
/// none for no colour (8.6.8).
fn solid(state: &State, stroking: bool) -> Option<String> {
    let paint = if stroking { &state.stroke } else { &state.fill };
    match *paint {
        Fill::Solid(found) => Some(decimal(grey(found))),
        Fill::None | Fill::Pattern(_) => None,
    }
}

/// The grey `fill` paints: for an uncoloured pattern its colour's; none for a coloured one, or
/// none.
fn toned(fill: &Fill) -> Option<u16> {
    match *fill {
        Fill::Pattern(ref paint) => paint.color.map(grey),
        Fill::Solid(found) => Some(grey(found)),
        Fill::None => None,
    }
}
