//! What a render keeps of font programs, dictionaries and outlines.

use alloc::collections::BTreeMap;
use alloc::rc::Rc;

use crate::PdfError;
use crate::font_program::{Fault, Program, is_collection};
use crate::overlay::Object;
use crate::render::data::{self, Resolved};
use crate::render::interpret::Run;
use crate::render::job::Job;
use crate::render::lent::{Clear, Yielding};
use crate::render::text::bundled::Face;
use crate::render::text::font::{Font, TABLE_SIZE, Tables, Traced, UNUSABLE, made};

/// The warning of a program used past a flaw.
const DAMAGED: &str = "an embedded font program is damaged";

/// The most entries of a cache, so that finding one stays cheap.
const ENTRIES: usize = 256;

/// The most bytes of fonts alive at once, as of a codec's data: 256 MiB.
pub(crate) const HELD: u64 = 0x1000_0000;

/// The bytes of outlines held.
const OUTLINES: u64 = 0x8_0000;

/// What a render keeps of fonts.
#[derive(Default)]
pub(crate) struct Cache {
    /// Fallback faces.
    faces: Yielding<Vec<(Face, Rc<Embedded>)>>,
    /// Outlines by program, its font's table directory and glyph, each with when it was last used
    /// and its bytes.
    outlines: BTreeMap<Glyph, (Rc<Traced>, u64, u64)>,
    /// Their bytes.
    outlines_held: u64,
    /// The outlines asked for, which date their use.
    outlines_used: u64,
    /// Programs by stream and, for a collection, the name that picks its font; none: it cannot be
    /// used.
    programs: Yielding<Kept<Picked, Option<Rc<Embedded>>>>,
    /// What dictionaries give, by theirs.
    tables: Yielding<Kept<u32, Rc<Tables>>>,
}

impl Cache {
    /// The fallback face `face`, read once a render; none when it cannot be used.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) when the face does not fit or the work runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as `Job::spend`; under strict, those of [`parsed`] for a face that cannot be used.
    pub(super) fn face(
        &mut self,
        job: &Job<'_>,
        face: Face,
    ) -> Result<Option<Rc<Embedded>>, PdfError> {
        let kept = self
            .faces
            .entries()
            .iter()
            .find(|entry| entry.0 == face)
            .map(|entry| Rc::clone(&entry.1));
        if kept.is_some() {
            return Ok(kept);
        }
        let (made, size) = parsed(job, Some(Err(face)), Some(face.bytes().to_vec()), None)?;
        if let Some(read) = made.as_ref() {
            job.lend(read, size)?;
            self.faces.offer(job);
            self.faces.entries_mut().push((face, Rc::clone(read)));
        }
        Ok(made)
    }

    /// The program in `file`, a stream or a reference to it, of a collection the font named
    /// `name`; one that cannot be used is a warning and none.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object or, under strict, program, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter, [`ErrorCode::Io`](crate::ErrorCode::Io) when the file cannot be read, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as `Job::spend`.
    pub(super) fn program(
        &mut self,
        job: &Job<'_>,
        file: &Resolved,
        name: &[u8],
    ) -> Result<Option<Rc<Embedded>>, PdfError> {
        let key = file.id().map(|id| id.number);
        let kept = key.and_then(|known| {
            self.programs.entries_mut().get(|entry| {
                entry.0 == known && entry.1.as_deref().is_none_or(|picking| picking == name)
            })
        });
        if let Some(found) = kept {
            return Ok(found);
        }
        let stream = data::followed(job, file)?;
        let read = data::whole(job, &stream, most(job));
        let bytes = job.tolerate(read, "9.9", UNUSABLE)?;
        let picking = bytes
            .as_deref()
            .filter(|program| is_collection(program))
            .map(|_program| name.to_vec());
        let (made, mut size) = parsed(job, key.map(Ok), bytes, Some(name))?;
        if key.is_some() {
            let held = picking.as_ref().map_or(0, Vec::capacity);
            size = size.saturating_add(u64::try_from(held).unwrap_or(u64::MAX));
            self.programs.entries_mut().trim(job, size);
        }
        if let Some(embedded) = made.as_ref() {
            job.lend(embedded, size)?;
        }
        if let Some(known) = key {
            self.programs.offer(job);
            self.programs
                .entries_mut()
                .put((known, picking), made.clone(), size);
        }
        Ok(made)
    }

    /// The outline of `glyph` in `embedded`; a broken one is a warning and empty.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) under strict for an outline past this implementation's limits, [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) under strict for a broken one; [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) also when the work runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as `Job::spend`.
    pub(super) fn traced(
        &mut self,
        job: &Job<'_>,
        embedded: &Embedded,
        glyph: u32,
    ) -> Result<Rc<Traced>, PdfError> {
        let member = embedded.program.member();
        let key = embedded.source.map(|source| (source, member, glyph));
        self.outlines_used = self.outlines_used.saturating_add(1);
        if let Some(found) = key.and_then(|known| self.outlines.get_mut(&known)) {
            found.1 = self.outlines_used;
            return Ok(Rc::clone(&found.0));
        }
        let mut traced = Traced::default();
        let broken = match embedded.program.outline(glyph, &mut traced) {
            Ok((steps, flawed)) => {
                job.spend(steps)?;
                flawed
            }
            Err((Fault::Limit, _steps)) if job.objects.strict() => return Err(job.limit()),
            Err((Fault::Broken | Fault::Limit, steps)) => {
                job.spend(steps)?;
                // What came before the damage is dropped.
                traced = Traced::default();
                true
            }
        };
        if broken {
            job.warn("9.9", "a glyph is broken")?;
        }
        traced.broken = broken;
        traced.points.shrink_to_fit();
        traced.verbs.shrink_to_fit();
        let size = traced.bytes();
        let made = Rc::new(traced);
        if let Some(known) = key
            && size <= OUTLINES
        {
            if self.outlines_held.saturating_add(size) > OUTLINES {
                job.planes.uncounted();
                // The least recently used go until half the room is free.
                job.spend(u64::try_from(self.outlines.len()).unwrap_or(u64::MAX))?;
                let mut ages: Vec<_> = self
                    .outlines
                    .iter()
                    .map(|(at, entry)| (entry.1, *at))
                    .collect();
                ages.sort_unstable();
                for (_, at) in ages {
                    if self.outlines_held <= OUTLINES >> 1_u32 {
                        break;
                    }
                    if let Some(gone) = self.outlines.remove(&at) {
                        self.outlines_held = self.outlines_held.saturating_sub(gone.2);
                    }
                }
            }
            self.outlines_held = self.outlines_held.saturating_add(size);
            let entry = (Rc::clone(&made), self.outlines_used, size);
            let _none: Option<(Rc<Traced>, u64, u64)> = self.outlines.insert(known, entry);
        }
        Ok(made)
    }
}

/// A program, embedded or a fallback face.
pub(super) struct Embedded {
    /// The program.
    pub program: Program,
    /// Where it is from; none: a stream given directly.
    pub source: Option<Source>,
}

/// A glyph: where its program is from, the table directory of its font and its number.
type Glyph = (Source, usize, u32);

/// Values by key, the least recently used first.
struct Kept<K, T> {
    /// The values and their bytes.
    entries: Vec<(K, T, u64)>,
    /// The bytes in all.
    held: u64,
}

impl<K, T: Clone> Kept<K, T> {
    /// The value of the first key `wanted` takes, now the most recently used.
    fn get(&mut self, wanted: impl Fn(&K) -> bool) -> Option<T> {
        let at = self.entries.iter().position(|entry| wanted(&entry.0))?;
        let entry = self.entries.remove(at);
        let value = entry.1.clone();
        self.entries.push(entry);
        Some(value)
    }

    /// Adds `value` of `size` bytes.
    fn put(&mut self, key: K, value: T, size: u64) {
        self.held = self.held.saturating_add(size);
        self.entries.push((key, value, size));
    }

    /// Drops the least recent until `size` more fit in what fonts may hold, and one more entry.
    fn trim(&mut self, job: &Job<'_>, size: u64) {
        while (self.held.saturating_add(size) > most(job) || self.entries.len() >= ENTRIES)
            && !self.entries.is_empty()
        {
            job.planes.uncounted();
            let dropped = self.entries.remove(0);
            self.held = self.held.saturating_sub(dropped.2);
        }
    }
}

impl<K, T> Clear for Kept<K, T> {
    fn clear(&mut self) {
        self.entries.clear();
        self.held = 0;
    }
}

impl<K, T> Default for Kept<K, T> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            held: 0,
        }
    }
}

/// A program's stream and, for a collection, the name that picks its font.
type Picked = (u32, Option<Vec<u8>>);

/// Where a program is from, which keys its outlines: the number of its stream, else a fallback
/// face.
type Source = Result<u32, Face>;

/// The font `font` (9.6, 9.7).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged font or one that is no dictionary or, under strict, a deviation, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter, [`ErrorCode::Io`](crate::ErrorCode::Io) when the file cannot be read, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as `Job::spend`.
pub(in crate::render::text) fn load(
    run: &mut Run<'_, '_>,
    font: &Resolved,
) -> Result<Rc<Font>, PdfError> {
    let job = run.job;
    let key = font.id().map(|id| id.number);
    if let Some(tables) = key.and_then(|number| {
        run.caches
            .fonts
            .loaded
            .tables
            .entries_mut()
            .get(|entry| *entry == number)
    }) {
        let cache = &mut run.caches.fonts.loaded;
        let mut program = match tables.file {
            Some(id) => cache.program(job, &data::reference(id), &tables.named)?,
            None => None,
        };
        if program.is_none()
            && let Some(face) = tables.face
        {
            program = cache.face(job, face)?;
        }
        return Ok(Rc::new(Font {
            given: font.clone(),
            id: font.id(),
            program,
            tables,
        }));
    }
    let owner = font.value();
    if !matches!(owner, Object::Dictionary(_)) {
        return Err(job.objects.malformed());
    }
    let (made, program, lasting) = made(run, owner)?;
    let size = made.bytes();
    job.reserve(size)?;
    let cache = &mut run.caches.fonts.loaded;
    let held = key.filter(|_number| lasting);
    if held.is_some() {
        cache.tables.entries_mut().trim(job, size);
    }
    let tables = Rc::new(made);
    job.lend(&tables, size)?;
    if let Some(number) = held {
        cache.tables.offer(job);
        cache
            .tables
            .entries_mut()
            .put(number, Rc::clone(&tables), size);
    }
    Ok(Rc::new(Font {
        given: font.clone(),
        id: font.id(),
        program,
        tables,
    }))
}

/// The most bytes fonts may hold.
fn most(job: &Job<'_>) -> u64 {
    job.objects.decoded_limit().min(HELD)
}

/// The program in `bytes`, from `source`, of a collection the font named `wanted`, and the bytes
/// it holds; one that cannot be used is a warning and none, one used past a flaw a warning.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) under strict for a program past this implementation's limits, [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) under strict for one that cannot be used or has a flaw; [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) also when the work runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as `Job::spend`.
fn parsed(
    job: &Job<'_>,
    source: Option<Source>,
    bytes: Option<Vec<u8>>,
    wanted: Option<&[u8]>,
) -> Result<(Option<Rc<Embedded>>, u64), PdfError> {
    let mut made = None;
    let mut size = TABLE_SIZE;
    if let Some(read) = bytes {
        job.spend(u64::try_from(read.len()).unwrap_or(u64::MAX))?;
        // Its reading's work counts though it fails, as the failure is kept.
        let mut spent = 0;
        let parsed = Program::parse(read, wanted, &mut spent);
        job.spend(spent)?;
        match parsed {
            Ok(program) => {
                if program.is_damaged() {
                    job.warn("9.9", DAMAGED)?;
                }
                size = program.held();
                made = Some(Rc::new(Embedded { program, source }));
            }
            Err(Fault::Limit) if job.objects.strict() => return Err(job.limit()),
            Err(Fault::Broken | Fault::Limit) => job.warn("9.9", UNUSABLE)?,
        }
    }
    Ok((made, size))
}
