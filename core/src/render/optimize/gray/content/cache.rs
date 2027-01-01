//! What the rewrites of a save read again of what uses hold, kept from one to the next as the
//! renderer's caches keep what they read (ISO 32000-2:2020, 7.8.3, 8.6.8, 9.6.4).

use alloc::collections::BTreeMap;
use alloc::rc::Rc;
use alloc::sync::Arc;
use core::cell::{Cell, OnceCell, RefCell, RefMut};
use core::{iter, mem};

use crate::PdfError;
use crate::objects::ObjectId;
use crate::overlay::{Object, Overlay};
use crate::progress::Progress;
use crate::render::colour::{self, Space, Spaces};
use crate::render::data::{self, Category, Resolved, Scope};
use crate::render::fixed::Fixed;
use crate::render::interpret::state::{Selected, Tint};
use crate::render::interpret::{Run, paint};
use crate::render::job::Job;
use crate::render::lent::{Clear, Yield, Yielding};
use crate::render::optimize::counted;
use crate::render::optimize::gray::content::rewrite::aside;
use crate::render::optimize::gray::content::{
    By, Choice, Chosen, Colours, ENDED, PART, Part, Pick, Tinted, Typed,
};
use crate::render::optimize::gray::{At, Source, readable, resourced, scoped, shade};
use crate::render::optimize::walk::{Inheritance, procedural, stated, work, working};
use crate::render::text::{self, Font};
use crate::store::{CACHES, Objects};
use crate::writer::size;

/// The bytes an entry of [`Recalled`] is charged beside what it holds: more than the 64-bit size of
/// its key and value in tree nodes partly full, or of resources it keeps.
const ENTRY: u64 = 192;

/// The most bytes [`Recalled`] keeps of the greys of spaces, beside the decoded limit as the
/// caches are, past which it lets them all go.
const GREYS: u64 = 0x1_0000;

/// The most bytes [`Recalled`] keeps of entries, or of resources, beside one larger alone: 1 MiB.
const RECALLED: u64 = 0x10_0000;

/// What holds what a key of [`Kept`] points to, what a rewrite read again, none where it could
/// not, and the bytes it holds.
type Again<T, U> = (T, Option<Rc<U>>, u64);

/// The greys of spaces by the digest of what they depend on, and the bytes they are charged.
type GreySpaces = (BTreeMap<[u8; 32], Option<Object>>, u64);

/// What [`Recalled`] keeps, by what uses hold tell: at most [`RECALLED`] bytes beside one entry
/// larger alone.
#[derive(Default)]
struct Kept {
    /// The entry larger alone.
    large: Option<Box<Shelf>>,
    /// The others.
    small: Shelf,
}

impl Kept {
    /// The bytes its entries hold.
    fn bytes(&self) -> u64 {
        let large = self.large.as_ref().map_or(0, |shelf| shelf.bytes);
        self.small.bytes.saturating_add(large)
    }

    /// Its entries.
    fn count(&self) -> usize {
        let large = self.large.as_deref().map_or(0, Shelf::count);
        self.small.count().saturating_add(large)
    }

    /// What `get` finds on its shelves.
    fn find<T, F>(&self, get: F) -> Option<T>
    where
        F: Fn(&Shelf) -> Option<T>,
    {
        get(&self.small).or_else(|| self.large.as_deref().and_then(get))
    }

    /// Lets go of the entries nothing else holds.
    fn release(&mut self) {
        self.small.release();
        if let Some(ref mut found) = self.large {
            found.release();
        }
    }

    /// Keeps what `other` keeps but it: a larger entry alone in place of the one before, the
    /// others in place of its own where they would pass [`RECALLED`] bytes; what is held elsewhere
    /// stays.
    fn take_in(&mut self, other: Self) {
        if let Some(found) = other.large {
            let larger = self.large.get_or_insert_default();
            larger.release();
            larger.take_in(*found);
        }
        if self.small.bytes.saturating_add(other.small.bytes) > RECALLED {
            self.small.release();
        }
        self.small.take_in(other.small);
    }
}

impl Clear for Kept {
    fn clear(&mut self) {
        *self = Self::default();
    }
}

/// What a rewrite reads again of what uses hold: what [`Recalled`] keeps, else what it reads,
/// kept as its job's caches keep what they read, and the scopes of resources it reads (7.8.3,
/// 8.6.8, 9.6.4).
pub(super) struct Recall<'job> {
    /// What [`Context::font`](super::Context::font) holds.
    font: Option<u32>,
    /// What it keeps of what it read, which gives way where the job needs room, kept on as the
    /// job ends.
    kept: Yielding<Kept>,
    /// The source's objects.
    objects: Objects<'job>,
    /// The changes.
    overlay: &'job Overlay,
    /// What the rewrites before kept, read first.
    recalled: &'job Recalled,
    /// Resources read, by where they are, with what they read as they are used.
    scopes: RefCell<BTreeMap<Spot, (Source, Rc<Scope>)>>,
}

impl<'job> Recall<'job> {
    /// `choice` read again on `run`; a colour whose space cannot be, lost.
    ///
    /// # Errors
    ///
    /// As [`Self::space`]: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a malformed operation or damaged object, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, the policy's objects or out of work, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for data it cannot decode, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
    fn choice(&self, run: &mut Run<'_, '_>, choice: &Choice) -> Result<Selected, PdfError> {
        Ok(match *choice {
            Choice::Initial => Selected::Initial,
            Choice::Lost => Selected::Lost,
            Choice::Pattern(None) => Selected::Pattern(None),
            Choice::Pattern(Some(ref found)) => Selected::Pattern(self.tint(run, found)?),
            Choice::Space(ref found) => self
                .tint(run, found)?
                .map_or(Selected::Lost, Selected::Space),
        })
    }

    /// `chosen` read again on `run` (8.6.8, 9.6.4).
    ///
    /// # Errors
    ///
    /// As running `Tf`, `gs` and `cs` again: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a malformed operation or damaged object, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, the policy's objects or out of work, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for data it cannot decode, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
    pub(super) fn colours(
        &self,
        run: &mut Run<'_, '_>,
        chosen: &Chosen,
    ) -> Result<Colours, PdfError> {
        let font = match chosen.font {
            Some(ref found) => self.font(run, found)?,
            None => None,
        };
        Ok(Colours {
            fill: chosen.fill.recalled(run.job)?,
            fill_space: self.choice(run, &chosen.fill_space)?,
            font,
            intent: chosen.intent,
            stroke: chosen.stroke.recalled(run.job)?,
            stroke_space: self.choice(run, &chosen.stroke_space)?,
        })
    }

    /// The Type 3 font `typed` tells, read again on `run`, as `Tf` sets it; none where it is gone
    /// (9.3.1, 9.6.4).
    ///
    /// # Errors
    ///
    /// As running `Tf` or `gs` again: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a malformed operation or damaged object, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, the policy's objects or out of work, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for data it cannot decode, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
    fn font(
        &self,
        run: &mut Run<'_, '_>,
        typed: &Rc<Part<Typed>>,
    ) -> Result<Option<Rc<Font>>, PdfError> {
        // Its glyph drawn with its own resources shows it with them: nothing to set apart, as the
        // renderer sets nothing (9.6.4).
        if matches!(typed.value, Typed::Number(number) if self.font == Some(number)) {
            return Ok(None);
        }
        let key = typeface(&typed.value);
        let kept = self.found(|shelf| {
            shelf
                .fonts
                .get(&key)
                .map(|found| found.1.as_ref().map(Rc::clone))
        });
        if let Some(found) = kept {
            return Ok(found);
        }
        let scope = match typed.value {
            Typed::Named(_, ref source) | Typed::Stated(_, ref source) => {
                self.scope(run.job, source)?
            }
            Typed::Number(_) => Rc::clone(&run.scope),
        };
        let made = match typed.value {
            Typed::Named(ref name, _) => {
                let operands = [Object::Name(name.clone()), Object::Integer(0)];
                aside(run, scope, |inner| {
                    procedural(inner, &operands)?;
                    Ok(inner.state.text.font.take())
                })?
            }
            Typed::Number(number) => {
                let Some(generation) = self.overlay.generation(self.objects, number)? else {
                    return Ok(None);
                };
                let id = ObjectId { generation, number };
                let found = data::resolved(run.job, Object::Reference(id))?;
                aside(run, scope, |inner| {
                    text::set_font(inner, (&found, None), Fixed::default())?;
                    Ok(inner.state.text.font.take())
                })?
            }
            Typed::Stated(ref name, _) => aside(run, scope, |inner| {
                // As `gs` sets it (8.4.5).
                let job = inner.job;
                if let Some(found) = data::named(job, &inner.scope, Category::ExtGState, name)? {
                    stated(inner, found.id(), data::stored(found.value(), b"Font"))?;
                }
                Ok(inner.state.text.font.take())
            })?,
        };
        let held = made.as_ref().map(Rc::clone);
        let bytes = made
            .as_ref()
            .map_or(0, |found| found.bytes())
            .saturating_add(key.bytes());
        self.keep(bytes, |shelf, size| {
            let again = (Rc::clone(typed), held, size);
            let _before: Option<Again<Rc<Part<Typed>>, Font>> = shelf.fonts.insert(key, again);
        })?;
        Ok(made)
    }

    /// What `get` finds on the shelves kept before, else on its own.
    fn found<T, F>(&self, get: F) -> Option<T>
    where
        F: Fn(&Shelf) -> Option<T>,
    {
        let before = self.recalled.kept.try_borrow().ok();
        before
            .and_then(|kept| kept.find(&get))
            .or_else(|| self.kept.entries().find(get))
    }

    /// Keeps what `insert` adds, given the bytes of its entry, holding `bytes` beside it, as the
    /// renderer's caches keep what they read: an entry larger than [`RECALLED`] bytes alone in
    /// place of the one before, another in place of the others where they would pass them.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past the policy's objects, as [`counted`].
    fn keep<F>(&self, bytes: u64, insert: F) -> Result<(), PdfError>
    where
        F: FnOnce(&mut Shelf, u64),
    {
        let mut kept = self.kept.entries_mut();
        let size = bytes.saturating_add(ENTRY);
        let alone = size > RECALLED;
        if alone {
            kept.large = None;
        }
        if !alone && kept.small.bytes.saturating_add(size) > RECALLED {
            kept.small = Shelf::default();
        }
        let before = self
            .recalled
            .kept
            .try_borrow()
            .map_or(0, |found| found.count());
        counted(self.objects, kept.count().saturating_add(before))?;
        let Kept {
            ref mut large,
            ref mut small,
        } = *kept;
        let into = if alone {
            &mut **large.get_or_insert_default()
        } else {
            small
        };
        into.bytes = into.bytes.saturating_add(size);
        insert(into, size);
        Ok(())
    }

    /// What reads again in `job`, with `overlay`, what uses hold: what the save's rewrites kept in
    /// `recalled`, else read again and kept as the job's caches keep what they read; `font` as
    /// [`Context::font`](super::Context::font) holds.
    pub(super) fn new<'doc>(
        job: &Job<'doc>,
        overlay: &'job Overlay,
        (recalled, font): (&'job Recalled, Option<u32>),
    ) -> Self
    where
        'doc: 'job,
    {
        let mut kept = Yielding::default();
        kept.offer(job);
        Self {
            font,
            kept,
            objects: job.objects,
            overlay,
            recalled,
            scopes: RefCell::default(),
        }
    }

    /// The resources of `source`, read in `job`, held while it runs, as [`Recalled::scope`] keeps
    /// them.
    ///
    /// # Errors
    ///
    /// As [`Recalled::resources`] and [`scoped`]: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, the policy's objects or out of work, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an object stream in an unknown filter, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
    fn scope(&self, job: &Job<'_>, source: &Source) -> Result<Rc<Scope>, PdfError> {
        let key = spot(source);
        if let Some(found) = self.scopes.borrow().get(&key) {
            return Ok(Rc::clone(&found.1));
        }
        let resources = self
            .recalled
            .resources(self.objects, self.overlay, source)?;
        let made = self.recalled.scope(job, &resources)?;
        drop(resources);
        let mut scopes = self.scopes.borrow_mut();
        counted(self.objects, scopes.len())?;
        let _before: Option<(Source, Rc<Scope>)> =
            scopes.insert(key, (source.clone(), Rc::clone(&made)));
        Ok(made)
    }

    /// The space `pick` tells, read again on `run` as it was chosen; none where it cannot be
    /// (8.6.8).
    ///
    /// # Errors
    ///
    /// As running `cs` again: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a malformed operation or damaged object, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, the policy's objects or out of work, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for data it cannot decode, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
    fn space(
        &self,
        run: &mut Run<'_, '_>,
        pick: &Rc<Part<Pick>>,
    ) -> Result<Option<Rc<Space>>, PdfError> {
        let key = (spot(&pick.value.scope), pick.value.by.clone());
        let kept = self.found(|shelf| {
            shelf
                .spaces
                .get(&key)
                .map(|found| found.1.as_ref().map(Rc::clone))
        });
        if let Some(found) = kept {
            return Ok(found);
        }
        let scope = self.scope(run.job, &pick.value.scope)?;
        let made = match pick.value.by {
            By::Device(components) => Some(colour::device(
                run.job,
                &mut run.caches.spaces,
                &scope,
                components,
            )?),
            By::Name(ref name) => {
                let operands = [Object::Name(name.clone())];
                aside(run, scope, |inner| {
                    paint::color(inner, b"cs", &operands)?;
                    Ok(match inner.state.fill_space {
                        Selected::Pattern(Some(ref tint)) | Selected::Space(ref tint) => {
                            Some(Rc::clone(&tint.space))
                        }
                        Selected::Initial | Selected::Lost | Selected::Pattern(None) => None,
                    })
                })?
            }
        };
        let held = made.as_ref().map(Rc::clone);
        // What the caches of colour spaces hold counts there.
        let bytes = made
            .as_ref()
            .map_or(0, |found| found.bytes(&run.caches.spaces))
            .saturating_add(key.0.bytes())
            .saturating_add(key.1.bytes());
        self.keep(bytes, |shelf, size| {
            let again = (pick.value.scope.clone(), held, size);
            let _before: Option<Again<Source, Space>> = shelf.spaces.insert(key, again);
        })?;
        Ok(made)
    }

    /// The colour `tinted` tells, read again on `run`: its values in its space read again; none
    /// where that cannot be.
    ///
    /// # Errors
    ///
    /// As [`Self::space`]: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a malformed operation or damaged object, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, the policy's objects or out of work, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for data it cannot decode, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
    fn tint(
        &self,
        run: &mut Run<'_, '_>,
        tinted: &Rc<Part<Tinted>>,
    ) -> Result<Option<Rc<Tint>>, PdfError> {
        Ok(match tinted.value {
            Tinted::Picked(ref pick, ref values) => self.space(run, pick)?.map(|space| {
                Rc::new(Tint {
                    // Only text reads it.
                    cmyk: false,
                    space,
                    values: values.clone(),
                })
            }),
            Tinted::Whole(ref tint) => Some(Rc::clone(tint)),
        })
    }
}

impl Drop for Recall<'_> {
    fn drop(&mut self) {
        // Kept for the rewrites after.
        if let Ok(mut kept) = self.recalled.kept.try_borrow_mut() {
            kept.take_in(mem::take(&mut *self.kept.entries_mut()));
        }
    }
}

/// What the rewrites of a save read again of what uses hold, kept from one to the next as the
/// renderer's caches keep what they read (7.8.3, 8.6.8, 9.6.4).
///
/// It is counted once as what the save's changes hold from the end of the job that read it: a job
/// counts only what it reads.
pub(in crate::render::optimize::gray) struct Recalled {
    /// The bytes it counts as what the save's changes hold.
    counted: Cell<u64>,
    /// The greys of spaces by the digest of what they depend on, and the bytes they are charged.
    greys: RefCell<GreySpaces>,
    /// What is kept of what uses hold.
    kept: RefCell<Kept>,
    /// Resources read lately, the last last, and their scopes (7.8.3).
    recent: RefCell<Vec<Recent>>,
    /// The caches of colour spaces (8.6).
    spaces: Rc<Spaces>,
}

impl Recalled {
    /// Keeps what it holds within the decoded limit and the caches beside what else the save's
    /// changes in `objects` hold, and `recent` within [`RECALLED`] bytes beside the last and, of
    /// those larger alone, the one read last: `recent` first, the latest first, then the caches of
    /// colour spaces, then what is kept of what uses hold; what a job uses stays. Counts it so.
    fn fit(&self, objects: Objects<'_>, recent: &mut Vec<Recent>) {
        let base = objects.holding().saturating_sub(self.counted.get());
        let room = objects
            .decoded_limit()
            .saturating_add(CACHES)
            .saturating_sub(base);
        let (mut total, mut older, mut large, mut last) = (0_u64, 0_u64, false, true);
        // The latest first, dropped in one pass.
        recent.reverse();
        recent.retain_mut(|found| {
            let used = found.used();
            let larger = found.bytes() > RECALLED;
            let alone = mem::take(&mut last) || larger;
            // One larger alone: the one read last, unless a job uses another.
            if larger && large && !used {
                return false;
            }
            let fits = |more: u64| {
                total.saturating_add(more) <= room
                    && (alone || older.saturating_add(more) <= RECALLED)
            };
            if !used && !fits(found.bytes()) {
                // Without its scope where that fits.
                if found.scope.is_none() || !fits(found.bytes.saturating_add(ENTRY)) {
                    return false;
                }
                found.scope = None;
            }
            large |= larger;
            let cost = found.bytes();
            total = total.saturating_add(cost);
            if !alone {
                older = older.saturating_add(cost);
            }
            true
        });
        recent.reverse();
        let mut kept = self.kept.try_borrow_mut().ok();
        let shelved =
            |held: &Option<RefMut<'_, Kept>>| held.as_ref().map_or(0, |found| found.bytes());
        if total
            .saturating_add(self.spaces.bytes())
            .saturating_add(shelved(&kept))
            > room
        {
            // What is kept of what uses hold first, as it holds what the caches do.
            if let Some(ref mut found) = kept {
                found.release();
            }
            self.spaces.release();
        }
        total = total
            .saturating_add(self.spaces.bytes())
            .saturating_add(shelved(&kept));
        drop(kept);
        self.counted.set(total);
        if let Some(bounds) = objects.bounds() {
            bounds.set_holding(base.saturating_add(total));
        }
    }

    /// The grey of a space, by `key`, the digest of what it depends on: kept, else as `made`
    /// gives it, kept within [`GREYS`] bytes (8.6).
    ///
    /// # Errors
    ///
    /// Those of `made`.
    pub(in crate::render::optimize::gray) fn greyed<F>(
        &self,
        key: [u8; 32],
        made: F,
    ) -> Result<Option<Object>, PdfError>
    where
        F: FnOnce() -> Result<Option<Object>, PdfError>,
    {
        if let Some(known) = self.greys.borrow().0.get(&key) {
            return Ok(known.clone());
        }
        let found = made()?;
        let bytes = found.as_ref().map_or(0, data::size).saturating_add(ENTRY);
        let mut greys = self.greys.borrow_mut();
        if greys.1.saturating_add(bytes) > GREYS {
            *greys = (BTreeMap::new(), 0);
        }
        if bytes <= GREYS {
            greys.1 = greys.1.saturating_add(bytes);
            let _before: Option<Option<Object>> = greys.0.insert(key, found.clone());
        }
        Ok(found)
    }

    /// The scope of the resources kept that object `old` holds `at` its place, given directly,
    /// its colour spaces read in `job` and counted as kept, not by `job` (7.8.3).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
    pub(in crate::render::optimize::gray) fn kept(
        &self,
        job: &Job<'_>,
        (old, at): (u32, At),
    ) -> Result<Option<Rc<Scope>>, PdfError> {
        let held = self.recent.try_borrow().ok().and_then(|recent| {
            recent
                .iter()
                .rev()
                .find(|found| found.source.held((old, at)))
                .map(|found| Rc::clone(&found.resources))
        });
        let Some(resources) = held.filter(|found| matches!(**found, Object::Dictionary(_))) else {
            return Ok(None);
        };
        let scope = self.scope(job, &resources)?;
        let _read: Option<&Resolved> = readable(data::listed(job, &scope, Category::ColorSpace))?;
        self.weigh(job);
        if let Ok(mut recent) = self.recent.try_borrow_mut() {
            self.fit(job.objects, &mut recent);
        }
        job.recount()?;
        Ok(Some(scope))
    }

    /// The resources of `source` in `objects` and `overlay`, read once while kept and shared,
    /// counted as what the save's changes hold (7.8.3).
    ///
    /// # Errors
    ///
    /// As [`resourced`]: [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
    pub(in crate::render::optimize::gray) fn resources(
        &self,
        objects: Objects<'_>,
        overlay: &Overlay,
        source: &Source,
    ) -> Result<Rc<Object>, PdfError> {
        if let Ok(mut recent) = self.recent.try_borrow_mut()
            && let Some(at) = recent.iter().rposition(|found| found.source.alike(source))
        {
            // Read last now.
            let found = recent.remove(at);
            let made = Rc::clone(&found.resources);
            recent.push(found);
            if at.saturating_add(1) < recent.len() {
                self.fit(objects, &mut recent);
            }
            return Ok(made);
        }
        let mut read = resourced(objects, overlay, source)?;
        // Holding no more than counted.
        let _freed = read.compact();
        let made = Rc::new(read);
        if let Ok(mut recent) = self.recent.try_borrow_mut() {
            recent.push(Recent {
                bytes: data::size(&made),
                resources: Rc::clone(&made),
                scope: None,
                source: source.clone(),
            });
            self.fit(objects, &mut recent);
        }
        Ok(made)
    }

    /// The scope of `resources` in `job`: for resources kept, the one kept, else read; for
    /// others, read anew (7.8.3).
    ///
    /// # Errors
    ///
    /// As [`scoped`]: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an object stream in an unknown filter, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
    pub(in crate::render::optimize::gray) fn scope(
        &self,
        job: &Job<'_>,
        resources: &Rc<Object>,
    ) -> Result<Rc<Scope>, PdfError> {
        let kept = |recent: &[Recent]| -> Option<usize> {
            recent
                .iter()
                .rposition(|found| Rc::ptr_eq(&found.resources, resources))
        };
        if let Ok(recent) = self.recent.try_borrow()
            && let Some(found) = kept(&recent).and_then(|at| recent.get(at))
            && let Some(ref known) = found.scope
        {
            return Ok(Rc::clone(&known.scope));
        }
        // Resources given directly read from those kept, which count them.
        let shared = !matches!(**resources, Object::Reference(_))
            && self
                .recent
                .try_borrow()
                .is_ok_and(|recent| kept(&recent).is_some());
        let made = if shared {
            Rc::new(Scope::new(data::sharing(Rc::clone(resources))))
        } else {
            Rc::new(scoped(job, resources)?)
        };
        if let Ok(mut recent) = self.recent.try_borrow_mut()
            && let Some(at) = kept(&recent)
            && let Some(found) = recent.get_mut(at)
        {
            // Counted as the job ends.
            let mut counted = [false; 8];
            if let Some(last) = counted.last_mut() {
                *last = shared;
            }
            found.scope = Some(Scoped {
                bytes: 0,
                chained: false,
                counted,
                scope: Rc::clone(&made),
            });
        }
        Ok(made)
    }

    /// What `task` gives with caches of colour spaces of its own, which read those kept first and
    /// that keep what it read as it ends (8.6).
    ///
    /// # Errors
    ///
    /// Those of `task`.
    pub(in crate::render::optimize::gray) fn spaced<T, F>(&self, task: F) -> Result<T, PdfError>
    where
        F: FnOnce(&mut Spaces) -> Result<T, PdfError>,
    {
        let mut spaces = Spaces::beside(&self.spaces);
        let made = task(&mut spaces);
        spaces.join();
        made
    }

    /// Counts what the scopes kept hold as `job` ends, which `job` no longer counts, and lets go
    /// of the fonts given directly that they read, which are read again.
    fn weigh(&self, job: &Job<'_>) {
        let Ok(mut recent) = self.recent.try_borrow_mut() else {
            return;
        };
        for found in recent.iter_mut() {
            let Some(ref mut kept) = found.scope else {
                continue;
            };
            if let Ok(mut fonts) = kept.scope.fonts.try_borrow_mut() {
                fonts.clear();
            }
            let scope = Rc::clone(&kept.scope);
            let parts = scope
                .categories
                .iter()
                .map(OnceCell::get)
                .chain(iter::once(Some(&scope.resources)));
            for (counted, part) in kept.counted.iter_mut().zip(parts) {
                // Each scope holding it counts it.
                if !*counted && let Some(read) = part {
                    if read.lent() {
                        job.lent.borrow_mut().hand_over(read.value());
                    }
                    *counted = true;
                    kept.bytes = kept.bytes.saturating_add(data::size(read.value()));
                }
            }
            if !kept.chained
                && let Some(ends) = scope.chained.get()
            {
                kept.chained = true;
                let bytes = size(ends.len()).saturating_mul(ENDED);
                kept.bytes = kept.bytes.saturating_add(bytes);
            }
        }
    }

    /// What `task` gives, run in a job of `objects` and `overlay` that reads through it, with a
    /// render's work, at most what the save's pool has left, taken from it as the job starts and
    /// what is left given back as it ends: what the job keeps counts as what the save's changes
    /// hold as it ends. `progress` may cancel.
    ///
    /// # Errors
    ///
    /// Those of `task`.
    pub(in crate::render::optimize::gray) fn within<T, F>(
        &self,
        (objects, overlay, progress): (Objects<'_>, &Arc<Overlay>, Option<&dyn Progress>),
        task: F,
    ) -> Result<T, PdfError>
    where
        F: FnOnce(&Job<'_>) -> Result<T, PdfError>,
    {
        let most = work(objects);
        let units = shade::pooled(objects).map_or(most, |left| left.min(most));
        shade::draw(objects, units);
        let made = working((objects, units), overlay, progress, |job| {
            let made = task(job);
            self.weigh(job);
            // A job sharing the work of the one around it gave its own back as it began sharing.
            if !job.sharing.get() {
                shade::give(objects, job.work.get().min(units));
            }
            made
        });
        if let Ok(mut recent) = self.recent.try_borrow_mut() {
            self.fit(objects, &mut recent);
        }
        made
    }
}

impl Default for Recalled {
    fn default() -> Self {
        Self {
            counted: Cell::new(0),
            greys: RefCell::default(),
            kept: RefCell::default(),
            recent: RefCell::default(),
            spaces: Rc::new(Spaces::keeping()),
        }
    }
}

impl Yield for Recalled {
    fn give_way(&self, job: &Job<'_>) {
        // What a job uses stays; what is kept of what uses hold first, as it holds what the
        // caches do.
        if let Ok(mut kept) = self.kept.try_borrow_mut() {
            kept.release();
        }
        self.spaces.release();
        if let Ok(mut recent) = self.recent.try_borrow_mut() {
            recent.retain_mut(|found| {
                if found
                    .scope
                    .as_ref()
                    .is_some_and(|known| Rc::strong_count(&known.scope) == 1)
                {
                    found.scope = None;
                }
                found.used()
            });
            self.fit(job.objects, &mut recent);
        }
    }
}

/// Resources [`Recalled`] keeps.
struct Recent {
    /// Their bytes.
    bytes: u64,
    /// They.
    resources: Rc<Object>,
    /// Their scope, once read.
    scope: Option<Scoped>,
    /// Where they are.
    source: Source,
}

impl Recent {
    /// The bytes it holds, as far as counted.
    fn bytes(&self) -> u64 {
        let scoped = self.scope.as_ref().map_or(0, |found| found.bytes);
        self.bytes.saturating_add(ENTRY).saturating_add(scoped)
    }

    /// Whether a job uses it.
    fn used(&self) -> bool {
        // Its scope may share them.
        let shared = self
            .scope
            .as_ref()
            .is_some_and(|kept| kept.scope.resources.is(&self.resources));
        Rc::strong_count(&self.resources) > usize::from(shared).saturating_add(1)
            || self
                .scope
                .as_ref()
                .is_some_and(|kept| Rc::strong_count(&kept.scope) > 1)
    }
}

/// The scope of resources [`Recalled`] keeps.
struct Scoped {
    /// The bytes it holds, as far as counted.
    bytes: u64,
    /// Its [`Scope::chained`] counted.
    chained: bool,
    /// Its parts counted: its categories, in [`Category`]'s order, then its resources.
    counted: [bool; 8],
    /// It.
    scope: Rc<Scope>,
}

/// Entries of [`Kept`], each holding what its key points to.
#[derive(Default)]
struct Shelf {
    /// The bytes they hold.
    bytes: u64,
    /// Type 3 fonts.
    fonts: BTreeMap<Typeface, Again<Rc<Part<Typed>>, Font>>,
    /// Spaces, by where and what chose them.
    spaces: BTreeMap<(Spot, By), Again<Source, Space>>,
}

impl Shelf {
    /// Its entries.
    const fn count(&self) -> usize {
        self.fonts.len().saturating_add(self.spaces.len())
    }

    /// Lets go of the entries nothing else holds.
    fn release(&mut self) {
        let mut freed = 0_u64;
        // Whether one of `bytes` that `holders` hold stays.
        let mut stays = |holders: Option<usize>, bytes: u64| {
            let held = holders.is_some_and(|count| count > 1);
            if !held {
                freed = freed.saturating_add(bytes);
            }
            held
        };
        self.fonts
            .retain(|_key, found| stays(found.1.as_ref().map(Rc::strong_count), found.2));
        self.spaces
            .retain(|_key, found| stays(found.1.as_ref().map(Rc::strong_count), found.2));
        self.bytes = self.bytes.saturating_sub(freed);
    }

    /// Keeps what `other` keeps but it.
    fn take_in(&mut self, other: Self) {
        for (key, found) in other.fonts {
            if !self.fonts.contains_key(&key) {
                self.bytes = self.bytes.saturating_add(found.2);
                let _none: Option<Again<Rc<Part<Typed>>, Font>> = self.fonts.insert(key, found);
            }
        }
        for (key, found) in other.spaces {
            if !self.spaces.contains_key(&key) {
                self.bytes = self.bytes.saturating_add(found.2);
                let _none: Option<Again<Source, Space>> = self.spaces.insert(key, found);
            }
        }
    }
}

/// Where resources are, as [`Kept`] and [`Recall`] tell them apart: in a Type 3 font by what
/// tells it, else by what the walk read them from.
#[derive(Eq, Ord, PartialEq, PartialOrd)]
enum Spot {
    /// In a Type 3 font.
    Font(Box<Typeface>),
    /// An object, by number and generation.
    Is(u32, u16),
    /// None.
    None,
    /// An object's own, by its number and generation.
    Own(u32, u16),
    /// Those of a page.
    Page(*const Inheritance),
}

impl Spot {
    /// The bytes it holds beside itself.
    fn bytes(&self) -> u64 {
        match *self {
            Self::Font(ref face) => PART.saturating_add(face.bytes()),
            Self::Is(..) | Self::None | Self::Own(..) | Self::Page(_) => 0,
        }
    }
}

/// A Type 3 font as [`Kept`] tells it: by its number, else by the name `Tf` or the `ExtGState`
/// that set it gave, where (8.4.5, 9.3.1, 9.6.4).
#[derive(Eq, Ord, PartialEq, PartialOrd)]
enum Typeface {
    /// By the name, there.
    Named(Vec<u8>, Spot),
    /// By its number.
    Number(u32),
    /// As the `ExtGState` of the name, there, sets it.
    Stated(Vec<u8>, Spot),
}

impl Typeface {
    /// The bytes it holds beside itself.
    fn bytes(&self) -> u64 {
        match *self {
            Self::Named(ref name, ref spot) | Self::Stated(ref name, ref spot) => {
                size(name.len()).saturating_add(spot.bytes())
            }
            Self::Number(_) => 0,
        }
    }
}

/// `source` as [`Kept`] tells it.
fn spot(source: &Source) -> Spot {
    match *source {
        Source::Font(ref face) => Spot::Font(Box::new(typeface(&face.0.value))),
        Source::Is(id) => Spot::Is(id.number, id.generation),
        Source::None => Spot::None,
        Source::Own(id) => Spot::Own(id.number, id.generation),
        Source::Page(_, ref inherited) => Spot::Page(Rc::as_ptr(inherited)),
    }
}

/// `typed` as [`Kept`] tells it.
fn typeface(typed: &Typed) -> Typeface {
    match *typed {
        Typed::Named(ref name, ref source) => Typeface::Named(name.clone(), spot(source)),
        Typed::Number(number) => Typeface::Number(number),
        Typed::Stated(ref name, ref source) => Typeface::Stated(name.clone(), spot(source)),
    }
}
