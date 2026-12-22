//! The walk of the content that plans turning grey: how each content stream is drawn, and what
//! resources draw (ISO 32000-2:2020, 7.8.3, 8.6.5.6).

use alloc::collections::btree_map::Entry;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::rc::Rc;
use core::{mem, slice};

use crate::annotations::same;
use crate::objects::ObjectId;
use crate::overlay::{Object, Overlay};
use crate::render::colour::{self, Intent, Spaces};
use crate::render::data::{self, Category, Resolved, Scope};
use crate::render::geometry::Matrix;
use crate::render::interpret::state::{self, Fill, Selected, State};
use crate::render::interpret::{Run, retint};
use crate::render::job::{self, Job};
use crate::render::optimize::gray::content::{
    Colours, Face, Fate, Glyphs, Listing, Origins, SHOWN, Saved, Start,
};
use crate::render::optimize::gray::{
    ALL, Additions, Began, Copied, Copies, DEFAULTS, Drawn, Draws, Lies, Noted, Painters, Picked,
    Relayed, Rename, Scoping, Source, Use, chain_end, coloured, content, defaulted, depends,
    dotted, family, font_named, head, held, identity, kind, leads, narrow, ordered, rank,
    resourced, scoped, sized, spanned,
};
use crate::render::optimize::walk::{
    Begun, Inheritance, Inherited, Keys, Memo, Spanned, Via, Visit, painting, work,
};
use crate::render::optimize::{counted, kept, readable};
use crate::render::text::Font;
use crate::render::text::font::Code;
use crate::store::Objects;
use crate::syntax::Value;
use crate::writer::{OPERATION, size};
use crate::{ErrorCode, PdfError};

/// The bytes a use after the first is charged beside [`USE`].
///
/// More than the 64-bit sizes of its entries in [`Gray::alike`](super::Gray::alike), 44, and
/// [`Gray::standing`](super::Gray::standing), 12, in tree nodes half full, and in
/// [`Gray::added`](super::Gray::added), 24, and [`Gray::copies`](super::Gray::copies), 16, doubled.
const AGAIN: u64 = 232;

/// The bytes where a use begins is charged: the 64-bit size, as [`Began`] holds it in an [`Rc`].
const BEGAN: u64 = 224;

/// The bytes an entry of [`Frame::saved`] is charged: the 64-bit size.
const CHOICES: u64 = 120;

/// The bytes a name in [`Frame::chose`] is charged beside its own: the 64-bit size of its counts.
const CHOSEN: u64 = 16;

/// The bytes a use drawn within content is charged: more than the 64-bit size of its entry in
/// [`Walk::contexts`], 24, in tree nodes half full.
const CONTEXT: u64 = 64;

/// What the other name of a resource named again adds to its own at most beside a dot for each
/// key of [`Rename::taken`] that begins with its name and a dot: a dot and 16 hexadecimal digits,
/// and a dot.
const DOTTED: usize = 18;

/// The bytes charged an object drawn by resources with default spaces: more than the 64-bit size
/// of its entry in [`Gray::draws`](super::Gray::draws), in tree nodes half full.
const DRAW: u64 = 64;

/// The bytes a content stream drawn is charged: more than the 64-bit size of its entry in
/// [`Gray::drawn`](super::Gray::drawn), 44, in tree nodes half full.
const DRAWN: u64 = 112;

/// The bytes a content stream drawn by name is charged for each object holding the category
/// dictionary naming it: more than the 64-bit size of its entry in [`Walk::holding`], in tree
/// nodes half full.
const HOLDING: u64 = 32;

/// The bytes an object leading to a resource named again is charged: its 64-bit size, 4, in the
/// table of what leads to it and the list being placed, doubled.
const LED: u64 = 8;

/// The bytes a place is charged: the 64-bit size.
const PLACE: u64 = 32;

/// The bytes a copy of an object leading to a resource named again is charged beside the object's,
/// as written whole.
///
/// More than the 64-bit size of its entry in [`Gray::relayed`](super::Gray::relayed), 28, in tree
/// nodes half full, and in [`Gray::added`](super::Gray::added), 24, doubled.
const RELAYED: u64 = 120;

/// The bytes a resource named again is charged beside five times its name and [`DOTTED`].
///
/// More than the 64-bit sizes of its entries in [`Walk::renames`], 112, the table of what leads to
/// it, 80, [`Gray::dotted`](super::Gray::dotted), 64, in tree nodes half full, of their targets, 16
/// each, its entries in [`Gray::additions`](super::Gray::additions), 16, doubled, the order they
/// are placed in, 16, and [`Gray::paged`](super::Gray::paged), 56, and the counts of its other
/// name, 16.
const RENAME: u64 = 784;

/// The bytes an object drawn is charged where noted first: more than the 64-bit size of its entry
/// in the table of scopes, in tree nodes half full.
const SCOPE: u64 = 96;

/// The bytes an object sharing a use is charged: more than the 64-bit size of its entries in the
/// tables of uses and copies, in tree nodes partly full.
const SHARE: u64 = 128;

/// The bytes a slot of [`Drawn::uses`] is charged: the 64-bit size.
const SLOT: u64 = 48;

/// The bytes a resource named again is charged for each target after the first: their 64-bit
/// size, 16, in it and the table of what leads to it, doubled.
const TARGET: u64 = 64;

/// The bytes a use is charged beside its slot: more than the 64-bit size of its entry in
/// [`Gray::digests`](super::Gray::digests), 48, in tree nodes half full.
const USE: u64 = 120;

/// A scope walked.
pub(super) struct Frame {
    /// The use walked, by its stream's number and its index, or the page's number and none.
    caller: Option<(u32, u32)>,
    /// What chose the fill's and the stroke's pattern and the font (8.6.8, 9.3.1).
    chose: [Option<Naming>; 3],
    /// Where the operation run last is `Tf`: the font before it, and what chose that.
    fonting: Option<(Option<Rc<Font>>, Option<Naming>)>,
    /// The bytes it and [`Self::saved`] take.
    held: u64,
    /// The object holding its resources.
    holder: u32,
    /// What the operation run last names: its category, and it.
    naming: Option<(&'static [u8], Naming)>,
    /// The operations run.
    ops: usize,
    /// What chose them as each state was saved (8.4.2).
    saved: Vec<[Option<Naming>; 3]>,
    /// Where its resources are.
    source: Source,
}

/// The objects leading from a resource named again, by the object holding its category
/// dictionary, its name and what it draws otherwise, by number and use, to that, by number.
type Led = BTreeMap<(u32, Vec<u8>, Vec<(u32, usize)>), Vec<u32>>;

/// The operation that names a resource: the name, its place in turn and, in a page's content, the
/// stream it lies in alone.
#[derive(Clone)]
struct Naming {
    /// The name.
    name: Rc<[u8]>,
    /// Its place.
    ordinal: usize,
    /// The stream; none where across streams, or where not yet known.
    stream: Option<usize>,
}

/// One of a page's content streams, as turning the page grey finds it (7.8.2).
#[derive(Clone, Copy)]
pub(super) struct Place {
    /// What turning the page grey makes of it so far.
    fate: Fate,
    /// A long operation lies in it and the one before.
    linked: bool,
    /// What the long operations in it make of it, where written anew.
    long: Fate,
    /// Its use noted.
    noted: Option<(u32, usize)>,
}

/// A first use being walked: the device spaces it draws in.
pub(super) struct Probe {
    /// The length of [`Walk::stack`] with its scope.
    depth: usize,
    /// The device spaces it draws in so far, as [`ALL`] tells.
    drawn: u8,
    /// The object holding its resources.
    holder: u32,
    /// Its content stream's number and its index.
    key: (u32, usize),
}

/// The content walked, and how each stream is drawn.
#[derive(Default)]
pub(super) struct Walk {
    /// What [`Gray::again`](super::Gray::again) holds.
    pub again: BTreeMap<(u32, usize), Scoping>,
    /// What [`Gray::aliases`](super::Gray::aliases) holds.
    pub aliases: BTreeMap<u32, u32>,
    /// What [`Gray::arrays`](super::Gray::arrays) holds.
    pub arrays: BTreeMap<u32, ObjectId>,
    /// Where the use noted last begins, which one alike shares.
    pub began: Option<Rc<Began>>,
    /// What [`Gray::categories`](super::Gray::categories) holds.
    pub categories: BTreeSet<u32>,
    /// The bytes [`Self::stack`] takes, as each [`Frame::held`] tells, beside [`Self::held`].
    pub choices: u64,
    /// Of what the operation run last chose, at the page's content, its slot in [`Frame::chose`].
    pub chosen: Option<usize>,
    /// The page, holding its content streams' uses.
    pub contents: u32,
    /// The use of each content stream drawn within content, by number and a digest of how.
    pub contexts: BTreeMap<(u32, u64), usize>,
    /// The objects holding resources walked, by number, and of the device spaces as [`ALL`] tells,
    /// those whose default spaces were probed, then shifted by 3, those that cannot be read
    /// (8.6.5.6).
    pub defaults: BTreeMap<u32, u8>,
    /// Content streams by number.
    pub drawn: BTreeMap<u32, Drawn>,
    /// What [`Gray::draws`](super::Gray::draws) holds.
    pub draws: Draws,
    /// The Type 3 font whose resources, given directly, were probed last, and of the device
    /// spaces as [`Self::defaults`] tells, those probed and those that cannot be read (8.6.5.6,
    /// 9.6.4).
    pub face: Option<(Rc<Face>, u8)>,
    /// Of each image, shading and pattern drawn with other resources than first, by number, a digest
    /// of how first drawn.
    pub firsts: BTreeMap<u32, u64>,
    /// Content streams walked where colour may be given, by number, and the Type 3 font and the
    /// patterns they begin in (8.7.3.3, 8.7.4.2, 9.6.4).
    pub free: Memo,
    /// What [`Gray::functions`](super::Gray::functions) holds.
    pub functions: BTreeMap<u64, u32>,
    /// What was read of each Type 3 glyph.
    pub glyphs: Glyphs,
    /// The bytes the uses, their saved states, the pages' lists of content streams and what they
    /// inherit take.
    pub held: u64,
    /// Of each content stream drawn by name, by number and the object holding the category
    /// dictionary naming it, its use there; [`u32::MAX`] where it draws several.
    pub holding: BTreeMap<(u32, u32), u32>,
    /// What [`Gray::identical`](super::Gray::identical) holds.
    pub identical: BTreeMap<u32, u64>,
    /// What the page walked last inherits, which a page after it inheriting alike shares.
    pub inheriting: Option<Rc<Inheritance>>,
    /// The page's operation run last is an inline image.
    pub inline: bool,
    /// What [`Gray::inner`](super::Gray::inner) holds.
    pub inner: BTreeMap<(u32, usize), (u32, usize)>,
    /// The patterns and fonts given directly.
    pub keys: Keys,
    /// The list of content streams and what is inherited of the page walked last that noted its
    /// streams' uses, which a page after it listing alike shares, and its number.
    pub last: Option<(Rc<[Object]>, Rc<Inheritance>, u32)>,
    /// The `ExtGState` resources noted, by number.
    pub masks: BTreeSet<u32>,
    /// What [`Gray::named`](super::Gray::named) holds.
    pub named: BTreeMap<u32, u32>,
    /// The page's first content stream whose last read for it is not yet known.
    pub open: usize,
    /// Until the page's first operation runs, none; then whether where it begins is yet to be
    /// rewritten for the colours content begins with (8.6.5.6).
    pub opening: Option<bool>,
    /// What the colours, patterns and Type 3 fonts the page's content set are held as.
    pub origins: Origins,
    /// The pages walked.
    pub pages: u64,
    /// What [`Gray::painters`](super::Gray::painters) holds.
    pub painters: Painters,
    /// What [`Gray::painting`](super::Gray::painting) holds.
    pub painting: BTreeMap<(u32, bool), Vec<Picked>>,
    /// What [`Gray::parents`](super::Gray::parents) holds.
    pub parents: BTreeMap<u32, ObjectId>,
    /// The page's content streams, in turn.
    pub placed: Vec<Place>,
    /// The first uses being walked whose resources the walk does not change, the innermost last.
    pub probing: Vec<Probe>,
    /// What [`Gray::renames`](super::Gray::renames) holds.
    pub renames: BTreeMap<(u32, u32, usize), Rename>,
    /// Until the page's list of content streams is read, none; then whether the page lists the
    /// streams and inherits as [`Self::last`] tells, so draws as that page, an alias of it: none
    /// noted.
    pub repeated: Option<bool>,
    /// The page's operation run last is a colour operator replaced, or names a resource again.
    pub replaced: bool,
    /// The use after the first of each image, shading and pattern drawn, by number and a digest of
    /// how.
    pub rescoped: BTreeMap<(u32, u64), usize>,
    /// What [`Gray::scopes`](super::Gray::scopes) holds.
    pub scopes: BTreeMap<u32, (Option<Source>, Intent)>,
    /// What [`Gray::spans`](super::Gray::spans) holds.
    pub spans: BTreeSet<u32>,
    /// Each scope walked, the innermost last.
    pub stack: Vec<Frame>,
    /// The states the page's content saves.
    pub states: Option<Rc<Saved>>,
    /// The objects holding resources counted in [`Self::named`], and the Type 3 fonts by reference
    /// walked: what [`Gray::holders`](super::Gray::holders) holds.
    pub tallied: BTreeSet<u32>,
    /// What [`Gray::thumbs`](super::Gray::thumbs) holds.
    pub thumbs: BTreeSet<u32>,
    /// The uses of content streams, by number and index, that draw in a device space whose default
    /// space cannot be read, and the device spaces they draw in, as [`ALL`] tells (8.6.5.6).
    pub unread: BTreeMap<(u32, usize), u8>,
    /// What is read for [`Self::open`] holds an inline image.
    pub wide: bool,
}

impl Walk {
    /// Notes the `ExtGState` dictionary `found` and its soft mask where they hold a backdrop,
    /// which is in the resources walked, with the rendering intent `intent` as the parameters
    /// before the soft mask set it; `found` given directly by the name `key` in those resources as
    /// [`Self::given`] notes it (8.4.5, 8.6.5.6, 8.6.5.8, 11.6.5.2).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Malformed`] or
    /// [`ErrorCode::Unsupported`] for an object that cannot be read, [`ErrorCode::Io`],
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
    fn backdrops(
        &mut self,
        run: &Run<'_, '_>,
        found: &Resolved,
        (mut intent, key): (Intent, Option<&[u8]>),
    ) -> Result<(), PdfError> {
        let job = run.job;
        // Its parameters are set in turn.
        for pair in data::pairs(found.value()).map_or(&[][..], Vec::as_slice) {
            if pair.0 == b"SMask" {
                break;
            }
            if pair.0 == b"RI"
                && let Some(read) = kept(data::resolve(job, &pair.1))?
                && let Some(name) = data::name(read.value())
            {
                intent = state::intent(name);
            }
        }
        let mask = data::entry(job, found.value(), b"SMask")?;
        if data::pairs(found.value()).is_some_and(coloured) {
            match (found.id(), key) {
                (None, Some(name)) => {
                    let _first: bool =
                        self.given(run, (Category::ExtGState, b"ExtGState", name), intent)?;
                }
                (id, _) => self.scoped(run, id, intent)?,
            }
        }
        if data::pairs(mask.value()).is_some_and(coloured) {
            self.scoped(run, mask.id(), intent)?;
        }
        Ok(())
    }

    /// Notes in [`Self::draws`] object `id` drawn by the resources being walked, where they have
    /// default spaces, of patterns where `patterned` (8.6.5.6).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Malformed`] or
    /// [`ErrorCode::Unsupported`] for an object that cannot be read, [`ErrorCode::Io`],
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
    fn draw(
        &mut self,
        run: &Run<'_, '_>,
        id: Option<ObjectId>,
        patterned: bool,
    ) -> Result<(), PdfError> {
        let Some(found) = id else {
            return Ok(());
        };
        let Some((number, whole)) = self.source(run)?.as_ref().and_then(Source::holder) else {
            return Ok(());
        };
        let key = (number, whole, found.number);
        if self.draws.contains_key(&key) {
            return Ok(());
        }
        counted(run.job.objects, self.draws.len())?;
        self.hold(run.job, DRAW)?;
        let _before: Option<(ObjectId, bool)> = self.draws.insert(key, (found, patterned));
        Ok(())
    }

    /// Notes what `painter`'s resources, with default spaces, paint first, `picked`, where they
    /// are other than those that chose it, `chooser`'s (8.6.5.6, 8.7.2).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past the object or decoded limit.
    fn elsewhere(
        &mut self,
        job: &Job<'_>,
        painter: Option<&Source>,
        (picked, chooser): (Picked, Option<Source>),
    ) -> Result<(), PdfError> {
        let Some(place) = painter.and_then(Source::holder) else {
            return Ok(());
        };
        if chooser.as_ref().and_then(Source::holder) == Some(place) {
            return Ok(());
        }
        counted(job.objects, self.painting.len())?;
        let named = match picked {
            Picked::Named(ref named) => named.0.len(),
            Picked::Listed(_) | Picked::Object(_) => 0,
        };
        self.hold(job, SHARE.saturating_add(size(named)))?;
        self.painting.entry(place).or_default().push(picked);
        Ok(())
    }

    /// Counts in [`Self::functions`] the function the shading `shading`, drawn first, refers to,
    /// by its key: alike for functions alike, else its number; and that key in the shading's space
    /// over its inputs (7.10.1).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past the object or decoded limit, [`ErrorCode::Io`],
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`] reading
    /// the function.
    fn function(&mut self, job: &Job<'_>, shading: &Object) -> Result<(), PdfError> {
        let Object::Reference(id) = *data::stored(shading, b"Function") else {
            return Ok(());
        };
        let key = if let Some(&known) = self.identical.get(&id.number) {
            known
        } else {
            let found = identity(job, id)?.unwrap_or_else(|| u64::from(id.number));
            counted(job.objects, self.identical.len())?;
            self.hold(job, SHARE)?;
            let _before: Option<u64> = self.identical.insert(id.number, found);
            found
        };
        let entries = data::pairs(shading).map_or(&[][..], Vec::as_slice);
        for found in [key, spanned(key, entries)] {
            if !self.functions.contains_key(&found) {
                counted(job.objects, self.functions.len())?;
                self.hold(job, SHARE)?;
            }
            let uses = self.functions.entry(found).or_default();
            *uses = uses.saturating_add(1);
        }
        Ok(())
    }

    /// Notes the resource `name` of `category`, `key` in resources, given directly and drawn
    /// first with `intent`: under the dictionary listing it where that is referred to, as
    /// [`Self::scoped`] does, else by where the resources walked lie, with them where `intent` is
    /// not the default; whether noted so first (7.8.3, 8.6.5.8).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Malformed`] or
    /// [`ErrorCode::Unsupported`] for an object that cannot be read, [`ErrorCode::Io`],
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
    fn given(
        &mut self,
        run: &Run<'_, '_>,
        (category, key, name): (Category, &'static [u8], &[u8]),
        intent: Intent,
    ) -> Result<bool, PdfError> {
        let job = run.job;
        let listed = data::listed(job, &run.scope, category)?.id();
        if let Some(id) = listed {
            let first = !self.scopes.contains_key(&id.number);
            self.painter(job, (id.number, true, key, name.to_vec()), |_, _| Ok(None))?;
            self.draw(run, listed, false)?;
            self.scoped(run, listed, intent)?;
            return Ok(first);
        }
        let Some(source) = self.stack.last().map(|top| top.source.clone()) else {
            return Ok(false);
        };
        let Some((place, font)) = self.lister(job)? else {
            return Ok(false);
        };
        let told = (place.0, place.1, key, font_named(font, name));
        let first = !self.painters.contains_key(&told);
        self.painter(job, told, |_, _| {
            Ok((rank(intent) != 0).then_some((Some(source), intent)))
        })?;
        Ok(first)
    }

    /// Counts `bytes` more as held, within the decoded limit.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past the decoded limit.
    fn hold(&mut self, job: &Job<'_>, bytes: u64) -> Result<(), PdfError> {
        held(job.objects, (&mut self.held, self.choices), bytes)?;
        self.told(job);
        Ok(())
    }

    /// Notes in [`Self::holding`] content stream `number` drawn at its use `index` by `holder`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past the object or decoded limit.
    fn holds(
        &mut self,
        job: &Job<'_>,
        (number, holder): (u32, u32),
        index: usize,
    ) -> Result<(), PdfError> {
        let held = (number, holder);
        let at = narrow(index);
        match self.holding.get(&held).copied() {
            Some(known) if known != at => {
                let _before: Option<u32> = self.holding.insert(held, u32::MAX);
            }
            Some(_) => {}
            None => {
                counted(job.objects, self.holding.len())?;
                self.hold(job, HOLDING)?;
                let _before: Option<u32> = self.holding.insert(held, at);
            }
        }
        Ok(())
    }

    /// What the page walked inherits, `inherited`, its own resources read again where needed:
    /// what the page walked before inherits where alike, else it, held (7.7.3.4).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past the decoded limit.
    fn inherit(
        &mut self,
        job: &Job<'_>,
        inherited: &Rc<Inheritance>,
    ) -> Result<Rc<Inheritance>, PdfError> {
        let kept = if inherited.own {
            Rc::new(Inheritance {
                holder: inherited.holder,
                own: true,
                referred: inherited.referred,
                resources: Object::Null,
            })
        } else {
            Rc::clone(inherited)
        };
        // Alike where the same entry gives them: a page's own, given directly, are its alone.
        if let Some(known) = self.inheriting.as_ref()
            && (Rc::ptr_eq(known, &kept)
                || ((known.holder, known.own, known.referred)
                    == (kept.holder, kept.own, kept.referred)
                    && same(&known.resources, &kept.resources)))
        {
            return Ok(Rc::clone(known));
        }
        self.hold(job, data::size(&kept.resources))?;
        self.inheriting = Some(Rc::clone(&kept));
        Ok(kept)
    }

    /// Notes `items`, the page's list of content streams: that of [`Self::last`] where alike,
    /// else it, held; the page repeated where it inherits alike too (7.7.3.3).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past the object or decoded limit, or where the page's places
    /// cannot grow.
    fn list(&mut self, job: &Job<'_>, items: &Rc<[Object]>) -> Result<(), PdfError> {
        let Some(inherited) = self.inheriting.clone() else {
            return Ok(());
        };
        let known = self
            .last
            .as_ref()
            .map(|found| &found.0)
            .filter(|found| {
                Rc::ptr_eq(found, items)
                    || (found.len() == items.len()
                        && found
                            .iter()
                            .zip(items.iter())
                            .all(|(one, two)| same(one, two)))
            })
            .map(Rc::clone);
        let list = if let Some(found) = known {
            found
        } else {
            let bytes = items
                .iter()
                .fold(0_u64, |sum, item| sum.saturating_add(data::size(item)));
            self.hold(job, bytes)?;
            Rc::clone(items)
        };
        let repeats = self
            .last
            .as_ref()
            .filter(|found| Rc::ptr_eq(&found.0, &list) && Rc::ptr_eq(&found.1, &inherited))
            .map(|found| found.2);
        self.repeated = Some(repeats.is_some());
        if let Some(page) = repeats {
            // Drawn as that page, it refers to the copies that page does.
            counted(job.objects, self.aliases.len())?;
            self.hold(job, SHARE)?;
            let _before: Option<u32> = self.aliases.insert(self.contents, page);
        } else {
            // One place a stream, made whole at once.
            self.placed
                .try_reserve_exact(list.len().saturating_sub(self.placed.len()))
                .map_err(|_error| PdfError::new(ErrorCode::LimitExceeded, OPERATION))?;
            self.last = Some((list, inherited, self.contents));
            self.told(job);
        }
        Ok(())
    }

    /// Where the resources being walked lie, as [`Source::noted`] tells.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`],
    /// [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
    fn lister(&self, job: &Job<'_>) -> Result<Option<Noted<'_>>, PdfError> {
        let Some(source) = self.stack.last().map(|top| &top.source) else {
            return Ok(None);
        };
        source.noted(job)
    }

    /// Notes in [`Self::painters`] the resource `name` of `category`, `key` in resources, drawn:
    /// under the dictionary listing it where that is referred to, else by where the resources
    /// walked lie (7.8.3).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`],
    /// [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
    fn lists(
        &mut self,
        run: &Run<'_, '_>,
        (category, key): (Category, &'static [u8]),
        name: &[u8],
    ) -> Result<(), PdfError> {
        let listed = readable(data::listed(run.job, &run.scope, category).map(Resolved::id))?;
        let (place, named) = match listed {
            Some(Some(id)) => ((id.number, true), name.to_vec()),
            Some(None) => match self.lister(run.job)? {
                Some((found, font)) => (found, font_named(font, name)),
                None => return Ok(()),
            },
            None => return Ok(()),
        };
        self.painter(run.job, (place.0, place.1, key, named), |_, _| Ok(None))
    }

    /// The `ExtGState` resource `key` set: its backdrops where first set (8.4.5, 8.6.5.6,
    /// 11.6.5.2).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Malformed`] or
    /// [`ErrorCode::Unsupported`] for an object that cannot be read, [`ErrorCode::Io`],
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
    fn masked(&mut self, run: &Run<'_, '_>, key: &[u8]) -> Result<(), PdfError> {
        let job = run.job;
        let Some(found) = data::named(job, &run.scope, Category::ExtGState, key)? else {
            return Ok(());
        };
        if found.id().is_some_and(|id| self.masks.contains(&id.number)) {
            return Ok(());
        }
        self.backdrops(run, &found, (run.state.intent, Some(key)))?;
        if let Some(id) = found.id() {
            counted(job.objects, self.masks.len())?;
            let _new: bool = self.masks.insert(id.number);
        }
        Ok(())
    }

    /// The shading `key` drawn: noted with the resources that draw it, where given directly as
    /// [`Self::given`] notes it, unless colour may not be given (7.8.3, 8.7.3.3, 8.7.4.3).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Malformed`] or
    /// [`ErrorCode::Unsupported`] for an object that cannot be read, [`ErrorCode::Io`],
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
    fn noted(&mut self, run: &Run<'_, '_>, key: &[u8]) -> Result<(), PdfError> {
        let job = run.job;
        if run.locked_color {
            return Ok(());
        }
        let Some(found) = data::named(job, &run.scope, Category::Shading, key)? else {
            return Ok(());
        };
        match found.id() {
            None => {
                // Its function counted where first noted.
                if self.given(run, (Category::Shading, b"Shading", key), run.state.intent)? {
                    self.function(job, found.value())?;
                }
                Ok(())
            }
            Some(id) => {
                if !self.scopes.contains_key(&id.number) {
                    self.function(job, found.value())?;
                }
                self.draw(run, Some(id), false)?;
                self.scoped(run, Some(id), run.state.intent)?;
                let space = data::entry(job, found.value(), b"ColorSpace")?;
                let index = self.scope_use(run, id, (space.value(), run.state.intent))?;
                self.rename(run, (b"Shading", None), (id.number, index))
            }
        }
    }

    /// Notes `told` in [`Gray::painters`](super::Gray::painters), counted and held, with what
    /// `first` makes of its name, unless noted.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past the object or decoded limit, and `first`'s errors.
    fn painter<F>(
        &mut self,
        job: &Job<'_>,
        told: (u32, bool, &'static [u8], Vec<u8>),
        first: F,
    ) -> Result<(), PdfError>
    where
        F: FnOnce(&mut Self, &[u8]) -> Result<Option<(Option<Source>, Intent)>, PdfError>,
    {
        if self.painters.contains_key(&told) {
            return Ok(());
        }
        counted(job.objects, self.painters.len())?;
        self.hold(job, SHARE.saturating_add(size(told.3.len())))?;
        let found = first(self, &told.3)?;
        let _before: Option<Option<(Option<Source>, Intent)>> = self.painters.insert(told, found);
        Ok(())
    }

    /// Notes the shading pattern `found` drawn, its shading `shading`, with `intent`, the fill, or
    /// the stroke where `stroking`: each by reference at its use, named again where drawn otherwise
    /// than first (7.8.3, 8.7.4.2).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Malformed`] or
    /// [`ErrorCode::Unsupported`] for an object that cannot be read, [`ErrorCode::Io`],
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
    fn patterned(
        &mut self,
        run: &Run<'_, '_>,
        (found, shading, intent): (&Resolved, &Resolved, Intent),
        stroking: bool,
    ) -> Result<(), PdfError> {
        let job = run.job;
        let space = data::entry(job, shading.value(), b"ColorSpace")?;
        let drawn = (space.value(), intent);
        let pattern = match found.id() {
            Some(id) => Some((id.number, self.scope_use(run, id, drawn)?)),
            None => None,
        };
        let painted = match shading.id() {
            Some(id) => Some((id.number, self.scope_use(run, id, drawn)?)),
            None => None,
        };
        if let (Some(at), Some(inner)) = (pattern, painted)
            && inner.1 > 0
            && !self.inner.contains_key(&at)
        {
            counted(job.objects, self.inner.len())?;
            self.hold(job, SHARE)?;
            let _before: Option<(u32, usize)> = self.inner.insert(at, inner);
        }
        let Some(target) = pattern.or(painted) else {
            return Ok(());
        };
        self.rename(run, (b"Pattern", Some(usize::from(stroking))), target)
    }

    /// Notes the shading pattern, or the `Pattern` dictionary holding it, `id` painted first with
    /// `intent`, as [`Self::scoped`] does, and as [`Self::elsewhere`] what it is, `picked`, and
    /// what chose it, `chooser` (8.7.2).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Malformed`] or
    /// [`ErrorCode::Unsupported`] for an object that cannot be read, [`ErrorCode::Io`],
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
    fn picked(
        &mut self,
        run: &Run<'_, '_>,
        (id, intent): (ObjectId, Intent),
        chosen: (Picked, Option<Source>),
    ) -> Result<(), PdfError> {
        if self.scopes.contains_key(&id.number) {
            return Ok(());
        }
        self.scoped(run, Some(id), intent)?;
        let painter = self
            .scopes
            .get(&id.number)
            .and_then(|first| first.0.clone());
        self.elsewhere(run.job, painter.as_ref(), chosen)
    }

    /// Places the copies the resources it names again draw: in `copies`, by the objects holding
    /// their category dictionaries, where they draw no other use there; else as named again, by
    /// those objects, of `objects` and `overlay`, with copies of the objects leading to them added
    /// to `added`, where among those.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`],
    /// [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
    pub(super) fn placing(
        &mut self,
        (objects, overlay): (Objects<'_>, &Overlay),
        (copies, added): (&mut Copies, &mut Vec<(u32, Copied)>),
    ) -> Result<(Additions, Relayed), PdfError> {
        let mut additions = Additions::new();
        let mut relayed = Relayed::new();
        // Each category dictionary read once, its keys in order, and what leads where.
        let mut order: Vec<(u32, u32, usize)> = self.renames.keys().copied().collect();
        let sorting = |at: &(u32, u32, usize)| {
            self.renames
                .get(at)
                .map(|found| (found.place, found.category, found.name.as_slice()))
        };
        order.sort_by(|one, other| sorting(one).cmp(&sorting(other)));
        let (mut last, mut dictionary) = (None, Object::Null);
        let (mut keys, mut taken): (Vec<usize>, Rc<[Vec<u8>]>) = (Vec::new(), Rc::from([]));
        let (mut led, mut sizes) = (Led::new(), BTreeMap::new());
        for key in order {
            let Some(rename) = self.renames.get_mut(&key) else {
                continue;
            };
            let listing = Some((rename.place.0, rename.place.1, rename.category));
            if last != listing {
                let read = readable(listed_by(objects, overlay, rename))?;
                (last, dictionary) = (listing, read.unwrap_or(Object::Null));
                keys = ordered(&dictionary);
                // Its keys in order, shared by those it lists.
                let pairs = data::pairs(&dictionary).map_or(&[][..], Vec::as_slice);
                let listed: Vec<Vec<u8>> = keys
                    .iter()
                    .filter_map(|at| pairs.get(*at).map(|pair| pair.0.clone()))
                    .collect();
                let bytes = listed.iter().fold(0, |all: u64, one| {
                    all.saturating_add(size(one.len())).saturating_add(24)
                });
                held(objects, (&mut self.held, self.choices), bytes)?;
                taken = Rc::from(listed);
            }
            let pairs = data::pairs(&dictionary).map_or(&[][..], Vec::as_slice);
            let key_at = |at: &usize| pairs.get(*at).map_or(&[][..], |pair| pair.0.as_slice());
            // Its other name with a dot for each key that begins with its name and a dot, held as
            // [`RENAME`] tells.
            let dots = size(dotted(&taken, &rename.name)).saturating_mul(2);
            held(objects, (&mut self.held, self.choices), dots)?;
            rename.taken = Some(Rc::clone(&taken));
            let at = (rename.place.0, rename.name.clone(), rename.targets.clone());
            let leading = if let Some(known) = led.get(&at) {
                known.clone()
            } else {
                let entry = keys
                    .get(keys.partition_point(|found| key_at(found) < rename.name.as_slice()))
                    .and_then(|found| pairs.get(*found))
                    .filter(|pair| pair.0 == rename.name)
                    .map_or(&Object::Null, |pair| &pair.1);
                let mut reached = BTreeSet::new();
                let _led: Option<bool> = readable(leads(
                    objects,
                    overlay,
                    (entry, &rename.targets),
                    &mut reached,
                ))?;
                counted(objects, led.len())?;
                let found: Vec<u32> = reached.into_iter().collect();
                held(
                    objects,
                    (&mut self.held, self.choices),
                    size(found.len()).saturating_mul(LED),
                )?;
                let _before: Option<Vec<u32>> = led.insert(at, found.clone());
                found
            };
            // Placed by the object holding it, where it draws no other use there.
            let place = rename.place.0;
            rename.targets.retain(|&(number, index)| {
                let alone = leading.is_empty()
                    && self.holding.get(&(number, place)) == Some(&narrow(index));
                if alone {
                    let held = copies.entry(place).or_default();
                    if !held.contains(&(number, index)) {
                        held.push((number, index));
                    }
                }
                !alone
            });
            if rename.targets.is_empty() {
                continue;
            }
            additions.entry(place).or_default().push(key);
            let mut targets = rename.targets.clone();
            targets.sort_unstable();
            let shared: Rc<[(u32, usize)]> = Rc::from(targets);
            for number in leading {
                if let Entry::Vacant(slot) = relayed.entry((number, Rc::clone(&shared))) {
                    let whole = sized((objects, overlay), &mut sizes, number)?;
                    held(
                        objects,
                        (&mut self.held, self.choices),
                        RELAYED.saturating_add(whole),
                    )?;
                    let _at: &mut u32 = slot.insert(narrow(added.len()));
                    added.push((number, Copied::Holder(Rc::clone(&shared))));
                }
            }
        }
        Ok((additions, relayed))
    }

    /// Notes the device spaces `drawn`, as [`ALL`] tells, drawn in by each first use being walked
    /// with the resources being walked, and the use whose default spaces for them cannot be read
    /// (8.6.5.6).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`],
    /// [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
    fn probe(&mut self, run: &Run<'_, '_>, drawn: u8) -> Result<(), PdfError> {
        let depth = self.stack.len();
        let holder = self.stack.last().map_or(0, |top| top.holder);
        // Resources a Type 3 font gives directly share the number of those around (9.6.4).
        let font = self
            .stack
            .iter()
            .rposition(|top| matches!(top.source, Source::Font(_)))
            .map_or(0, |at| at.saturating_add(1));
        let within =
            |probe: &Probe| (font..=depth).contains(&probe.depth) && probe.holder == holder;
        if drawn == 0 || !self.probing.iter().any(within) {
            return Ok(());
        }
        let failed = self.unreadable(run, drawn)? != 0;
        let job = run.job;
        for index in 0..self.probing.len() {
            let Some(probe) = self.probing.get_mut(index).filter(|probe| within(probe)) else {
                continue;
            };
            probe.drawn |= drawn;
            let (key, all) = (probe.key, probe.drawn);
            if let Some(known) = self.unread.get_mut(&key) {
                *known = all;
                continue;
            }
            if failed {
                counted(job.objects, self.unread.len())?;
                self.hold(job, SHARE)?;
                let _new: Option<u8> = self.unread.insert(key, all);
            }
        }
        Ok(())
    }

    /// Notes the content stream `id` drawn as `made`: by the object whose reference to it a copy
    /// takes, where it begins and, for a page's, where it lies; `drawable` where its default spaces
    /// can be read. Its use and whether new; none for a page's noted for that page.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past the object or decoded limit, or where its uses cannot
    /// grow.
    fn record(
        &mut self,
        job: &Job<'_>,
        (id, drawable): (ObjectId, bool),
        (holder, began, lies): (u32, Began, Option<Lies>),
    ) -> Result<Option<(usize, bool)>, PdfError> {
        let number = id.number;
        let key = lies.is_none().then(|| began.key());
        if let Some(found) = self.drawn.get(&number) {
            let Some(digest) = key else {
                if found.uses.last().is_some_and(|used| used.holder == holder) {
                    return Ok(None);
                }
                return self.used(job, id, (holder, began, lies)).map(Some);
            };
            if let Some(&at) = self.contexts.get(&(number, digest))
                && found
                    .uses
                    .get(at)
                    .is_some_and(|used| used.began.alike(&began))
            {
                return Ok(Some((at, false)));
            }
            // Where colour may not be given, drawn as the use standing for it (8.7.3.3, 9.6.4).
            if began.start.locked {
                return Ok(Some((0, false)));
            }
            // That one, drawn where colour may not be given or its default spaces unread, begins as
            // this one (8.6.5.6).
            let unread = drawable && self.unread.contains_key(&(number, 0));
            if let Some(first) = found.uses.first()
                && first.holder == holder
                && (first.began.start.locked || unread)
            {
                let old = first.began.key();
                let held = Saved::count(began.start.saved.as_ref())
                    .saturating_add(began.start.colours.count())
                    .saturating_add(BEGAN);
                self.hold(job, held)?;
                if let Some(standing) = self
                    .drawn
                    .get_mut(&number)
                    .and_then(|drawn| drawn.uses.first_mut())
                {
                    standing.began = Rc::new(began);
                }
                let _was: Option<u8> = self.unread.remove(&(number, 0));
                if self.contexts.get(&(number, old)) == Some(&0) {
                    let _old: Option<usize> = self.contexts.remove(&(number, old));
                }
                let _new: Option<usize> = self.contexts.insert((number, digest), 0);
                // What it names again is noted anew.
                let named: Vec<(u32, u32, usize)> = self
                    .renames
                    .range((number, 0, 0)..=(number, 0, usize::MAX))
                    .map(|pair| *pair.0)
                    .collect();
                for gone in named {
                    let _gone: Option<Rename> = self.renames.remove(&gone);
                }
                return Ok(Some((0, false)));
            }
        }
        let noted = self.used(job, id, (holder, began, lies))?;
        if let Some(digest) = key {
            counted(job.objects, self.contexts.len())?;
            self.hold(job, CONTEXT)?;
            let _before: Option<usize> = self.contexts.insert((number, digest), noted.0);
        }
        Ok(Some(noted))
    }

    /// Notes the resource of `category` that the operation run last in the scope walked names, else
    /// that what `slot` of [`Frame::chose`] tells named, drawing `target`, by number and use: where
    /// its category dictionary lies, and after the first use, as named again; for a page's content,
    /// its stream then written anew (7.8.3).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`],
    /// [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
    fn rename(
        &mut self,
        run: &Run<'_, '_>,
        (category, slot): (&'static [u8], Option<usize>),
        target: (u32, usize),
    ) -> Result<(), PdfError> {
        let job = run.job;
        let Some(frame) = self.stack.last() else {
            return Ok(());
        };
        let Some(caller) = frame.caller else {
            return Ok(());
        };
        let now = frame
            .naming
            .as_ref()
            .filter(|found| found.0 == category)
            .map(|found| found.1.clone());
        let later = slot.and_then(|at| frame.chose.get(at).cloned().flatten());
        let Some(naming) = now.clone().or(later) else {
            return Ok(());
        };
        // A font, at the operation showing it, as one `Tf` may draw a glyph several ways (9.6.4).
        let showing = now.is_none() && category == b"Font";
        let ordinal = if showing {
            frame.ops.saturating_sub(1) | SHOWN
        } else {
            naming.ordinal
        };
        let earlier = now.is_none() && !showing;
        let page = caller.1 == u32::MAX;
        // Of a page's content, where it lies alone.
        if page && earlier && naming.stream.is_none() {
            return Ok(());
        }
        let listed = readable(data::listed(job, &run.scope, kind(category)).map(Resolved::id))?;
        let place = match (listed, frame.source.place()) {
            (Some(Some(id)), _) => (id.number, None),
            (Some(None), Some((number, whole))) => (number, Some(whole)),
            (Some(None) | None, _) => return Ok(()),
        };
        if self.drawn.contains_key(&target.0) {
            self.holds(job, (target.0, place.0), target.1)?;
        }
        if target.1 == 0 {
            return Ok(());
        }
        let key = (caller.0, caller.1, ordinal);
        if let Some(known) = self.renames.get_mut(&key) {
            if !known.targets.iter().any(|found| found.0 == target.0) {
                known.targets.push(target);
                self.hold(job, TARGET)?;
            }
        } else {
            counted(job.objects, self.renames.len())?;
            let name = size(naming.name.len().saturating_add(DOTTED)).saturating_mul(5);
            self.hold(job, RENAME.saturating_add(name))?;
            let made = Rename {
                category,
                name: naming.name.to_vec(),
                place,
                size: run.state.text.size,
                taken: None,
                targets: vec![target],
            };
            let _before: Option<Rename> = self.renames.insert(key, made);
        }
        if page {
            match naming.stream.filter(|_| earlier) {
                Some(at) => {
                    if let Some(lies) = self.placed.get_mut(at) {
                        lies.fate = merged(lies.fate, Fate::Rewritten);
                    }
                }
                None => self.replaced = true,
            }
        }
        Ok(())
    }

    /// The states saved before the page's next content stream, which the walk holds as `saved`
    /// and runs on `run`: shared with the uses before (8.4.2).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past the object limit.
    fn saved(&mut self, run: &Run<'_, '_>, saved: &[State]) -> Result<Option<Rc<Saved>>, PdfError> {
        if Saved::depth(self.states.as_ref()) != saved.len() {
            // Saved otherwise than told: taken as the walk holds them.
            self.states = None;
            for state in saved {
                let chosen = self.origins.chosen(run, state)?;
                Saved::push(&mut self.states, chosen);
            }
        }
        Ok(self.states.clone())
    }

    /// The use of the image, shading or pattern `id` drawn, its colours in `space`, with `intent`:
    /// 0 for the first, which [`Self::scoped`] notes, else one for each other way it turns grey
    /// (8.6.5.6, 8.6.5.8).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Malformed`] or
    /// [`ErrorCode::Unsupported`] for an object that cannot be read, [`ErrorCode::Io`],
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
    fn scope_use(
        &mut self,
        run: &Run<'_, '_>,
        id: ObjectId,
        (space, intent): (&Object, Intent),
    ) -> Result<usize, PdfError> {
        let job = run.job;
        let number = id.number;
        // In a device space, without default spaces, grey whatever the intent.
        let read = readable(data::resolve(job, space))?;
        let device = read.as_ref().is_none_or(|found| {
            let value = found.value();
            matches!(*value, Object::Null)
                || matches!(
                    data::name(value),
                    Some(b"DeviceCMYK" | b"DeviceGray" | b"DeviceRGB")
                )
        });
        let source = self.source(run)?;
        let Some(&(ref was, first)) = self.scopes.get(&number) else {
            return Ok(0);
        };
        let ranked = rank(first) == rank(intent);
        let same = match (was.as_ref(), source.as_ref()) {
            (None, None) => device || ranked,
            (Some(one), Some(other)) => ranked && one.alike(other),
            (Some(_), None) | (None, Some(_)) => false,
        };
        if same {
            return Ok(0);
        }
        let digest = |given: Option<&Source>, scope: &Scope, at: Intent| {
            if device && given.is_none() {
                Ok(0)
            } else {
                depends(job, scope, at).map(|found| head(&found))
            }
        };
        let key = digest(source.as_ref(), &run.scope, intent)?;
        let before = if let Some(&known) = self.firsts.get(&number) {
            known
        } else {
            let found = match *was {
                Some(ref given) => {
                    let resources = resourced(job.objects, &job.overlay, given)?;
                    digest(Some(given), &scoped(job, &resources)?, first)?
                }
                None => digest(None, &scoped(job, &Object::Null)?, first)?,
            };
            counted(job.objects, self.firsts.len())?;
            self.hold(job, HOLDING)?;
            let _before: Option<u64> = self.firsts.insert(number, found);
            found
        };
        if before == key {
            return Ok(0);
        }
        if let Some(&known) = self.rescoped.get(&(number, key)) {
            return Ok(known);
        }
        let last = self
            .again
            .range((number, 1)..=(number, usize::MAX))
            .next_back();
        let index = last.map_or(1, |found| found.0.1.saturating_add(1));
        counted(job.objects, self.again.len())?;
        counted(job.objects, self.rescoped.len())?;
        self.hold(job, SHARE.saturating_add(SCOPE))?;
        let _again: Option<Scoping> = self.again.insert((number, index), (source, intent));
        let _before: Option<usize> = self.rescoped.insert((number, key), index);
        Ok(index)
    }

    /// Notes the object `id` drawn first: the rendering intent `intent`, and the resources being
    /// walked where they have default spaces (8.6.5.6, 8.6.5.8).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Malformed`] or
    /// [`ErrorCode::Unsupported`] for an object that cannot be read, [`ErrorCode::Io`],
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
    fn scoped(
        &mut self,
        run: &Run<'_, '_>,
        id: Option<ObjectId>,
        intent: Intent,
    ) -> Result<(), PdfError> {
        let job = run.job;
        let Some(found) = id else {
            return Ok(());
        };
        if self.scopes.contains_key(&found.number) {
            return Ok(());
        }
        counted(job.objects, self.scopes.len())?;
        self.hold(job, SCOPE)?;
        let first = (self.source(run)?, intent);
        let _before: Option<(Option<Source>, Intent)> = self.scopes.insert(found.number, first);
        Ok(())
    }

    /// The shading pattern the fill, or the stroke where `stroking`, paints with: noted with its
    /// shading where it paints, with the rendering intent the content that selected it began with
    /// unless the pattern's `ExtGState` sets one, and that `ExtGState` and its soft mask where they
    /// hold a backdrop (8.6.5.8, 8.7.4.2, 11.6.5.2).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Malformed`] or
    /// [`ErrorCode::Unsupported`] for an object that cannot be read, [`ErrorCode::Io`],
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
    fn shaded(&mut self, run: &Run<'_, '_>, stroking: bool) -> Result<(), PdfError> {
        let job = run.job;
        let paint = if stroking {
            &run.state.stroke
        } else {
            &run.state.fill
        };
        let Fill::Pattern(ref chosen) = *paint else {
            return Ok(());
        };
        let found = data::followed(job, &chosen.pattern)?;
        let kind = data::entry(job, found.value(), b"PatternType")?;
        if !matches!(*kind.value(), Object::Integer(2)) {
            return Ok(());
        }
        self.draw(run, found.id(), true)?;
        let begun = chosen
            .parent
            .as_ref()
            .map_or_else(Intent::default, |parent| parent.intent);
        let mut intent = begun;
        let own = data::entry(job, found.value(), b"ExtGState")?;
        for pair in data::pairs(own.value()).map_or(&[][..], Vec::as_slice) {
            if pair.0 == b"RI"
                && let Some(read) = kept(data::resolve(job, &pair.1))?
                && let Some(name) = data::name(read.value())
            {
                intent = state::intent(name);
            }
        }
        let shading = data::entry(job, found.value(), b"Shading")?;
        let drawn = (&found, &shading, intent);
        if found
            .id()
            .is_some_and(|id| self.scopes.contains_key(&id.number))
        {
            return self.patterned(run, drawn, stroking);
        }
        // Drawn first: of a pattern by reference, it is.
        let first = match shading.id() {
            Some(id) => !self.scopes.contains_key(&id.number),
            None => found.id().is_some(),
        };
        if first {
            self.function(job, shading.value())?;
        }
        self.draw(run, shading.id(), false)?;
        self.scoped(run, shading.id(), intent)?;
        // One given directly, under the dictionary it was chosen from, else by its name there
        // (7.8.3, 8.7.2).
        match (found.id(), self.origins.listed(chosen)) {
            (Some(id), listing) => {
                let chooser = match listing {
                    Some(Listing::Chosen(source)) => Some(source),
                    Some(Listing::Named(..) | Listing::Referred(..)) | None => None,
                };
                self.picked(run, (id, intent), (Picked::Object(id), chooser))?;
            }
            (None, Some(Listing::Referred(id, name, chooser))) => {
                self.painter(job, (id.number, true, b"Pattern", name), |_, _| Ok(None))?;
                self.draw(run, Some(id), true)?;
                self.picked(run, (id, intent), (Picked::Listed(id), Some(chooser)))?;
            }
            (None, Some(Listing::Named(name, chooser, defaults))) => {
                let Some((place, font)) = chooser.noted(job)? else {
                    self.patterned(run, drawn, stroking)?;
                    return self.backdrops(run, &own, (begun, None));
                };
                let key = (
                    place.0,
                    place.1,
                    b"Pattern".as_slice(),
                    font_named(font, &name),
                );
                let given = Some((place, font.map(<[u8]>::to_vec)));
                self.painter(job, key, |walk, _| {
                    let painter = walk.source(run)?;
                    // Painted with the defaults where chosen, greyed with those there.
                    let alike = match painter.as_ref() {
                        Some(known) => {
                            known
                                .noted(job)?
                                .map(|(at, by)| (at, by.map(<[u8]>::to_vec)))
                                == given
                        }
                        None => !defaults,
                    };
                    Ok(if alike {
                        (rank(intent) != 0).then_some((Some(chooser), intent))
                    } else {
                        let named =
                            Picked::Named(Box::new((name.clone(), chooser.clone(), intent)));
                        walk.elsewhere(job, painter.as_ref(), (named, Some(chooser)))?;
                        Some((painter, intent))
                    })
                })?;
            }
            (None, Some(Listing::Chosen(_)) | None) => {}
        }
        self.patterned(run, drawn, stroking)?;
        self.backdrops(run, &own, (begun, None))
    }

    /// The resources being walked, where they have default spaces, else none (8.6.5.6).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Malformed`] or
    /// [`ErrorCode::Unsupported`] for an object that cannot be read, [`ErrorCode::Io`],
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
    fn source(&self, run: &Run<'_, '_>) -> Result<Option<Source>, PdfError> {
        let defaults = defaulted(run.job, &run.scope, &DEFAULTS)?;
        Ok(defaults.then(|| {
            self.stack
                .last()
                .map_or(Source::None, |top| top.source.clone())
        }))
    }

    /// Counts in [`Self::named`] the references of the `ColorSpace` dictionary, given directly,
    /// of the resources `run` draws with, and notes in [`Self::categories`] those of their
    /// categories that hold resources by name, once for the object holding them (7.8.3).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`],
    /// [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
    fn tally(&mut self, run: &Run<'_, '_>) -> Result<(), PdfError> {
        let Some(top) = self.stack.last() else {
            return Ok(());
        };
        let (holder, source) = (top.holder, &top.source);
        // A glyph's own, given directly, are held by its font.
        let (font, face) = match *source {
            Source::Font(ref found) => (true, found.number()),
            Source::Is(_) | Source::None | Source::Own(_) | Source::Page(..) => (false, None),
        };
        if !font && self.tallied.contains(&holder) {
            return Ok(());
        }
        let objects = run.job.objects;
        let resources = run.scope.resources.value();
        for category in [b"ExtGState".as_slice(), b"Font", b"Pattern", b"Shading"] {
            if let Some(id) = chain_end(run.job, data::stored(resources, category))? {
                counted(objects, self.categories.len())?;
                let _noted: bool = self.categories.insert(id.number);
            }
        }
        if font {
            if let Some(number) = face.filter(|number| !self.tallied.contains(number)) {
                counted(objects, self.tallied.len())?;
                self.hold(run.job, SHARE)?;
                let _new: bool = self.tallied.insert(number);
            }
            return Ok(());
        }
        counted(objects, self.tallied.len())?;
        let _new: bool = self.tallied.insert(holder);
        let listed = data::pairs(data::stored(resources, b"ColorSpace"));
        for pair in listed.map_or(&[][..], Vec::as_slice) {
            if let Some(id) = chain_end(run.job, &pair.1)? {
                if !self.named.contains_key(&id.number) {
                    counted(objects, self.named.len())?;
                }
                let uses = self.named.entry(id.number).or_default();
                *uses = uses.saturating_add(1);
            }
        }
        Ok(())
    }

    /// Tells the save what the walk holds beside reads: [`Self::held`] and the page's places.
    fn told(&self, job: &Job<'_>) {
        if let Some(bounds) = job.objects.bounds() {
            let places = size(self.placed.capacity()).saturating_mul(PLACE);
            bounds.set_holding(
                self.held
                    .saturating_add(places)
                    .saturating_add(bounds.ends_bytes()),
            );
        }
    }

    /// Notes the operation `name` of `operands` run in the scope walked, what it names and what it
    /// chooses of the fill's and the stroke's pattern and the font; where a page's content chose,
    /// as [`Self::chosen`] tells (7.8.3, 8.4.2, 8.6.8, 9.3.1).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`],
    /// [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
    fn turn(
        &mut self,
        run: &Run<'_, '_>,
        name: &[u8],
        operands: Option<&[Object]>,
    ) -> Result<(), PdfError> {
        let job = run.job;
        // An `ExtGState` keeps the font unless it sets one (8.4.5).
        let fonted = match (
            name,
            operands.and_then(<[Object]>::first).and_then(data::name),
        ) {
            (b"gs", Some(key)) => {
                let found = readable(data::named(job, &run.scope, Category::ExtGState, key))?;
                found.flatten().is_none_or(|state| {
                    !matches!(*data::stored(state.value(), b"Font"), Object::Null)
                })
            }
            _ => false,
        };
        let Some(frame) = self.stack.last_mut() else {
            return Ok(());
        };
        let (mut more, mut less) = (0, refused(frame, run));
        let ordinal = frame.ops;
        frame.ops = ordinal.saturating_add(1);
        let category: Option<&'static [u8]> = match name {
            b"Do" => Some(b"XObject"),
            b"SCN" | b"scn" => Some(b"Pattern"),
            b"Tf" => Some(b"Font"),
            b"gs" => Some(b"ExtGState"),
            b"sh" => Some(b"Shading"),
            _ => None,
        };
        let key = if matches!(name, b"SCN" | b"scn") {
            operands.and_then(<[Object]>::last)
        } else {
            operands.and_then(<[Object]>::first)
        };
        frame.naming = category
            .zip(key.and_then(data::name))
            .map(|(found, given)| {
                let naming = Naming {
                    name: Rc::from(given),
                    ordinal,
                    stream: None,
                };
                (found, naming)
            });
        match name {
            b"q" if frame.saved.len() < job::SAVED => {
                let room = frame.saved.capacity();
                frame.saved.push(frame.chose.clone());
                more = size(frame.saved.capacity().saturating_sub(room)).saturating_mul(CHOICES);
            }
            b"Q" => {
                if let Some(found) = frame.saved.pop() {
                    less = less.saturating_add(freed(&mem::replace(&mut frame.chose, found)));
                }
            }
            _ => {}
        }
        let slot = match name {
            b"cs" | b"scn" => Some(0),
            b"CS" | b"SCN" => Some(1),
            b"Tf" => Some(2),
            b"gs" if fonted => Some(2),
            _ => None,
        };
        if let Some(at) = slot
            && let Some(chose) = frame.chose.get_mut(at)
        {
            if name == b"Tf" {
                frame.fonting = Some((run.state.text.font.clone(), chose.clone()));
            }
            less = less.saturating_add(freed(slice::from_ref(chose)));
            *chose = frame
                .naming
                .as_ref()
                .filter(|found| found.0 != b"ExtGState")
                .map(|found| found.1.clone());
            if let Some(ref found) = *chose {
                more = more.saturating_add(size(found.name.len()).saturating_add(CHOSEN));
                if run.depth == 0 {
                    self.chosen = Some(at);
                }
            }
        }
        frame.held = frame.held.saturating_add(more).saturating_sub(less);
        self.choices = self.choices.saturating_add(more).saturating_sub(less);
        if self.held.saturating_add(self.choices) > job.objects.decoded_limit() {
            return Err(job.limit());
        }
        Ok(())
    }

    /// Of the device spaces `families`, as [`ALL`] tells, those whose default spaces in the
    /// resources being walked cannot be read as the renderer reads them, probed without warning
    /// once per object holding them, or Type 3 font giving them directly, the last (8.6.5.6,
    /// 9.6.4).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`],
    /// [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
    fn unreadable(&mut self, run: &Run<'_, '_>, families: u8) -> Result<u8, PdfError> {
        let (holder, face) = self.stack.last().map_or((0, None), |top| match top.source {
            Source::Font(ref found) => (0, Some(Rc::clone(found))),
            Source::Is(_) | Source::None | Source::Own(_) | Source::Page(..) => (top.holder, None),
        });
        let known = match face {
            Some(ref found) => self
                .face
                .as_ref()
                .filter(|last| last.0.same(found))
                .map(|last| last.1),
            None => self.defaults.get(&holder).copied(),
        };
        let mut found = known.unwrap_or(0);
        let job = run.job;
        let mut spaces = Spaces::default();
        for (bit, components) in [(1, 1), (2, 3), (4, 4)] {
            if families & bit != 0 && found & bit == 0 {
                found |= bit;
                let read = colour::default_read(job, &mut spaces, &run.scope, components);
                if readable(read)?.is_none() {
                    found |= bit << 3_u32;
                }
            }
        }
        match face {
            Some(given) => self.face = Some((given, found)),
            None if holder != 0 && known != Some(found) => {
                if known.is_none() {
                    counted(job.objects, self.defaults.len())?;
                    self.hold(job, SHARE)?;
                }
                let _before: Option<u8> = self.defaults.insert(holder, found);
            }
            None => {}
        }
        Ok((found >> 3) & families)
    }

    /// Notes a new use of the content stream `id` drawn as [`Self::record`] tells: its place among
    /// the stream's, and true.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past the object or decoded limit, or where its uses cannot
    /// grow.
    fn used(
        &mut self,
        job: &Job<'_>,
        id: ObjectId,
        (holder, began, lies): (u32, Began, Option<Lies>),
    ) -> Result<(usize, bool), PdfError> {
        // It, its stream's first, and where it begins where unlike the use noted last.
        let mut held = USE;
        let shared = if let Some(last) = self.began.as_ref().filter(|last| last.alike(&began)) {
            Rc::clone(last)
        } else {
            held = held
                .saturating_add(Saved::count(began.start.saved.as_ref()))
                .saturating_add(began.start.colours.count())
                .saturating_add(BEGAN);
            let made = Rc::new(began);
            self.began = Some(Rc::clone(&made));
            made
        };
        if !self.drawn.contains_key(&id.number) {
            counted(job.objects, self.drawn.len())?;
            held = held.saturating_add(DRAWN);
        }
        let found = self.drawn.entry(id.number).or_insert_with(|| Drawn {
            first: 0,
            id,
            uses: Vec::new(),
        });
        // One alone takes no more room than it needs.
        let (index, room) = (found.uses.len(), found.uses.capacity());
        let reserved = if index == 0 {
            found.uses.try_reserve_exact(1)
        } else {
            held = held.saturating_add(AGAIN);
            found.uses.try_reserve(1)
        };
        reserved.map_err(|_error| PdfError::new(ErrorCode::LimitExceeded, OPERATION))?;
        let grown = size(found.uses.capacity().saturating_sub(room));
        found.uses.push(Use {
            began: shared,
            holder,
            lies,
        });
        self.hold(job, held.saturating_add(grown.saturating_mul(SLOT)))?;
        Ok((index, true))
    }
}

impl Visit for Walk {
    const COLOURS: bool = true;
    const GLYPHS: bool = false;
    const LIMITED: bool = true;

    fn begin(&mut self, run: &mut Run<'_, '_>) -> Result<(), PdfError> {
        self.tally(run)?;
        // As the renderer converts the colours as content it nests begins (8.6.5.6).
        retint(run)
    }

    fn contents(
        &mut self,
        run: &Run<'_, '_>,
        stream: &Resolved,
        (saved, begun): (&[State], &Begun),
    ) -> Result<(), PdfError> {
        let Some(id) = stream.id() else {
            return Ok(());
        };
        self.tally(run)?;
        if self.repeated.is_none() {
            self.list(run.job, &begun.items)?;
        }
        if self.repeated != Some(false) {
            return Ok(());
        }
        let Some(items) = self.last.as_ref().map(|found| Rc::clone(&found.0)) else {
            return Ok(());
        };
        let source = self
            .stack
            .first()
            .map_or(Source::None, |top| top.source.clone());
        let start = Start {
            colours: self.origins.chosen(run, &run.state)?,
            depth: run.depth,
            saved: self.saved(run, saved)?,
            ..Start::initial()
        };
        // Until its page is read whole, rewritten.
        let lies = Lies {
            fate: Fate::Rewritten,
            from: narrow(begun.from),
            index: narrow(begun.index),
            initial: begun.initial,
            ops: narrow(begun.ops),
            skip: begun.skip,
            through: None,
        };
        let drawn = Began {
            items: Some(items),
            source,
            start,
        };
        let made = (self.contents, drawn, Some(lies));
        let noted = self.record(run.job, (id, true), made)?.map(|found| found.0);
        if self.placed.len() <= begun.index {
            let filler = Place {
                fate: Fate::Kept,
                linked: false,
                long: Fate::Kept,
                noted: None,
            };
            self.placed.resize(begun.index.saturating_add(1), filler);
        }
        if let Some(slot) = self.placed.get_mut(begun.index) {
            slot.noted = noted.map(|index| (id.number, index));
        }
        Ok(())
    }

    fn doubt(&mut self) {}

    fn enter(
        &mut self,
        run: &Run<'_, '_>,
        (stream, resources): (&Resolved, &Resolved),
        (_matrix, starting): (Matrix, Option<Inherited>),
        via: Via,
    ) -> Result<bool, PdfError> {
        let job = run.job;
        let Some(id) = stream.id() else {
            return Ok(false);
        };
        // Content within itself the renderer does not draw.
        if run.active.iter().any(|entry| entry.0 == id) {
            return Ok(false);
        }
        let (above, inherited) = self
            .stack
            .last()
            .map_or((0, Source::None), |top| (top.holder, top.source.clone()));
        // A copy is placed by the annotation holding it, else named again (12.5.5).
        let holder = match via {
            Via::Appearance(number) | Via::Field(number) => number,
            Via::Glyph | Via::Mask | Via::Resource(_) => 0,
        };
        let colours = self.origins.chosen(run, &run.state)?;
        let own = !matches!(*resources.value(), Object::Null);
        let scope = match (own, resources.id(), via) {
            (false, _, _) => (above, inherited),
            (true, Some(found), _) => (found.number, Source::Is(found)),
            // Read again from the font where drawn.
            (true, None, Via::Glyph) => {
                let face = self.origins.face(run)?;
                (above, face.map_or(Source::None, Source::Font))
            }
            (true, None, _) => (id.number, Source::Own(id)),
        };
        let start = Start {
            colours,
            depth: run.depth.saturating_add(via.cost()),
            form: matches!(via, Via::Resource(Category::XObject)),
            glyph: matches!(via, Via::Glyph),
            locked: run.locked_color,
            ..Start::initial()
        };
        let made = Began {
            items: None,
            source: scope.1.clone(),
            start,
        };
        // DeviceGray's default where content begins with the initial colour; for a use after the
        // first, those its content draws in where the first could not draw it (8.6.5.6).
        let initial = matches!(run.state.fill_space, Selected::Initial)
            || matches!(run.state.stroke_space, Selected::Initial);
        let begins = u8::from(initial && !run.locked_color);
        let wanted = self
            .unread
            .range((id.number, 0)..=(id.number, usize::MAX))
            .fold(begins, |all, entry| all | entry.1);
        let drawable = own || self.unreadable(run, wanted)? == 0;
        let recorded = self.record(job, (id, drawable), (holder, made, None))?;
        let fresh = recorded.is_some_and(|found| found.1);
        if let Some((index, true)) = recorded
            && !own
        {
            if !drawable {
                counted(job.objects, self.unread.len())?;
                self.hold(job, SHARE)?;
                let _new: Option<u8> = self.unread.insert((id.number, index), begins);
            }
            self.probing.push(Probe {
                depth: self.stack.len().saturating_add(1),
                drawn: begins,
                holder: scope.0,
                key: (id.number, index),
            });
        }
        if let Some((index, _)) = recorded.filter(|_| holder != 0) {
            self.holds(job, (id.number, holder), index)?;
        }
        // Named again where drawn otherwise than its standing use (7.8.3).
        if let Some((index, _)) = recorded {
            let naming = match via {
                Via::Glyph => Some((b"Font".as_slice(), Some(2))),
                Via::Mask => Some((b"ExtGState".as_slice(), None)),
                Via::Resource(Category::Pattern) => Some((b"Pattern".as_slice(), None)),
                Via::Resource(_) => Some((b"XObject".as_slice(), None)),
                Via::Appearance(_) | Via::Field(_) => None,
            };
            if let Some(found) = naming {
                self.rename(run, found, (id.number, index))?;
            }
        }
        // Walked again where colour may be given, for what it draws only; each time where begun in
        // a font given directly it was not told of.
        let open = !run.locked_color
            && starting.map_or(Ok(true), |begun| {
                self.free.insert(job.objects, (id.number, begun), None)
            })?;
        let walked = fresh || open;
        if walked {
            self.stack.push(Frame {
                caller: recorded.map(|found| (id.number, narrow(found.0))),
                chose: [None, None, None],
                fonting: None,
                held: 0,
                holder: scope.0,
                naming: None,
                ops: 0,
                saved: Vec::new(),
                source: scope.1,
            });
        }
        Ok(walked)
    }

    fn image(
        &mut self,
        run: &Run<'_, '_>,
        found: &Resolved,
        stencil: bool,
    ) -> Result<(), PdfError> {
        // In its space, but a stencil mask (8.6.5.6).
        if !stencil && !self.probing.is_empty() {
            let space = data::entry(run.job, found.value(), b"ColorSpace");
            let drawn = space.map_or(ALL, |read| family(data::name(read.value())));
            self.probe(run, drawn)?;
        }
        self.draw(run, found.id(), false)?;
        self.scoped(run, found.id(), run.state.intent)?;
        if let Some(id) = found.id() {
            let space = if stencil {
                Object::Null
            } else {
                data::entry(run.job, found.value(), b"ColorSpace")?
                    .value()
                    .clone()
            };
            let index = self.scope_use(run, id, (&space, run.state.intent))?;
            self.rename(run, (b"XObject", None), (id.number, index))?;
        }
        // A stencil mask paints with the fill (8.9.6.2).
        if stencil {
            self.shaded(run, false)?;
        }
        // Its soft mask's matte is in its space (11.6.5.3).
        if let Some(id) = found.id()
            && let Some(read) = readable(data::entry(run.job, found.value(), b"SMask"))?
            && let Some(mask) = read.id()
            && !self.parents.contains_key(&mask.number)
        {
            counted(run.job.objects, self.parents.len())?;
            let _before: Option<ObjectId> = self.parents.insert(mask.number, id);
        }
        Ok(())
    }

    fn inline(&mut self, run: &Run<'_, '_>, name: &[u8]) -> Result<(), PdfError> {
        self.lists(run, (Category::ColorSpace, b"ColorSpace"), name)
    }

    fn keys(&mut self) -> &mut Keys {
        &mut self.keys
    }

    fn leave(&mut self) {
        if let Some(left) = self.stack.pop() {
            self.choices = self.choices.saturating_sub(left.held);
        }
        let depth = self.stack.len();
        while self.probing.last().is_some_and(|probe| probe.depth > depth) {
            let _done: Option<Probe> = self.probing.pop();
        }
    }

    fn operator(
        &mut self,
        run: &mut Run<'_, '_>,
        name: &[u8],
        operands: Option<&[Object]>,
    ) -> Result<(), PdfError> {
        let message = "an operator or its objects are malformed";
        // Before it runs, which may fail there; a shading pattern paints in its shading's space
        // (8.6.5.6, 8.7.4.3).
        let [fills, strokes] = painting(name, &run.state);
        let patterned = (fills && matches!(run.state.fill, Fill::Pattern(_)))
            || (strokes && matches!(run.state.stroke, Fill::Pattern(_)));
        let drawn = touched(name, operands, &run.state, run.locked_color);
        self.probe(run, if patterned { ALL } else { drawn })?;
        self.turn(run, name, operands)?;
        let source = self
            .stack
            .last()
            .map_or(Source::None, |top| top.source.clone());
        self.origins.settle(run, &source, (name, operands))?;
        if run.depth == 0 && self.opening.is_none() {
            // As the renderer converts the colours as content begins (8.6.5.6).
            let set = run
                .job
                .tolerate(content::opening(run), "8.6.5.6", message)?;
            self.opening = Some(set.flatten().is_some());
        }
        // As the walk saves and restores states in the page's content (8.4.2).
        if run.depth == 0 {
            match name {
                b"q" if Saved::depth(self.states.as_ref()) < job::SAVED => {
                    let chosen = self.origins.chosen(run, &run.state)?;
                    Saved::push(&mut self.states, chosen);
                }
                b"Q" => drop(Saved::pop(&mut self.states)),
                _ => {}
            }
        }
        let replaced = match operands {
            Some(given) if content::side(name).is_some() => {
                self.origins.colour(run, (name, given), &source)
            }
            // The walk meets what is malformed as it runs it, and sets a graphics state's
            // parameters in turn (8.4.5).
            Some(given) if matches!(name, b"gs" | b"ri") => {
                let before = Colours::of(&run.state);
                let set = run
                    .job
                    .tolerate(content::intent(run, name, given), "7.8.2", message);
                before.onto(&mut run.state);
                set.map(|found| {
                    let (text, _before) = found?;
                    text
                })
            }
            Some(given) if name == b"Do" && run.depth == 0 => {
                let room = Saved::depth(self.states.as_ref()) < job::SAVED;
                run.job
                    .tolerate(content::form(run, (given, given), room), "7.8.2", message)
                    .map(Option::flatten)
            }
            Some(given) if matches!(name, b"'" | b"\"" | b"Tj" | b"TJ") && run.depth == 0 => {
                let found = content::shown(run, &mut self.glyphs, name, given);
                run.job
                    .tolerate(found, "9.6.4", message)
                    .map(|set| set.flatten().map(|pair| pair.concat()))
            }
            Some(_) | None => Ok(None),
        };
        if run.depth == 0 {
            self.replaced = matches!(replaced, Ok(Some(_)));
            self.inline = name == b"BI";
        }
        let _replaced: Option<Vec<u8>> = replaced?;
        // The colour space and font resources drawn by name (7.8.3).
        match (
            name,
            operands.and_then(<[Object]>::first).and_then(data::name),
        ) {
            (b"cs" | b"CS", Some(found))
                if !matches!(
                    found,
                    b"DeviceCMYK" | b"DeviceGray" | b"DeviceRGB" | b"Pattern"
                ) =>
            {
                self.lists(run, (Category::ColorSpace, b"ColorSpace"), found)?;
            }
            (b"Tf", Some(found)) => self.lists(run, (Category::Font, b"Font"), found)?,
            _ => {}
        }
        let key = operands.and_then(|given| given.last()).and_then(data::name);
        match (name, key) {
            (b"gs", Some(found)) => self.masked(run, found)?,
            (b"sh", Some(found)) => self.noted(run, found)?,
            _ => {}
        }
        let [filling, stroking] = painting(name, &run.state);
        if filling {
            self.shaded(run, false)?;
        }
        if stroking {
            self.shaded(run, true)?;
        }
        Ok(())
    }

    fn page(
        &mut self,
        job: &Job<'_>,
        (id, page): (ObjectId, &Object),
        inherited: &Rc<Inheritance>,
    ) -> Result<(), PdfError> {
        let (objects, overlay) = (job.objects, &*job.overlay);
        self.pages = self.pages.saturating_add(1);
        // What its walk takes beside its own work, as following references, comes from a pool of
        // a render's work per page walked.
        if let Some(bounds) = objects.bounds() {
            let left = bounds.pooled.get().unwrap_or_default();
            bounds.pooled.set(Some(left.saturating_add(work(objects))));
        }
        (self.inline, self.replaced, self.repeated) = (false, false, None);
        (self.open, self.opening, self.wide) = (0, None, false);
        // What the pages before set is let go.
        self.origins = Origins::default();
        self.placed.clear();
        self.contents = id.number;
        if let Some(found) = chain_end(job, data::stored(page, b"Contents"))?
            && is_array((objects, overlay), found)?
        {
            counted(objects, self.arrays.len())?;
            let _before: Option<ObjectId> = self.arrays.insert(id.number, found);
        }
        counted(objects, self.spans.len())?;
        // Its thumbnail turns grey as an image (12.3.4).
        if let Some(found) = chain_end(job, data::stored(page, b"Thumb"))? {
            counted(objects, self.thumbs.len())?;
            let _new: bool = self.thumbs.insert(found.number);
        }
        // The innermost object holding the resources it inherits (7.7.3.4).
        let shared = self.inherit(job, inherited)?;
        self.stack = vec![Frame {
            caller: Some((id.number, u32::MAX)),
            chose: [None, None, None],
            fonting: None,
            held: 0,
            holder: shared.holder,
            naming: None,
            ops: 0,
            saved: Vec::new(),
            source: Source::Page(id, shared),
        }];
        self.chosen = None;
        self.choices = 0;
        self.probing.clear();
        self.states = None;
        Ok(())
    }

    fn shown(
        &mut self,
        _job: &Job<'_>,
        _font: &Font,
        _code: Option<&Code>,
    ) -> Result<(), PdfError> {
        Ok(())
    }

    fn spanned(&mut self, spanned: Option<Spanned>) {
        let (replaced, inline) = (mem::take(&mut self.replaced), mem::take(&mut self.inline));
        let Some(found) = spanned else {
            // Long operations, and the streams they lie in, are rewritten only where one of those
            // streams is for another reason.
            for linked in self.placed.chunk_by_mut(|_before, place| place.linked) {
                if linked.iter().any(|place| place.fate != Fate::Kept) {
                    for place in linked {
                        place.fate = merged(place.fate, place.long);
                    }
                }
            }
            // Read whole: what turning it grey makes of each stream is known.
            for place in self.placed.drain(..) {
                if let Some((number, index)) = place.noted
                    && let Some(lies) = self
                        .drawn
                        .get_mut(&number)
                        .and_then(|drawn| drawn.uses.get_mut(index))
                        .and_then(|used| used.lies.as_mut())
                {
                    lies.fate = place.fate;
                }
            }
            return;
        };
        // Where what the operation chose lies (7.8.2).
        if let Some(slot) = self.chosen.take()
            && let Some(&mut Some(ref mut naming)) = self
                .stack
                .first_mut()
                .and_then(|top| top.chose.get_mut(slot))
        {
            naming.stream = (found.first == found.last).then_some(found.first);
        }
        // Read for each stream before the one it ends in, and that one where it ends there: the
        // operations up to it; past an inline image all, as its end is found looking ahead (8.9.7).
        let wide = mem::take(&mut self.wide) || inline;
        let ended = found.last.saturating_add(usize::from(!found.rest));
        for at in self.open..ended {
            if let Some((number, index)) = self.placed.get(at).and_then(|place| place.noted)
                && let Some(lies) = self
                    .drawn
                    .get_mut(&number)
                    .and_then(|drawn| drawn.uses.get_mut(index))
                    .and_then(|used| used.lies.as_mut())
            {
                lies.through = (!wide).then_some(narrow(found.last));
            }
        }
        self.open = self.open.max(ended);
        self.wide = wide && self.open <= found.last;
        // The colours content begins with are set where the first operation run begins.
        if found.ran
            && self.opening.replace(false) == Some(true)
            && let Some(slot) = self.placed.get_mut(found.first)
        {
            slot.fate = Fate::Rewritten;
        }
        // An inline image across streams stays as it is.
        let across = inline && found.first != found.last;
        if across && let Some(top) = self.stack.first() {
            let _new: bool = self.spans.insert(top.holder);
        }
        let now = replaced || (inline && !across);
        if !(now || found.long) {
            return;
        }
        for at in found.first..=found.last {
            // The replacement is written where the operation begins; the rest of it goes.
            let fate = if at == found.first || (at == found.last && found.rest) {
                Fate::Rewritten
            } else {
                Fate::Emptied
            };
            if let Some(slot) = self.placed.get_mut(at) {
                if now {
                    slot.fate = merged(slot.fate, fate);
                } else {
                    slot.long = merged(slot.long, fate);
                    slot.linked |= at > found.first;
                }
            }
        }
    }

    fn stopped(&self) -> bool {
        false
    }
}

/// The bytes of the names `chose` holds alone, as [`Frame::held`] counts them.
fn freed(chose: &[Option<Naming>]) -> u64 {
    chose
        .iter()
        .flatten()
        .filter(|found| Rc::strong_count(&found.name) == 1)
        .fold(0, |bytes, found| {
            bytes
                .saturating_add(size(found.name.len()))
                .saturating_add(CHOSEN)
        })
}

/// Whether object `id` of `objects` and `overlay` is an array, read without its items (7.3.6).
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Malformed`] or
/// [`ErrorCode::Unsupported`] for an object that cannot be read, [`ErrorCode::Io`],
/// [`ErrorCode::BudgetExceeded`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
fn is_array((objects, overlay): (Objects<'_>, &Overlay), id: ObjectId) -> Result<bool, PdfError> {
    Ok(match overlay.get(objects, id.number)? {
        Some((generation, object)) => {
            generation == id.generation && matches!(object, Object::Array(_))
        }
        None => matches!(objects.resolve(id)?, Value::Array(_)),
    })
}

/// The category dictionary of `rename` in `objects` and `overlay`, where its place tells (7.8.3).
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Malformed`] or
/// [`ErrorCode::Unsupported`] for an object that cannot be read, [`ErrorCode::Io`],
/// [`ErrorCode::BudgetExceeded`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
fn listed_by(objects: Objects<'_>, overlay: &Overlay, rename: &Rename) -> Result<Object, PdfError> {
    let (number, whole) = rename.place;
    let Some(generation) = overlay.generation(objects, number)? else {
        return Ok(Object::Null);
    };
    let held = overlay.resolve(objects, ObjectId { generation, number })?;
    match whole {
        None => Ok(held),
        Some(true) => overlay.entry(objects, &held, rename.category),
        Some(false) => {
            let resources = overlay.entry(objects, &held, b"Resources")?;
            overlay.entry(objects, &resources, rename.category)
        }
    }
}

/// What a page's content stream becomes, `earlier` so far, when an operation in it makes it
/// `fate`: rewritten over emptied over kept (7.8.2).
const fn merged(earlier: Fate, fate: Fate) -> Fate {
    if matches!(fate, Fate::Rewritten) || matches!(earlier, Fate::Kept) {
        fate
    } else {
        earlier
    }
}

/// Of `frame`, where the operation run last on `run` is a `Tf` the renderer refused, what chose the
/// font made what chose the font before, as it is kept (9.3.1): the bytes of names given up.
fn refused(frame: &mut Frame, run: &Run<'_, '_>) -> u64 {
    let (Some((before, chose)), Some(slot)) = (frame.fonting.take(), frame.chose.get_mut(2)) else {
        return 0;
    };
    let kept = match (before.as_ref(), run.state.text.font.as_ref()) {
        (Some(one), Some(other)) => Rc::ptr_eq(one, other),
        (one, other) => one.is_none() && other.is_none(),
    };
    let gone = if kept {
        mem::replace(slot, chose)
    } else {
        chose
    };
    freed(slice::from_ref(&gone))
}

/// The device spaces, as [`ALL`] tells, whose default spaces the renderer may read running the
/// operator `name` of `operands` in `state`, colour `locked` or not (8.6.5.6, 8.6.8).
fn touched(name: &[u8], operands: Option<&[Object]>, state: &State, locked: bool) -> u8 {
    let initial = |selected: &Selected| u8::from(matches!(*selected, Selected::Initial));
    match name {
        b"BI" | b"sh" => ALL,
        _ if locked => 0,
        b"g" | b"G" => 1,
        b"rg" | b"RG" => 2,
        b"k" | b"K" => 4,
        b"cs" | b"CS" => match operands.and_then(<[Object]>::first).and_then(data::name) {
            Some(b"Pattern") => 0,
            other => family(other),
        },
        b"sc" | b"scn" => initial(&state.fill_space),
        b"SC" | b"SCN" => initial(&state.stroke_space),
        // The colours converted again (8.6.5.8).
        b"gs" | b"ri" => initial(&state.fill_space) | initial(&state.stroke_space),
        _ => 0,
    }
}
