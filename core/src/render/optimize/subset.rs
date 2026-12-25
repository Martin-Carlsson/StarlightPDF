//! Fonts written with only the glyphs shown, each glyph keeping its number, and named as subsets;
//! the fonts of form fields stay whole (ISO 32000-2:2020, 9.9, 9.9.2, 12.7.4.3).

mod walk;

use alloc::collections::btree_map::Entry;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::sync::Arc;
use core::cell::{Cell, RefCell};

use crate::PdfError;
use crate::font_program::Program;
use crate::font_program::subset::smaller;
use crate::limits::mapped;
use crate::objects::ObjectId;
use crate::overlay::{Data, Dictionary, Object, Overlay};
use crate::progress::Progress;
use crate::pull::Pull;
use crate::render::data;
use crate::render::job::Job;
use crate::render::optimize::resample::{Coding, Packed};
use crate::render::optimize::walk::within;
use crate::render::optimize::{counted, kept, readable};
use crate::render::{OPERATION, allocate};
use crate::store::{Bounds, Held, Objects, Store};
use crate::stream::{self, as_stored, staged};
use crate::writer::{Body, CHUNK, Change, Rewrite, Written, digits, external, since, size};

/// The fewest bytes a reference takes: `1 0 R` (7.3.10).
const REFERENCE: u64 = 5;

/// The letters of a subset's tag (9.9.2).
const TAG: usize = 6;

/// The tags there are: 26 letters each.
const TAGS: u32 = 308_915_776;

/// A program's dictionary and data as written.
type Made = (Dictionary, Arc<[u8]>);

/// Where in a font or font descriptor its name is, the name and the program it names.
type Naming = (usize, Vec<u8>, ObjectId);

/// How fonts lose the glyphs not shown.
pub(crate) struct Subset {
    /// What its maps hold, taken from the memory budget.
    held: RefCell<Held>,
    /// The program kept for each merged one, by number.
    kept: RefCell<BTreeMap<u32, u32>>,
    /// Whether each program kept, by number, loses glyphs, decided once: its names and data agree.
    losing: RefCell<BTreeMap<u32, bool>>,
    /// The programs that lose glyphs, by number, as written, until written.
    made: RefCell<BTreeMap<u32, Made>>,
    /// Per program kept that content lists or shows, by number, the most bytes tagging its names
    /// adds and its subset's tag, once read.
    names: RefCell<Option<BTreeMap<u32, (u64, u32)>>>,
    /// The document, checked unchanged as programs are subset.
    overlay: Arc<Overlay>,
    /// The glyphs shown of each program content lists or shows, by number.
    used: walk::Used,
    /// The programs that stay whole, by number.
    whole: BTreeSet<u32>,
}

impl Subset {
    /// Takes `bytes` more from the memory budget, for its maps.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) where they do not fit.
    fn charge(&self, bytes: u64) -> Result<(), PdfError> {
        self.held.borrow_mut().take(bytes, OPERATION)
    }

    /// The number of the program kept for the program `number`, merged or not.
    fn first(&self, number: u32) -> u32 {
        self.kept.borrow().get(&number).copied().unwrap_or(number)
    }

    /// Whether the program `id` loses glyphs, as written: with those merged with it.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) or
    /// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an object or stored data it
    /// cannot read, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or
    /// the policy's objects, [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails,
    /// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
    /// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
    /// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) from pacing; a program that cannot
    /// be read or subset does not lose glyphs.
    fn loses(&self, run: &Rewrite<'_>, id: ObjectId) -> Result<bool, PdfError> {
        let first = self.first(id.number);
        if let Some(known) = self.losing.borrow().get(&first) {
            return Ok(*known);
        }
        let alike = |number: &u32| self.first(*number) == first;
        let shown = self.used.keys().any(alike);
        let decided = if !shown || self.whole.iter().any(alike) {
            false
        } else if let Object::Stream(entries, data) = run.overlay.resolve(run.objects, id)? {
            // Subset only where held, counted, until written: its names and data agree.
            match self.written(run, (&entries, &data), first)? {
                Some((changed, bytes)) => {
                    let length = size(bytes.len());
                    let fits = run.objects.fits_room(length).is_ok();
                    if fits {
                        self.charge(mapped::<u32, Made>(1))?;
                        let holding = run.bounds.holding.get();
                        run.bounds.set_holding(holding.saturating_add(length));
                        let _before: Option<Made> = self
                            .made
                            .borrow_mut()
                            .insert(first, (changed, Arc::from(bytes)));
                    }
                    fits
                }
                None => false,
            }
        } else {
            false
        };
        self.charge(mapped::<u32, bool>(1))?;
        let _before: Option<bool> = self.losing.borrow_mut().insert(first, decided);
        Ok(decided)
    }

    /// The `BaseFont` or `FontName` of the font or font descriptor `entries`, tagged where its
    /// program loses glyphs; none for another (9.9.2).
    ///
    /// # Errors
    ///
    /// As [`Self::loses`]: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) or
    /// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an object or stored data it
    /// cannot read, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or
    /// the policy's objects, [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails,
    /// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
    /// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
    /// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) from pacing; a program that cannot
    /// be read or subset does not lose glyphs.
    fn named(
        &self,
        run: &Rewrite<'_>,
        entries: &Dictionary,
    ) -> Result<Option<(usize, Vec<u8>)>, PdfError> {
        let Some((at, name, id)) = naming(run.objects, run.overlay, entries)? else {
            return Ok(None);
        };
        if !self.loses(run, id)? {
            return Ok(None);
        }
        // Merged copies are one program, of one tag.
        let tag = self.untagged(run, self.first(id.number))?.1;
        Ok(Some((at, tagged(&name, tag))))
    }

    /// How the fonts of the document of `store` and `overlay`, walked in `bounds`, lose the glyphs
    /// not shown; none when some content cannot be read. `progress` may cancel.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
    /// [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails,
    /// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when progress cancels,
    /// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed; content
    /// that cannot be read or is past a limit gives none.
    pub(crate) fn new(
        (store, bounds): (&Arc<Store>, &Bounds),
        overlay: &Arc<Overlay>,
        progress: Option<&dyn Progress>,
    ) -> Result<Option<Self>, PdfError> {
        Ok(
            walk::glyphs((store, bounds), overlay, progress)?.map(|(used, whole, held)| Self {
                held: RefCell::new(held),
                kept: RefCell::default(),
                losing: RefCell::default(),
                made: RefCell::default(),
                names: RefCell::default(),
                overlay: Arc::clone(overlay),
                used,
                whole,
            }),
        )
    }

    /// `object` with each font and font descriptor it is or holds directly named as a subset
    /// where its program loses glyphs; none where none is (9.9.2).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or the policy's
    /// objects, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs
    /// out, [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails,
    /// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when progress cancels,
    /// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed; a name
    /// that cannot be read stays.
    fn tag(&self, run: &Rewrite<'_>, object: &Object) -> Result<Option<Object>, PdfError> {
        match *object {
            Object::Array(ref items) => {
                let mut changed: Option<Vec<Object>> = None;
                for (at, item) in items.iter().enumerate() {
                    if let Some(made) = self.tag(run, item)?
                        && let Some(slot) = changed.get_or_insert_with(|| items.clone()).get_mut(at)
                    {
                        *slot = made;
                    }
                }
                Ok(changed.map(Object::Array))
            }
            Object::Dictionary(ref entries) => Ok(self.tags(run, entries)?.map(Object::Dictionary)),
            Object::Boolean(_)
            | Object::Integer(_)
            | Object::Name(_)
            | Object::Null
            | Object::Real(_)
            | Object::Reference(_)
            | Object::Stream(..)
            | Object::String(_) => Ok(None),
        }
    }

    /// The dictionary `entries` with each font and font descriptor it is or holds directly
    /// named as a subset where its program loses glyphs; none where none is (9.9.2).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or the policy's
    /// objects, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs
    /// out, [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails,
    /// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when progress cancels,
    /// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed; a name
    /// that cannot be read stays.
    pub(crate) fn tags(
        &self,
        run: &Rewrite<'_>,
        entries: &Dictionary,
    ) -> Result<Option<Dictionary>, PdfError> {
        let mut changed: Option<Dictionary> = None;
        // A name that cannot be read stays.
        if let Some((at, name)) = readable(self.named(run, entries))?.flatten()
            && let Some(slot) = changed.get_or_insert_with(|| entries.clone()).get_mut(at)
        {
            slot.1 = Object::Name(name);
        }
        for (at, pair) in entries.iter().enumerate() {
            if let Some(made) = self.tag(run, &pair.1)?
                && let Some(slot) = changed.get_or_insert_with(|| entries.clone()).get_mut(at)
            {
                slot.1 = made;
            }
        }
        Ok(changed)
    }

    /// The most bytes tagging the names, in the objects of `run`, of the program kept as `first`
    /// and those merged with it adds, and its subset's tag: the first counting up from its number
    /// that no name has and no program before it that content lists or shows takes; read once for
    /// all (9.9.2).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past the policy's objects,
    /// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
    /// [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails,
    /// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when progress cancels,
    /// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed; an
    /// object that cannot be read is passed over.
    fn untagged(&self, run: &Rewrite<'_>, first: u32) -> Result<(u64, u32), PdfError> {
        if self.names.borrow().is_none() {
            // What it reads only to tag them is held until it ends.
            let mut temporary = self
                .held
                .borrow()
                .hold(mapped::<u32, ()>(self.used.len()), OPERATION)?;
            let shown: BTreeSet<u32> = self.used.keys().map(|number| self.first(*number)).collect();
            let (mut names, mut taken) = (BTreeMap::new(), BTreeSet::new());
            let mut written = Written::default();
            for number in 1..run.past() {
                // The writer fails on one it cannot read that it reaches, and writes no other.
                let counted = written.read(run, number).and_then(|found| {
                    self.untagged_in(
                        run,
                        &found,
                        (&shown, &mut names, &mut taken),
                        &mut temporary,
                    )
                });
                let _read: Option<()> = kept(counted)?;
            }
            self.charge(mapped::<u32, (u64, u32)>(shown.len()))?;
            let (mut found, mut next) = (BTreeMap::new(), 0);
            for program in shown {
                // Each from the program before it up to its tag is taken.
                let mut tag = program.checked_rem(TAGS).unwrap_or_default().max(next);
                counted(run.objects, taken.len())?;
                // One tag more is taken.
                temporary.take(mapped::<u32, ()>(1), OPERATION)?;
                while !taken.insert(tag) {
                    tag = tag.saturating_add(1).checked_rem(TAGS).unwrap_or_default();
                }
                next = tag.saturating_add(1);
                let count = names.get(&program).copied().unwrap_or_default();
                let _before: Option<(u64, u32)> = found.insert(program, (count, tag));
            }
            *self.names.borrow_mut() = Some(found);
        }
        Ok(self
            .names
            .borrow()
            .as_ref()
            .and_then(|names| names.get(&first))
            .copied()
            .unwrap_or((0, first)))
    }

    /// Adds in `names`, by the program kept, the most bytes tagging the names in `object` of the
    /// programs of `shown` adds, and puts in `taken` the tags of the others, their entries held by
    /// `temporary` (7.3.10, 9.9.2).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) or
    /// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an object it cannot read,
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or the policy's
    /// objects, [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails,
    /// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
    /// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
    /// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) from pacing.
    fn untagged_in(
        &self,
        run: &Rewrite<'_>,
        object: &Object,
        (shown, names, taken): (&BTreeSet<u32>, &mut BTreeMap<u32, u64>, &mut BTreeSet<u32>),
        temporary: &mut Held,
    ) -> Result<(), PdfError> {
        match *object {
            Object::Array(ref items) => {
                for item in items {
                    self.untagged_in(run, item, (shown, &mut *names, &mut *taken), temporary)?;
                }
            }
            Object::Dictionary(ref entries) | Object::Stream(ref entries, _) => {
                if let Some(tag) = held(run.objects, run.overlay, entries)? {
                    counted(run.objects, taken.len())?;
                    let mut charge = run.objects.memory();
                    charge.take(mapped::<u32, ()>(1), OPERATION)?;
                    if taken.insert(tag) {
                        temporary.keep(&mut charge, mapped::<u32, ()>(1));
                    }
                }
                let found = naming(run.objects, run.overlay, entries)?
                    .filter(|found| shown.contains(&self.first(found.2.number)));
                if let Some((at, name, id)) = found {
                    // A tag replaces one there is; a name given by reference is written in its
                    // place.
                    let mut grown = if is_tagged(&name) {
                        0
                    } else {
                        size(TAG.saturating_add(1))
                    };
                    if matches!(entries.get(at), Some(&(_, Object::Reference(_)))) {
                        let mut text = String::new();
                        Object::Name(name).syntax(&mut text);
                        grown = grown.saturating_add(size(text.len()).saturating_sub(REFERENCE));
                    }
                    let count = match names.entry(self.first(id.number)) {
                        Entry::Occupied(known) => known.into_mut(),
                        Entry::Vacant(slot) => {
                            temporary.take(mapped::<u32, u64>(1), OPERATION)?;
                            slot.insert(0)
                        }
                    };
                    *count = count.saturating_add(grown);
                }
                for entry in entries {
                    self.untagged_in(run, &entry.1, (shown, &mut *names, &mut *taken), temporary)?;
                }
            }
            Object::Boolean(_)
            | Object::Integer(_)
            | Object::Name(_)
            | Object::Null
            | Object::Real(_)
            | Object::Reference(_)
            | Object::String(_) => {}
        }
        Ok(())
    }

    /// The program stream `entries` and `data` of `run`, kept as `first`, keeping only the glyphs
    /// it and those merged with it show, its data stored with `FlateDecode` where the version has
    /// it, else `LZWDecode`, where that is shorter, and its `Length1` the new length; none where
    /// the file would not be smaller, its names tagged, is no program that loses glyphs or takes
    /// more than a render's work (7.4.4, 9.9).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) or
    /// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an object or stored data it
    /// cannot read, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or
    /// the policy's objects, [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails,
    /// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
    /// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
    /// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) from pacing; a program that cannot
    /// be read or is past a limit gives none.
    fn written(
        &self,
        run: &Rewrite<'_>,
        (entries, data): (&Dictionary, &Data),
        first: u32,
    ) -> Result<Option<(Dictionary, Vec<u8>)>, PdfError> {
        // External data is not this stream's to change (7.3.8.2).
        if external(run.objects, run.overlay, entries)? {
            return Ok(None);
        }
        let used: BTreeSet<u32> = self
            .used
            .iter()
            .filter(|pair| self.first(*pair.0) == first)
            .flat_map(|pair| pair.1.iter().copied())
            .collect();
        // FlateDecode is PDF 1.2 (7.4.4).
        let coding = if since(run.version, 2) {
            Coding::Flate
        } else {
            Coding::Lzw
        };
        let beside = coding.beside(0, (1, 8));
        let subset = within(run.objects, &self.overlay, run.progress, |job| {
            let Some(bytes) = read(job, run.overlay, (entries, data))? else {
                return Ok(None);
            };
            let mut spent = 0;
            let parsed = Program::parse(bytes, None, &mut spent);
            job.spend(spent)?;
            // A damaged program stays whole.
            let usable = parsed.ok().filter(|program| !program.is_damaged());
            let found = usable.map_or(Ok(None), |program| {
                // The program rebuilt is held beside its source; past the limit it stays whole.
                let held = program.held();
                let rebuilt = |length: usize| {
                    job.fits(held.saturating_add(size(length)))?;
                    allocate::room(length, OPERATION)
                };
                smaller(
                    &program,
                    &used,
                    (&|_tag| true, false),
                    (&|steps| job.spend(steps), &rebuilt),
                )
            })?;
            let Some(made) = found else {
                return Ok(None);
            };
            let shorter = coded(job, (coding, beside), &made)?;
            Ok(Some((made, shorter)))
        });
        let Some((made, shorter)) = kept(subset)?.flatten() else {
            return Ok(None);
        };
        let raw = size(made.len());
        let (chosen, filter) = match shorter {
            Some(found) => {
                drop(made);
                (found, coding.filter())
            }
            None => (made, None),
        };
        let length = size(chosen.len());
        let named = if filter.is_some() { beside } else { 0 };
        let stored = stream::length(run.objects, data.clone())?;
        // Each name not yet tagged grows by a tag.
        let tags = self.untagged(run, first)?.0;
        if length
            .saturating_add(named)
            .saturating_add(digits(length))
            .saturating_add(tags)
            >= stored.saturating_add(digits(stored))
        {
            return Ok(None);
        }
        let mut changed: Dictionary = entries
            .iter()
            .filter(|entry| !matches!(entry.0.as_slice(), b"DL" | b"DecodeParms" | b"Filter"))
            .cloned()
            .collect();
        for entry in &mut changed {
            if entry.0 == b"Length1" {
                entry.1 = Object::Integer(i64::try_from(raw).unwrap_or(i64::MAX));
            }
        }
        if let Some(name) = filter {
            changed.push((b"Filter".to_vec(), Object::Name(name.to_vec())));
        }
        Ok(Some((changed, chosen)))
    }
}

impl Change for Subset {
    fn change<'run>(
        &self,
        run: &Rewrite<'run>,
        olds: &[u32],
        entries: &Dictionary,
        data: &Data,
    ) -> Result<Option<(Dictionary, Body<'run>)>, PdfError> {
        // Merged copies are one program: it shows what each does, and stays whole if one does.
        if !olds.iter().any(|old| self.used.contains_key(old))
            || olds.iter().any(|old| self.whole.contains(old))
        {
            let tagged = self.tags(run, entries)?;
            return Ok(tagged.map(|made| (made, Body::Kept(data.clone()))));
        }
        let first = olds.first().map_or(0, |old| self.first(*old));
        let held = self.made.borrow_mut().remove(&first);
        if let Some((_, ref bytes)) = held {
            let holding = run.bounds.holding.get();
            run.bounds
                .set_holding(holding.saturating_sub(size(bytes.len())));
        }
        let decided = self.losing.borrow().get(&first).copied();
        let made = match (decided, held) {
            (Some(false), _) => None,
            (_, Some(found)) => Some(found),
            (known, None) => {
                let found = self
                    .written(run, (entries, data), first)?
                    .map(|(changed, bytes)| (changed, Arc::from(bytes)));
                if known.is_none() {
                    self.charge(mapped::<u32, bool>(1))?;
                    let _before: Option<bool> =
                        self.losing.borrow_mut().insert(first, found.is_some());
                }
                found
            }
        };
        Ok(made.map(|(changed, bytes)| (changed, Body::Kept(Data::Bytes(bytes)))))
    }

    fn merged(&self, kept: &dyn Fn(u32) -> Option<u32>) -> Result<(), PdfError> {
        let mut found = self.kept.borrow_mut();
        for number in self.used.keys().chain(&self.whole) {
            if let Some(first) = kept(*number) {
                match found.entry(*number) {
                    Entry::Occupied(mut known) => {
                        let _before: u32 = known.insert(first);
                    }
                    Entry::Vacant(slot) => {
                        self.charge(mapped::<u32, u32>(1))?;
                        let _first: &mut u32 = slot.insert(first);
                    }
                }
            }
        }
        Ok(())
    }

    fn object(
        &self,
        run: &Rewrite<'_>,
        _old: u32,
        object: &Object,
    ) -> Result<Option<Object>, PdfError> {
        self.tag(run, object)
    }
}

/// `made` coded as `coding`, in room of its length charged beside it to the decoded limit of
/// `job`; none where that and the `beside` bytes its filter takes are no shorter (7.4.4).
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) where twice `made` does not fit
/// `job` or memory or work runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) from pacing.
fn coded(
    job: &Job<'_>,
    (coding, beside): (Coding, u64),
    made: &[u8],
) -> Result<Option<Vec<u8>>, PdfError> {
    let length = made.len();
    job.fits(size(length).saturating_mul(2))?;
    let mut coded = Vec::new();
    coded
        .try_reserve_exact(length)
        .map_err(|_error| job.limit())?;
    // A copy as long is never taken: coding stops there.
    let full = Cell::new(false);
    let mut gathered = |bytes: &[u8]| {
        if coded.len().saturating_add(bytes.len()) > length {
            full.set(true);
        } else {
            coded.extend_from_slice(bytes);
        }
        Ok(())
    };
    let mut packed = Packed::new(coding, &mut gathered);
    for piece in made.chunks(CHUNK) {
        if full.get() {
            return Ok(None);
        }
        packed.write(piece)?;
    }
    packed.finish()?;
    drop(packed);
    let shorter = size(coded.len()).saturating_add(beside) < size(length);
    Ok((shorter && !full.get()).then_some(coded))
}

/// The tag the `BaseFont` or `FontName` of the font or font descriptor `entries` of `objects` and
/// `overlay` has, as a number; none for another (7.3.10, 9.9.2).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) or
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an object it cannot read,
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails,
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) from pacing.
fn held(
    objects: Objects<'_>,
    overlay: &Overlay,
    entries: &Dictionary,
) -> Result<Option<u32>, PdfError> {
    let Some((_, name)) = name(objects, overlay, entries)? else {
        return Ok(None);
    };
    let Some(letters) = name.get(..TAG).filter(|_letters| is_tagged(&name)) else {
        return Ok(None);
    };
    Ok(Some(letters.iter().fold(0_u32, |tag, letter| {
        tag.saturating_mul(26)
            .saturating_add(u32::from(letter.saturating_sub(b'A')))
    })))
}

/// Whether `name` begins with a subset's tag: six capitals and a plus (9.9.2).
fn is_tagged(name: &[u8]) -> bool {
    name.get(..=TAG).is_some_and(|head| {
        head.split_last().is_some_and(|(last, letters)| {
            *last == b'+' && letters.iter().all(u8::is_ascii_uppercase)
        })
    })
}

/// The program of the font descriptor `descriptor`, the first it lists, as the renderer reads
/// it (9.8.1).
fn listed(descriptor: &Object) -> Option<ObjectId> {
    let keys = [b"FontFile".as_slice(), b"FontFile2", b"FontFile3"];
    let found = keys.iter().find_map(|key| {
        descriptor
            .get(key)
            .filter(|value| !matches!(*value, Object::Null))
    })?;
    if let Object::Reference(id) = found {
        Some(id)
    } else {
        None
    }
}

/// Where in the font or font descriptor `entries` of `objects` and `overlay` its `BaseFont` or
/// `FontName` is, and that name, resolved; none for another (7.3.10, 9.9.2).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) or
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an object it cannot read,
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails,
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) from pacing.
fn name(
    objects: Objects<'_>,
    overlay: &Overlay,
    entries: &Dictionary,
) -> Result<Option<(usize, Vec<u8>)>, PdfError> {
    let named = |key: &[u8]| -> Result<Option<(usize, Vec<u8>)>, PdfError> {
        let Some((at, pair)) = entries.iter().enumerate().find(|pair| pair.1.0 == key) else {
            return Ok(None);
        };
        Ok(match overlay.direct(objects, pair.1.clone())? {
            Object::Name(found) => Some((at, found)),
            Object::Array(_)
            | Object::Boolean(_)
            | Object::Dictionary(_)
            | Object::Integer(_)
            | Object::Null
            | Object::Real(_)
            | Object::Reference(_)
            | Object::Stream(..)
            | Object::String(_) => None,
        })
    };
    let key: &[u8] = match named(b"Type")?.as_ref().map(|found| found.1.as_slice()) {
        Some(b"Font") => b"BaseFont",
        Some(b"FontDescriptor") => b"FontName",
        Some(_) | None => return Ok(None),
    };
    named(key)
}

/// Where in the font or font descriptor `entries` of `objects` and `overlay` its `BaseFont` or
/// `FontName` is, that name, resolved, and the program it names; none for another (7.3.10,
/// 9.8.1, 9.9.2).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) or
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an object it cannot read,
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails,
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) from pacing.
fn naming(
    objects: Objects<'_>,
    overlay: &Overlay,
    entries: &Dictionary,
) -> Result<Option<Naming>, PdfError> {
    let Some((at, found)) = name(objects, overlay, entries)? else {
        return Ok(None);
    };
    let owner = Object::Dictionary(entries.clone());
    let file = if entries.get(at).is_some_and(|pair| pair.0 == b"FontName") {
        listed(&owner)
    } else {
        program(objects, overlay, &owner)?
    };
    Ok(file.map(|id| (at, found, id)))
}

/// The program the font `font` embeds, its descendant's for a Type 0 font (9.7.6.1, 9.8.1).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) or
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an object it cannot read,
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails,
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) from pacing.
fn program(
    objects: Objects<'_>,
    overlay: &Overlay,
    font: &Object,
) -> Result<Option<ObjectId>, PdfError> {
    let kind = overlay.entry(objects, font, b"Subtype")?;
    let described = if matches!(kind, Object::Name(ref name) if name == b"Type0") {
        let Object::Array(fonts) = overlay.entry(objects, font, b"DescendantFonts")? else {
            return Ok(None);
        };
        let Some(first) = fonts.into_iter().next() else {
            return Ok(None);
        };
        overlay.direct(objects, first)?
    } else {
        font.clone()
    };
    Ok(listed(&overlay.entry(
        objects,
        &described,
        b"FontDescriptor",
    )?))
}

/// The decoded data of the stream `entries` and `data`, in room of its size charged to the
/// decoded limit of `job`; none past it or when it cannot be decoded.
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when progress cancels,
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed; data that
/// cannot be decoded or is past a limit gives none.
fn read(
    job: &Job<'_>,
    overlay: &Overlay,
    (entries, data): (&Dictionary, &Data),
) -> Result<Option<Vec<u8>>, PdfError> {
    let open = || -> Result<Box<dyn Pull + '_>, PdfError> {
        let first = as_stored(job.objects, data)?;
        let filters = stream::filters(job.objects, overlay, entries)?;
        Ok(staged(job.objects, overlay, first, filters, None)?.0)
    };
    let most = job.objects.decoded_limit();
    kept(open().and_then(|mut first| data::all(job, &mut *first, &open, most)))
}

/// `name` tagged as a subset by the tag `number`: its six capitals and a plus, in place of a tag
/// it has (9.9.2).
pub(crate) fn tagged(name: &[u8], number: u32) -> Vec<u8> {
    let rest = if is_tagged(name) {
        name.get(TAG.saturating_add(1)..).unwrap_or_default()
    } else {
        name
    };
    let mut letters = [b'A'; TAG];
    let mut left = number;
    for slot in letters.iter_mut().rev() {
        let letter = u8::try_from(left.checked_rem(26).unwrap_or_default()).unwrap_or_default();
        *slot = b'A'.saturating_add(letter);
        left = left.checked_div(26).unwrap_or_default();
    }
    [letters.as_slice(), b"+", rest].concat()
}
