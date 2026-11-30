//! Colour turned grey as it is written: content, images, shadings and the spaces that name them,
//! each colour as the renderer shows it with the resources that draw it, weighed; content drawn
//! otherwise elsewhere is copied there (ISO 32000-2:2020, 8.6, 10.4.2.2).

mod content;
mod mesh;
mod picture;
mod shade;

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::rc::Rc;
use alloc::sync::Arc;
use core::cell::RefCell;
use core::{mem, slice};

use crate::annotations::same;
use crate::crypto::sha2::sha256;
use crate::objects::ObjectId;
use crate::overlay::{Data, Dictionary, Object, Overlay};
use crate::progress::Progress;
use crate::pull::fill;
use crate::render::colour::{self, Intent, Space, Spaces};
use crate::render::data::{self, Category, Resolved, Scope};
use crate::render::fixed::{self, Fixed};
use crate::render::geometry::{Area, Matrix};
use crate::render::interpret::state::{self, Fill, State};
use crate::render::interpret::{Caches, Run, mask, retint};
use crate::render::job::{self, Job};
use crate::render::optimize::gray::content::{Colours, Context, Fate, Glyphs, Saved, Start};
use crate::render::optimize::gray::shade::Written;
use crate::render::optimize::walk::{
    self, Begun, Inherited, Keys, Memo, Spanned, Via, Visit, painting,
};
use crate::render::optimize::{counted, kept};
use crate::render::shading;
use crate::render::surface::Surface;
use crate::render::text::Font;
use crate::render::text::font::Code;
use crate::store::{Bounds, Objects, Store};
use crate::stream::as_stored;
use crate::syntax::Value;
use crate::writer::{ADDED, Body, CHUNK, OPERATION, Rewrite, digits, size};
use crate::{ErrorCode, PdfError};

/// The default colour spaces that may stand for what stays in colour (8.6.5.6).
const COLOURED: [&[u8]; 2] = [b"DefaultCMYK", b"DefaultRGB"];

/// The default colour spaces, which grey content no longer needs (8.6.5.6).
const DEFAULTS: [&[u8]; 3] = [b"DefaultCMYK", b"DefaultGray", b"DefaultRGB"];

/// The one default colour space that stands for `DeviceGray` (8.6.5.6).
pub(super) const GRAY: [&[u8]; 1] = [b"DefaultGray"];

/// What an object written once adds beside its number and text: ` 0 obj`, `endobj`, the white
/// space about them and its cross-reference entry (7.3.10, 7.5.4).
const ONCE: u64 = 35;

/// What a reference adds beside its number: ` 0 R` (7.3.10).
const REFERENCE: u64 = 4;

/// The bytes a place is charged: the 64-bit size.
const PLACE: u64 = 32;

/// The bytes a saved state is charged: the 64-bit size.
const STATE: u64 = 104;

/// What spaces turn to, by number and the digest of where drawn.
type Turns = BTreeMap<(u32, [u8; 32]), Option<Object>>;

/// What resources keep of their named colour spaces, which grey content no longer needs.
#[derive(Clone, Copy)]
enum Kept {
    /// Their default spaces but `DefaultGray`, for what stays in colour (8.6.5.6).
    Defaults,
    /// Each but `DefaultGray` and pattern spaces, which content selects by name, for an inline
    /// image across content streams (7.8.2, 8.7.3.3, 8.9.7).
    Named,
    /// None.
    Nothing,
}

/// What a dictionary is to colour: which of its entries turn grey; others, as of `SeparationInfo`
/// or private data, stay (14.5, 14.11.4).
#[derive(Clone, Copy)]
enum Role {
    /// A transparency group's attributes: its space (11.6.6).
    Group,
    /// What holds resources or a group: a page or page tree node, a form, a tiling pattern, a
    /// Type 3 font, the interactive form or the catalog (7.7.2, 7.7.3.4, 8.10, 9.6.4, 12.7.3).
    Holder,
    /// Resources of a category, by name: each as its entries say (7.8.3).
    Listed,
    /// A soft mask: its backdrop (11.6.5.2).
    Mask,
    /// As its entries say: none of the others where they say none.
    Own,
    /// A shading pattern: its shading and graphics state (8.7.4.2).
    Pattern,
    /// Resources: their named spaces and the categories holding colour (7.8.3).
    Resources,
    /// A shading (8.7.4.3).
    Shading,
    /// Graphics state parameters: their soft mask (8.4.5).
    State,
}

/// What a shading's `Background` turns to (8.7.4.3).
pub(super) enum Behind {
    /// Nothing: it has none.
    Absent,
    /// This grey.
    Grey(Object),
    /// Nothing: the renderer refuses it, or it cannot be read, and the shading stays.
    Refused,
}

/// How a content stream is drawn.
struct Drawn {
    /// Where the copy of its second use is among the copies made.
    first: u32,
    /// Its id.
    id: ObjectId,
    /// Each way: the first, then one for each other object whose reference to it a copy takes.
    uses: Vec<Use>,
}

/// How colour turns grey.
pub(crate) struct Gray {
    /// The copies it may make, the writer's old numbers past the source's on: of each content
    /// stream, by number, its uses after the first.
    added: Vec<(u32, usize)>,
    /// Per content stream and digest, the use whose copy stands for those it becomes alike at.
    alike: RefCell<BTreeMap<(u32, [u8; 32]), usize>>,
    /// Pages by number whose `Contents` refers to an array, which another page may share: that
    /// array (7.7.3.3).
    arrays: BTreeMap<u32, ObjectId>,
    /// [`Self::colourful`] of each object by number, once known.
    colourful: RefCell<BTreeMap<u32, bool>>,
    /// Per object holding a reference to content drawn otherwise there than at its first use:
    /// that content's number and the use.
    copies: BTreeMap<u32, Vec<(u32, usize)>>,
    /// The digests of what content becomes at a use, by number and use, once known.
    digests: RefCell<BTreeMap<(u32, usize), [u8; 32]>>,
    /// Content streams by number.
    drawn: BTreeMap<u32, Drawn>,
    /// Of each `XObject`, `Shading` or `Pattern` dictionary by number, and whether of patterns,
    /// whether [`Self::colourful`] holds of one it lists, once known where alike wherever drawn.
    listed: RefCell<BTreeMap<(u32, bool), bool>>,
    /// The images whose colours a soft mask's `Matte` is in, by number (11.6.5.3).
    matted: BTreeSet<u32>,
    /// How often the resources walked name each object as a colour space, by its number (7.8.3).
    named: BTreeMap<u32, u32>,
    /// The changes.
    overlay: Arc<Overlay>,
    /// The image first drawn with each soft mask, by the mask's number (11.6.5.3).
    parents: BTreeMap<u32, ObjectId>,
    /// The JPEG quality asked.
    quality: Option<u8>,
    /// Of each image [`Self::matted`] holds, by number, whether its samples are coded again grey,
    /// once known as it or such a soft mask is written, whichever is first (11.6.5.3).
    recoded: RefCell<BTreeMap<u32, bool>>,
    /// Images, shadings and patterns by number: where the resources that first draw them are,
    /// where those have default spaces, else none (8.6.5.6), and the rendering intent then
    /// (8.6.5.8).
    scopes: BTreeMap<u32, (Option<Source>, Intent)>,
    /// What each space or `ColorSpace` dictionary a reference stands for turns to, by its number
    /// and the digest of where drawn, once known.
    spaces: RefCell<Turns>,
    /// The objects holding the resources of pages that draw an inline image across their content
    /// streams, which stays as it is (7.8.2, 8.9.7).
    spans: BTreeSet<u32>,
    /// The document.
    store: Arc<Store>,
    /// Pages' thumbnails by number: images without `Subtype` (12.3.4).
    thumbs: BTreeSet<u32>,
    /// The objects turning grey adds, numbered past the copies.
    written: Written,
}

/// Where resources turn grey: in the object `old` that `run` writes.
#[derive(Clone, Copy)]
struct Holder<'hold, 'run> {
    /// How colour turns grey.
    gray: &'hold Gray,
    /// The object.
    old: u32,
    /// What is written.
    run: &'hold Rewrite<'run>,
}

/// One of a page's content streams, as turning the page grey finds it (7.8.2).
#[derive(Clone, Copy)]
struct Place {
    /// What turning the page grey makes of it so far.
    fate: Fate,
    /// A long operation lies in it and the one before.
    linked: bool,
    /// What the long operations in it make of it, where written anew.
    long: Fate,
    /// Its use noted.
    noted: Option<(u32, usize)>,
}

/// Where resources are.
#[derive(Clone)]
enum Source {
    /// These, given directly.
    Held(Rc<Object>),
    /// The object is them.
    Is(ObjectId),
    /// None.
    None,
    /// The object's own `Resources`.
    Own(ObjectId),
    /// Those the page inherits (7.7.3.4).
    Page(ObjectId),
}

/// One way a content stream is drawn.
struct Use {
    /// The object whose reference to it a copy takes where it is drawn otherwise than first; 0:
    /// none.
    holder: u32,
    /// Where its resources are.
    source: Source,
    /// The state it begins with.
    start: Start,
}

/// The content walked, and how each stream is drawn.
#[derive(Default)]
struct Walk {
    /// What [`Gray::arrays`] holds.
    arrays: BTreeMap<u32, ObjectId>,
    /// The page, holding its content streams' uses.
    contents: u32,
    /// Content streams by number.
    drawn: BTreeMap<u32, Drawn>,
    /// Content streams walked where colour may be given, by number, and the Type 3 font and the
    /// patterns they begin in (8.7.3.3, 8.7.4.2, 9.6.4).
    free: Memo,
    /// What was read of each Type 3 glyph.
    glyphs: Glyphs,
    /// The bytes the saved states of the uses and the pages' lists of content streams take.
    held: u64,
    /// The page's operation run last is an inline image.
    inline: bool,
    /// The patterns and fonts given directly.
    keys: Keys,
    /// The page's list of content streams is counted in [`Self::held`].
    listed: bool,
    /// The `ExtGState` resources noted, by number.
    masks: BTreeSet<u32>,
    /// What [`Gray::named`] holds.
    named: BTreeMap<u32, u32>,
    /// Until the page's first operation runs, none; then whether where it begins is yet to be
    /// rewritten for the colours content begins with (8.6.5.6).
    opening: Option<bool>,
    /// What [`Gray::parents`] holds.
    parents: BTreeMap<u32, ObjectId>,
    /// The page's content streams, in turn.
    placed: Vec<Place>,
    /// The page's operation run last is a colour operator replaced.
    replaced: bool,
    /// What [`Gray::scopes`] holds.
    scopes: BTreeMap<u32, (Option<Source>, Intent)>,
    /// What [`Gray::spans`] holds.
    spans: BTreeSet<u32>,
    /// The holder and source of each scope walked, the innermost last.
    stack: Vec<(u32, Source)>,
    /// The states the page's content saves.
    states: Option<Rc<Saved>>,
    /// The objects holding resources counted in [`Self::named`].
    tallied: BTreeSet<u32>,
    /// What [`Gray::thumbs`] holds.
    thumbs: BTreeSet<u32>,
    /// Content streams by number and the holder of each use.
    used: BTreeSet<(u32, u32)>,
}

impl Gray {
    /// The use whose copy stands for content stream `number`'s use `index` of `objects`: the
    /// first asked of those it becomes alike at; none where it becomes as at its first use or
    /// cannot be read. `progress` may cancel.
    fn alike(
        &self,
        (objects, progress): (Objects<'_>, Option<&dyn Progress>),
        (number, index): (u32, usize),
    ) -> Result<Option<usize>, PdfError> {
        let digest = self.digest((objects, progress), (number, index))?;
        if digest == [0; 32] || digest == self.digest((objects, progress), (number, 0))? {
            return Ok(None);
        }
        Ok(Some(
            *self
                .alike
                .borrow_mut()
                .entry((number, digest))
                .or_insert(index),
        ))
    }

    /// Whether the name `turned`, what the space `id` turns to, written once and referred to
    /// wherever the resources walked name `id`, is no larger than given in each (7.3.10).
    fn alone(&self, run: &Rewrite<'_>, id: ObjectId, turned: &Object) -> bool {
        let mut text = String::new();
        turned.clone().syntax(&mut text);
        let given = size(text.len());
        let uses = u64::from(
            self.named
                .get(&id.number)
                .copied()
                .unwrap_or_default()
                .max(1),
        );
        // At most the number it is written with.
        let last = self.made(run).map_or(u64::MAX, |first| {
            u64::from(first).saturating_add(size(self.written.count()))
        });
        let number = digits(last);
        let once = number.saturating_add(given).saturating_add(ONCE);
        let referred = uses.saturating_mul(number.saturating_add(REFERENCE));
        once.saturating_add(referred) <= uses.saturating_mul(given)
    }

    /// Stream `olds`, the one written then those merged into it, `entries` and `data`, grey; an
    /// image resized `to` where given; none: as it is.
    pub(crate) fn change<'run>(
        &self,
        run: &Rewrite<'run>,
        olds: &[u32],
        (entries, data): (&Dictionary, &Data),
        to: Option<[u32; 2]>,
    ) -> Result<Option<(Dictionary, Body<'run>)>, PdfError> {
        let objects = run.objects;
        let first = olds.first().copied().unwrap_or_default();
        if let Some(&found) = self.copied(run, first) {
            return self.copy(run, found, (entries, data)).map(Some);
        }
        if self.pictured(objects, olds, entries)? {
            return self.picture(run, olds, (entries, data), to);
        }
        let (resources, intent) = self.scope(objects, olds)?;
        let shaded = entries.iter().any(|pair| pair.0 == b"ShadingType");
        let mut changed = if coloured(entries) {
            walk::within(objects, &self.overlay, run.progress, |job| {
                let mut spaces = Spaces::default();
                let drawn = (&mut spaces, &resources, intent);
                if shaded {
                    return shade::shading(job, drawn, entries);
                }
                let Some(role) = inferred(job, entries)? else {
                    return Ok(None);
                };
                let backdrop = readable(lit(job, (&resources, intent), entries))?.flatten();
                let holder = Holder {
                    gray: self,
                    old: first,
                    run,
                };
                recoloured(job, drawn, (entries, backdrop), (role, holder))
            })?
        } else {
            None
        };
        if let (Some(found), Some(from)) = (changed.as_mut(), self.made(run)) {
            self.written.shared(run, from, found);
        }
        if shaded {
            return changed.map_or_else(
                || mesh::change(run, &self.overlay, (&resources, intent, entries), data),
                |made| Ok(Some((made, Body::Kept(data.clone())))),
            );
        }
        let made = match self.context(objects, (first, 0), entries)? {
            Some(context) => {
                content::change(run, &self.overlay, (entries, changed), data, context)?
            }
            None => changed.map(|found| (found, Body::Kept(data.clone()))),
        };
        if !self.copies.contains_key(&first) {
            return Ok(made);
        }
        // References to copies of what it draws otherwise than where first drawn.
        let mut held = Object::Dictionary(made.as_ref().map_or(entries, |found| &found.0).clone());
        if !self.placed(run, first, &mut held)? {
            return Ok(made);
        }
        let Object::Dictionary(found) = held else {
            return Ok(made);
        };
        Ok(Some((
            found,
            made.map_or_else(|| Body::Kept(data.clone()), |pair| pair.1),
        )))
    }

    /// Whether object `id` of `run` stays as it is in colour that a default space other than
    /// `DefaultGray` may stand for, and is painted: an image, a shading, or where `patterned` a
    /// shading pattern's (8.6.5.6, 8.7.4.2).
    fn colourful(
        &self,
        run: &Rewrite<'_>,
        id: ObjectId,
        patterned: bool,
    ) -> Result<bool, PdfError> {
        if let Some(&known) = self.colourful.borrow().get(&id.number) {
            return Ok(known);
        }
        let objects = run.objects;
        let found = readable(self.overlay.resolve(objects, id))?.unwrap_or(Object::Null);
        let (resources, intent) = self.scope(objects, &[id.number])?;
        let shading = data::stored(&found, b"Shading");
        let pattern =
            patterned && matches!(*data::stored(&found, b"PatternType"), Object::Integer(2));
        let image = data::name(data::stored(&found, b"Subtype")) == Some(b"Image");
        let colourful = if let (true, &Object::Reference(inner)) = (pattern, shading) {
            self.colourful(run, inner, false)?
        } else if let Object::Stream(ref entries, ref data) = found
            && image
            && !pattern
        {
            // Of a soft mask, the matte alone turns grey (11.6.5.3).
            !self.parents.contains_key(&id.number)
                && picture::colourful(run, &self.overlay, (&resources, intent, entries), data)?
        } else {
            let given = if pattern { shading } else { &found };
            let stays = walk::within(objects, &self.overlay, run.progress, |job| {
                unshaded(job, (&resources, intent), given)
            });
            readable(stays)? != Some(false)
        };
        counted(objects, self.colourful.borrow().len())?;
        let _before: Option<bool> = self.colourful.borrow_mut().insert(id.number, colourful);
        Ok(colourful)
    }

    /// How content stream `number` of `entries` is drawn at its use `index`; for one not walked,
    /// a form's or a pattern's, with its own resources; none for a stream that is no content.
    fn context(
        &self,
        objects: Objects<'_>,
        (number, index): (u32, usize),
        entries: &Dictionary,
    ) -> Result<Option<Context>, PdfError> {
        if let Some(used) = self
            .drawn
            .get(&number)
            .and_then(|found| found.uses.get(index))
        {
            let holder = match used.source {
                Source::Is(id) | Source::Own(id) => id.number,
                Source::Page(id) => readable(
                    walk::opened(objects, &self.overlay, id, &walk::NODE)
                        .and_then(|page| walk::resources(objects, &self.overlay, (id, &page))),
                )?
                .map_or(0, |found| found.1),
                Source::Held(_) | Source::None => 0,
            };
            return Ok(Some(Context {
                named: self.naming(holder),
                quality: self.quality,
                resources: self.resources(objects, &used.source)?,
                start: used.start.clone(),
            }));
        }
        let read = (objects, &*self.overlay);
        if readable(drawn(read, entries))? != Some(true) {
            return Ok(None);
        }
        let found = entries.iter().find(|pair| pair.0 == b"Resources");
        // An uncoloured pattern's cell gives no colour (8.7.3.3).
        let locked = readable(listed(read, entries, b"PaintType"))?
            .is_some_and(|value| matches!(value, Object::Integer(2)));
        let holder = match found.map(|pair| &pair.1) {
            Some(&Object::Reference(id)) => id.number,
            Some(_) => number,
            None => 0,
        };
        Ok(Some(Context {
            named: self.naming(holder),
            quality: self.quality,
            resources: found.map_or(Object::Null, |pair| pair.1.clone()),
            start: Start {
                locked,
                ..Start::initial()
            },
        }))
    }

    /// The content stream and use a copy that is object `old` of `run` is of; none for another.
    fn copied(&self, run: &Rewrite<'_>, old: u32) -> Option<&(u32, usize)> {
        let at = old.checked_sub(run.past())?;
        self.added.get(usize::try_from(at).ok()?)
    }

    /// Content stream `number`, `entries` and `data`, as drawn at its use `index`: its copy,
    /// referring to copies of what it draws otherwise.
    fn copy<'run>(
        &self,
        run: &Rewrite<'run>,
        (number, index): (u32, usize),
        (entries, data): (&Dictionary, &Data),
    ) -> Result<(Dictionary, Body<'run>), PdfError> {
        let objects = run.objects;
        let mut changed = if coloured(entries) {
            walk::within(objects, &self.overlay, run.progress, |job| {
                let Some(role) = inferred(job, entries)? else {
                    return Ok(None);
                };
                let backdrop = readable(lit(job, (&Object::Null, Intent::default()), entries))?;
                let drawn = (&mut Spaces::default(), &Object::Null, Intent::default());
                let holder = Holder {
                    gray: self,
                    old: number,
                    run,
                };
                recoloured(job, drawn, (entries, backdrop.flatten()), (role, holder))
            })?
        } else {
            None
        };
        if let (Some(found), Some(first)) = (changed.as_mut(), self.made(run)) {
            self.written.shared(run, first, found);
        }
        let made = match self.context(objects, (number, index), entries)? {
            Some(context) => {
                content::change(run, &self.overlay, (entries, changed), data, context)?
            }
            None => changed.map(|found| (found, Body::Kept(data.clone()))),
        };
        let (dictionary, body) =
            made.unwrap_or_else(|| (entries.clone(), Body::Kept(data.clone())));
        let mut held = Object::Dictionary(dictionary);
        let _placed: bool = self.placed(run, number, &mut held)?;
        Ok(match held {
            Object::Dictionary(found) => (found, body),
            Object::Array(_)
            | Object::Boolean(_)
            | Object::Integer(_)
            | Object::Name(_)
            | Object::Null
            | Object::Real(_)
            | Object::Reference(_)
            | Object::Stream(..)
            | Object::String(_) => (entries.clone(), body),
        })
    }

    /// The digest of what content stream `number` of `objects` becomes at its use `index`; zeros
    /// where it cannot be read. `progress` may cancel.
    fn digest(
        &self,
        (objects, progress): (Objects<'_>, Option<&dyn Progress>),
        (number, index): (u32, usize),
    ) -> Result<[u8; 32], PdfError> {
        if let Some(known) = self.digests.borrow().get(&(number, index)) {
            return Ok(*known);
        }
        let digest = if let Some(drawn) = self.drawn.get(&number)
            && let Some(Object::Stream(entries, data)) =
                readable(self.overlay.resolve(objects, drawn.id))?
            && let Some(context) = self.context(objects, (number, index), &entries)?
            && let Some(made) = readable(content::digest(
                (objects, progress),
                &self.overlay,
                (&entries, &data),
                context,
            ))? {
            made
        } else {
            [0; 32]
        };
        let _before: Option<[u8; 32]> = self.digests.borrow_mut().insert((number, index), digest);
        Ok(digest)
    }

    /// What the resources `resources` in `job`, drawn with `intent` and held by object `old` of
    /// `run`, keep of their named spaces: on a page with an inline image across its content
    /// streams, each but `DefaultGray` and pattern spaces; where an image, a shading or a shading
    /// pattern they hold stays as it is in colour and is painted, their default spaces but
    /// `DefaultGray` (7.8.2, 8.6.5.6, 8.7.3.3, 8.9.7).
    fn keeps(
        &self,
        run: &Rewrite<'_>,
        old: u32,
        job: &Job<'_>,
        (resources, intent): (&Object, Intent),
    ) -> Result<Kept, PdfError> {
        if self.spans.contains(&old) {
            return Ok(Kept::Named);
        }
        let defaults = scoped(job, resources).and_then(|scope| defaulted(job, &scope, &COLOURED));
        if readable(defaults)? == Some(false) {
            return Ok(Kept::Nothing);
        }
        let categories: [(&[u8], bool); 3] =
            [(b"XObject", false), (b"Shading", false), (b"Pattern", true)];
        for (category, patterned) in categories {
            // A dictionary they refer to is read once.
            let key = if let Object::Reference(id) = *data::stored(resources, category) {
                Some((id.number, patterned))
            } else {
                None
            };
            if let Some(found) = key
                && let Some(&known) = self.listed.borrow().get(&found)
            {
                if known {
                    return Ok(Kept::Defaults);
                }
                continue;
            }
            let Some(listed) = readable(data::entry(job, resources, category))? else {
                continue;
            };
            let (mut colourful, mut alike) = (false, true);
            for pair in data::pairs(listed.value()).map_or(&[][..], Vec::as_slice) {
                let given = if patterned {
                    data::stored(&pair.1, b"Shading")
                } else {
                    &pair.1
                };
                colourful = match (&pair.1, given) {
                    (&Object::Reference(id), _) => self.colourful(run, id, patterned)?,
                    (_, &Object::Reference(id)) => self.colourful(run, id, false)?,
                    // Given directly, drawn with these resources.
                    _ => {
                        alike = false;
                        readable(unshaded(job, (resources, intent), given))? != Some(false)
                    }
                };
                if colourful {
                    break;
                }
            }
            if alike && let Some(found) = key {
                counted(job.objects, self.listed.borrow().len())?;
                let _before: Option<bool> = self.listed.borrow_mut().insert(found, colourful);
            }
            if colourful {
                return Ok(Kept::Defaults);
            }
        }
        Ok(Kept::Nothing)
    }

    /// The number of the first object [`Self::written`] holds: past the copies.
    fn made(&self, run: &Rewrite<'_>) -> Option<u32> {
        run.past()
            .checked_add(u32::try_from(self.added.len()).ok()?)
    }

    /// The rendering intent the resources object `holder` holds turn their named spaces grey with;
    /// none where they keep them or none holds them (7.8.3, 8.6.5.8).
    fn naming(&self, holder: u32) -> Option<Intent> {
        (holder != 0 && !self.spans.contains(&holder)).then(|| {
            self.scopes
                .get(&holder)
                .map_or_else(Intent::default, |found| found.1)
        })
    }

    /// How the document of `store` and `overlay`, walked in `bounds`, turns grey, images coded as
    /// JPEG at `quality`; `progress` may cancel.
    pub(crate) fn new(
        (store, bounds): (&Arc<Store>, &Bounds),
        overlay: &Arc<Overlay>,
        progress: Option<&dyn Progress>,
        quality: Option<u8>,
    ) -> Result<Self, PdfError> {
        let mut walked = Walk::default();
        walk::document((store, bounds), overlay, progress, &mut walked)?;
        // The uses' states and lists stay to the save's end; the places go.
        bounds.set_holding(walked.held);
        let mut copies: BTreeMap<u32, Vec<(u32, usize)>> = BTreeMap::new();
        let mut added = Vec::new();
        for (number, found) in &mut walked.drawn {
            found.first = u32::try_from(added.len()).unwrap_or(u32::MAX);
            for (index, used) in found.uses.iter().enumerate().skip(1) {
                copies
                    .entry(used.holder)
                    .or_default()
                    .push((*number, index));
                added.push((*number, index));
            }
        }
        Ok(Self {
            added,
            alike: RefCell::default(),
            arrays: walked.arrays,
            colourful: RefCell::default(),
            copies,
            digests: RefCell::default(),
            drawn: walked.drawn,
            listed: RefCell::default(),
            matted: walked.parents.values().map(|id| id.number).collect(),
            named: walked.named,
            overlay: Arc::clone(overlay),
            parents: walked.parents,
            quality,
            recoded: RefCell::default(),
            scopes: walked.scopes,
            spaces: RefCell::default(),
            spans: walked.spans,
            store: Arc::clone(store),
            thumbs: walked.thumbs,
            written: Written::default(),
        })
    }

    /// Object `old`, `object`, no stream, grey, or a copy it makes: the content stream copied,
    /// made grey where written; none: as it is.
    pub(crate) fn object(
        &self,
        run: &Rewrite<'_>,
        old: u32,
        object: &Object,
    ) -> Result<Option<Object>, PdfError> {
        let objects = run.objects;
        if let Some(place) = self.made(run).and_then(|first| old.checked_sub(first)) {
            return Ok(self.written.get(place));
        }
        if let Some(found) = self
            .copied(run, old)
            .and_then(|&(number, _)| self.drawn.get(&number))
        {
            return Ok(match readable(self.overlay.resolve(objects, found.id))? {
                Some(stream @ Object::Stream(..)) => Some(stream),
                Some(_) | None => None,
            });
        }
        let listed = matches!(*object, Object::Dictionary(ref entries) if coloured(entries));
        let mut grey = if listed {
            let (resources, intent) = self.scope(objects, &[old])?;
            walk::within(objects, &self.overlay, run.progress, |job| {
                let Object::Dictionary(ref entries) = *object else {
                    return Ok(None);
                };
                // Of no type, read as resources of a category given by reference (7.8.3).
                let typed = entries.iter().any(|pair| pair.0 == b"Type");
                let Some(role) =
                    inferred(job, entries)?.or_else(|| (!typed).then_some(Role::Listed))
                else {
                    return Ok(None);
                };
                let holder = Holder {
                    gray: self,
                    old,
                    run,
                };
                let drawn = (&mut Spaces::default(), &resources, intent);
                recolour(job, drawn, (object, role), holder)
            })?
        } else {
            None
        };
        if let (Some(found), Some(first)) = (grey.as_mut(), self.made(run)) {
            self.written.share(run, first, found);
        }
        if !self.copies.contains_key(&old) {
            return Ok(grey);
        }
        let mut held = grey.clone().unwrap_or_else(|| object.clone());
        Ok(if self.placed(run, old, &mut held)? {
            Some(held)
        } else {
            grey
        })
    }

    /// What turning object `old` grey depends on beside it, read in `bounds`, alike for objects
    /// turned alike: for content, what it becomes where first drawn; the resources that draw it;
    /// for a soft mask, all of its image but its soft mask, which its matte follows; the copy each
    /// reference it holds turns to.
    pub(crate) fn owner(&self, bounds: &Bounds, old: u32) -> Option<u64> {
        let unique = 1_u64.wrapping_shl(62) | u64::from(old);
        let objects = self.store.objects(OPERATION).within(bounds);
        let drawn = self.drawn.contains_key(&old).then(|| {
            self.digest((objects, None), (old, 0))
                .map_or(unique, |found| head(&found))
        });
        let scoped = |number: u32| {
            let &(ref source, intent) = self.scopes.get(&number)?;
            let at = match *source {
                Some(Source::Is(id) | Source::Own(id) | Source::Page(id)) => u64::from(id.number),
                Some(Source::Held(_) | Source::None) => return Some(unique),
                None if rank(intent) == 0 => return None,
                None => 0,
            };
            Some(1_u64.wrapping_shl(61) | rank(intent).wrapping_shl(32) | at)
        };
        let scope = scoped(old);
        // Its matte follows whether its image's samples are coded again, which all of the image
        // decides (11.6.5.3).
        let matte = self.parents.get(&old).map(|&id| {
            let Ok(Object::Stream(entries, data)) = self.overlay.resolve(objects, id) else {
                return unique;
            };
            let Ok(stored) = digested(objects, &data) else {
                return unique;
            };
            // Of entries in any order (7.3.7).
            let mut kept: Dictionary = entries
                .into_iter()
                .filter(|pair| !matches!(pair.0.as_slice(), b"Length" | b"SMask"))
                .collect();
            kept.sort_by(|one, other| one.0.cmp(&other.0));
            let mut text = scoped(id.number).unwrap_or_default().to_string();
            text.push(' ');
            Object::Dictionary(kept).syntax(&mut text);
            let mut bytes = text.into_bytes();
            bytes.extend_from_slice(&stored);
            head(&sha256(&bytes))
        });
        let listed: &[(u32, usize)] = self.copies.get(&old).map_or(&[], Vec::as_slice);
        let keys = [drawn, scope, matte];
        if listed.is_empty() && keys.iter().flatten().count() < 2 {
            return keys.into_iter().flatten().next();
        }
        let mut parts = keys.map(Option::unwrap_or_default).to_vec();
        for &(number, index) in listed {
            let Ok(chosen) = self.alike((objects, None), (number, index)) else {
                return Some(unique);
            };
            let to = chosen.map_or(0, |found| found.saturating_add(1));
            parts.extend([u64::from(number), size(to)]);
        }
        let mut text = Vec::new();
        for part in parts {
            text.extend_from_slice(part.to_string().as_bytes());
            text.push(b' ');
        }
        Some(head(&sha256(&text)))
    }

    /// The image first drawn with the soft mask `number` of `objects`, the resources that draw it
    /// and the rendering intent then; none for no soft mask, or where it cannot be read (11.6.5.3).
    fn parent(
        &self,
        objects: Objects<'_>,
        number: u32,
    ) -> Result<Option<(Object, Object, Intent)>, PdfError> {
        let Some(&id) = self.parents.get(&number) else {
            return Ok(None);
        };
        let Some(image) = readable(self.overlay.resolve(objects, id))? else {
            return Ok(None);
        };
        let (resources, intent) = self.scope(objects, &[id.number])?;
        Ok(Some((image, resources, intent)))
    }

    /// The image `entries` and `data`, of objects `olds`, of `run`, grey, resized `to` where
    /// given; none: as it is. Of a soft mask, the matte turns grey only where its image's samples
    /// do (11.6.5.3).
    fn picture<'run>(
        &self,
        run: &Rewrite<'run>,
        olds: &[u32],
        (entries, data): (&Dictionary, &Data),
        to: Option<[u32; 2]>,
    ) -> Result<Option<(Dictionary, Body<'run>)>, PdfError> {
        let objects = run.objects;
        let first = olds.first().copied().unwrap_or_default();
        if let Some(&id) = self.parents.get(&first)
            && !self.recoded(run, id)?
        {
            return Ok(None);
        }
        let (resources, intent) = self.scope(objects, olds)?;
        let asked = (&self.overlay, self.quality, to);
        let parent = self.parent(objects, first)?;
        let drawn = parent.as_ref().map(|found| (&found.0, &found.1, found.2));
        let made = picture::change(run, asked, (&resources, intent, entries), data, drawn)?;
        let coded = matches!(made, Some((_, Body::Made(..))));
        for old in olds.iter().copied().filter(|old| self.matted.contains(old)) {
            counted(objects, self.recoded.borrow().len())?;
            let _before: Option<bool> = self.recoded.borrow_mut().insert(old, coded);
        }
        Ok(made)
    }

    /// Whether the stream `entries`, of objects `olds`, is an image: of that `Subtype`, or a
    /// thumbnail, of none (8.9.5, 12.3.4).
    fn pictured(
        &self,
        objects: Objects<'_>,
        olds: &[u32],
        entries: &Dictionary,
    ) -> Result<bool, PdfError> {
        let read = (objects, &*self.overlay);
        let named = readable(listed(read, entries, b"Subtype"))?
            .is_some_and(|found| data::name(&found) == Some(b"Image"));
        Ok(named || olds.iter().any(|old| self.thumbs.contains(old)))
    }

    /// Puts in `object`, object `old` of `run`, for each content it refers to that is drawn
    /// otherwise there than where first drawn, a reference to the copy drawn so; whether any.
    fn placed(&self, run: &Rewrite<'_>, old: u32, object: &mut Object) -> Result<bool, PdfError> {
        let Some(listed) = self.copies.get(&old) else {
            return Ok(false);
        };
        let past = run.past();
        let mut changed = false;
        for &(number, index) in listed {
            let alike = self.alike((run.objects, run.progress), (number, index))?;
            let (Some(found), Some(chosen)) = (self.drawn.get(&number), alike) else {
                continue;
            };
            // A list of its own (7.7.3.3).
            if !changed
                && let Some(&array) = self.arrays.get(&old)
                && let Some(items @ Object::Array(_)) =
                    readable(self.overlay.resolve(run.objects, array))?
            {
                object.set(b"Contents", Some(items));
            }
            let at = u32::try_from(chosen.saturating_sub(1)).unwrap_or(u32::MAX);
            let copy = ObjectId {
                generation: ADDED,
                number: past.saturating_add(found.first).saturating_add(at),
            };
            replace(object, number, &Object::Reference(copy));
            changed = true;
        }
        Ok(changed)
    }

    /// Whether the samples of image `id` of `run`, which a soft mask's matte is in, are coded
    /// again grey as it is written, worked out once (11.6.5.3).
    fn recoded(&self, run: &Rewrite<'_>, id: ObjectId) -> Result<bool, PdfError> {
        if let Some(&known) = self.recoded.borrow().get(&id.number) {
            return Ok(known);
        }
        let objects = run.objects;
        // Of a soft mask itself, the matte alone turns grey.
        let found = readable(self.overlay.resolve(objects, id))?
            .filter(|_found| !self.parents.contains_key(&id.number));
        let Some(Object::Stream(entries, data)) = found else {
            return Ok(false);
        };
        if !self.pictured(objects, &[id.number], &entries)? {
            return Ok(false);
        }
        let made = self.picture(run, &[id.number], (&entries, &data), None)?;
        Ok(matches!(made, Some((_, Body::Made(..)))))
    }

    /// `made`, what the image `entries`, of objects `olds`, of `run` turns to, its `ColorSpace`,
    /// where `entries` refers to one and it is still `greyed`, an array, a reference to that,
    /// written once for those alike (7.3.10).
    pub(crate) fn referred<'run>(
        &self,
        run: &Rewrite<'run>,
        (olds, entries, greyed): (&[u32], &Dictionary, Option<&Object>),
        mut made: (Dictionary, Body<'run>),
    ) -> Result<(Dictionary, Body<'run>), PdfError> {
        let referring = entries
            .iter()
            .any(|pair| pair.0 == b"ColorSpace" && matches!(pair.1, Object::Reference(_)));
        if !referring || !self.pictured(run.objects, olds, entries)? {
            return Ok(made);
        }
        if let Some(first) = self.made(run)
            && let Some(space) = greyed
            && matches!(*space, Object::Array(_))
            && let Some(slot) = made.0.iter_mut().find(|pair| pair.0 == b"ColorSpace")
            && same(&slot.1, space)
            && let Some(reference) = self.written.refer(run, first, space)
        {
            slot.1 = reference;
        }
        Ok(made)
    }

    /// The resources of `source`; none where they cannot be read.
    fn resources(&self, objects: Objects<'_>, source: &Source) -> Result<Object, PdfError> {
        let overlay = &*self.overlay;
        let found = match *source {
            Source::Held(ref given) => Ok(Object::clone(given)),
            Source::Is(id) => Ok(Object::Reference(id)),
            Source::None => Ok(Object::Null),
            Source::Own(id) => overlay
                .resolve(objects, id)
                .and_then(|owner| overlay.entry(objects, &owner, b"Resources")),
            Source::Page(id) => walk::opened(objects, overlay, id, &walk::NODE)
                .and_then(|page| walk::resources(objects, overlay, (id, &page)))
                .map(|found| found.0),
        };
        Ok(readable(found)?.unwrap_or(Object::Null))
    }

    /// The resources that first draw `olds`, for one first drawn with default spaces, else none,
    /// and the rendering intent then.
    fn scope(&self, objects: Objects<'_>, olds: &[u32]) -> Result<(Object, Intent), PdfError> {
        let Some(&(ref source, intent)) = olds.iter().find_map(|old| self.scopes.get(old)) else {
            return Ok((Object::Null, Intent::default()));
        };
        let resources = source
            .as_ref()
            .map_or(Ok(Object::Null), |found| self.resources(objects, found))?;
        Ok((resources, intent))
    }
}

impl Holder<'_, '_> {
    /// What the resources `resources` in `job`, drawn with `intent`, keep of their named spaces.
    fn keeps(&self, job: &Job<'_>, given: (&Object, Intent)) -> Result<Kept, PdfError> {
        self.gray.keeps(self.run, self.old, job, given)
    }

    /// What the space or `ColorSpace` dictionary `id` turns to where drawn as `context` digests,
    /// `made` where not yet known: for an array or dictionary, or a name where no larger so, a
    /// reference to it, written once for those alike (7.3.10).
    fn shared<F>(
        &self,
        (id, context): (ObjectId, [u8; 32]),
        made: F,
    ) -> Result<Option<Object>, PdfError>
    where
        F: FnOnce() -> Result<Option<Object>, PdfError>,
    {
        let (gray, run) = (self.gray, self.run);
        let key = (id.number, context);
        if let Some(known) = gray.spaces.borrow().get(&key) {
            return Ok(known.clone());
        }
        let found = made()?;
        let alone = match found {
            Some(Object::Array(_) | Object::Dictionary(_)) => true,
            Some(ref turned @ Object::Name(_)) => gray.alone(run, id, turned),
            Some(_) | None => false,
        };
        let shared = match found {
            Some(ref turned) if alone => {
                let referred = gray
                    .made(run)
                    .and_then(|first| gray.written.refer(run, first, turned));
                // Past the decoded limit, given directly.
                let Some(reference) = referred else {
                    return Ok(found);
                };
                Some(reference)
            }
            Some(_) | None => found,
        };
        counted(run.objects, gray.spaces.borrow().len())?;
        let _before: Option<Option<Object>> = gray.spaces.borrow_mut().insert(key, shared.clone());
        Ok(shared)
    }
}

impl Role {
    /// The role of the value of `key` in a dictionary of this role; none for one that stays.
    const fn within(self, key: &[u8]) -> Option<Self> {
        match (self, key) {
            (Self::Holder, b"AcroForm") => Some(Self::Holder),
            (Self::Holder, b"DR" | b"Resources") => Some(Self::Resources),
            (Self::Holder, b"Group") => Some(Self::Group),
            (Self::Listed, _) => Some(Self::Own),
            (Self::Pattern, b"ExtGState") => Some(Self::State),
            (Self::Pattern, b"Shading") => Some(Self::Shading),
            (Self::Resources, b"ExtGState" | b"Font" | b"Pattern" | b"Shading") => {
                Some(Self::Listed)
            }
            (Self::State, b"SMask") => Some(Self::Mask),
            (_, _) => None,
        }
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
        if !self.listed {
            // Held once a page, shared by the uses of its streams.
            self.listed = true;
            self.held = begun
                .items
                .iter()
                .fold(self.held, |sum, item| sum.saturating_add(data::size(item)));
            // One place a stream, made whole at once.
            self.placed
                .try_reserve_exact(begun.items.len().saturating_sub(self.placed.len()))
                .map_err(|_error| PdfError::new(ErrorCode::LimitExceeded, OPERATION))?;
            self.told(run.job);
        }
        let source = self.stack.first().map_or(Source::None, |top| top.1.clone());
        // Until its page is read whole, rewritten.
        let start = Start {
            colours: Colours::of(&run.state),
            depth: run.depth,
            fate: Fate::Rewritten,
            form: false,
            glyph: false,
            locked: false,
            page: Some(begun.clone()),
            saved: self.saved(saved),
        };
        let made = Use {
            holder: self.contents,
            source,
            start,
        };
        let noted = self.record(run.job, id, made)?;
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
        let (above, inherited) = self.stack.last().cloned().unwrap_or((0, Source::None));
        let holder = match via {
            // The innermost object holding the reference (7.8.3).
            Via::Resource(category) => data::entry(job, run.scope.resources.value(), category)?
                .id()
                .map_or(above, |found| found.number),
            Via::Appearance | Via::Field | Via::Glyph | Via::Mask => 0,
        };
        let own = !matches!(*resources.value(), Object::Null);
        let scope = match (own, resources.id(), via) {
            (false, _, _) => (above, inherited),
            (true, Some(found), _) => (found.number, Source::Is(found)),
            (true, None, Via::Glyph) => (above, Source::Held(Rc::new(resources.value().clone()))),
            (true, None, _) => (id.number, Source::Own(id)),
        };
        let start = Start {
            colours: Colours::of(&run.state),
            depth: run.depth.saturating_add(via.cost()),
            form: matches!(via, Via::Resource(b"XObject")),
            glyph: matches!(via, Via::Glyph),
            locked: run.locked_color,
            ..Start::initial()
        };
        let made = Use {
            holder,
            source: scope.1.clone(),
            start,
        };
        let fresh = self.record(job, id, made)?.is_some();
        // Walked again where colour may be given, for what it draws only; each time where begun in
        // a font given directly it was not told of.
        let open = !run.locked_color
            && starting.map_or(Ok(true), |begun| {
                self.free.insert(job.objects, (id.number, begun), None)
            })?;
        let walked = fresh || open;
        if walked {
            self.stack.push(scope);
        }
        Ok(walked)
    }

    fn image(
        &mut self,
        run: &Run<'_, '_>,
        found: &Resolved,
        stencil: bool,
    ) -> Result<(), PdfError> {
        self.scoped(run, found.id(), run.state.intent)?;
        // A stencil mask paints with the fill (8.9.6.2).
        if stencil {
            self.shaded(run, false)?;
        }
        // Its soft mask's matte is in its space (11.6.5.3).
        if let Some(id) = found.id()
            && let Object::Reference(mask) = *data::stored(found.value(), b"SMask")
            && !self.parents.contains_key(&mask.number)
        {
            counted(run.job.objects, self.parents.len())?;
            let _before: Option<ObjectId> = self.parents.insert(mask.number, id);
        }
        Ok(())
    }

    fn keys(&mut self) -> &mut Keys {
        &mut self.keys
    }

    fn leave(&mut self) {
        let _left: Option<(u32, Source)> = self.stack.pop();
    }

    fn operator(
        &mut self,
        run: &mut Run<'_, '_>,
        name: &[u8],
        operands: Option<&[Object]>,
    ) -> Result<(), PdfError> {
        let message = "an operator or its objects are malformed";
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
                    Saved::push(&mut self.states, Colours::of(&run.state));
                }
                b"Q" => drop(Saved::pop(&mut self.states)),
                _ => {}
            }
        }
        let replaced = match operands {
            Some(given) if content::side(name).is_some() => content::colour(run, name, given),
            // The walk meets what is malformed as it runs it, and sets a graphics state's
            // parameters in turn (8.4.5).
            Some(given) if matches!(name, b"gs" | b"ri") => {
                let before = Colours::of(&run.state);
                let set = run
                    .job
                    .tolerate(content::intent(run, name, given), "7.8.2", message);
                before.onto(&mut run.state);
                set.map(Option::flatten)
            }
            Some(given) if name == b"Do" && run.depth == 0 => {
                let room = Saved::depth(self.states.as_ref()) < job::SAVED;
                run.job
                    .tolerate(content::form(run, given, room), "7.8.2", message)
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

    fn page(&mut self, job: &Job<'_>, id: ObjectId, page: &Object) -> Result<(), PdfError> {
        let (objects, overlay) = (job.objects, &*job.overlay);
        (self.inline, self.listed, self.replaced) = (false, false, false);
        self.opening = None;
        self.placed.clear();
        self.contents = id.number;
        if let Object::Reference(found) = *data::stored(page, b"Contents")
            && is_array((objects, overlay), found)?
        {
            counted(objects, self.arrays.len())?;
            let _before: Option<ObjectId> = self.arrays.insert(id.number, found);
        }
        counted(objects, self.spans.len())?;
        // Its thumbnail turns grey as an image (12.3.4).
        if let Object::Reference(found) = *data::stored(page, b"Thumb") {
            counted(objects, self.thumbs.len())?;
            let _new: bool = self.thumbs.insert(found.number);
        }
        // The innermost object holding the resources it inherits (7.7.3.4).
        let holder = walk::resources(objects, overlay, (id, page))?.1;
        self.stack = vec![(holder, Source::Page(id))];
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
                    && let Some(used) = self
                        .drawn
                        .get_mut(&number)
                        .and_then(|drawn| drawn.uses.get_mut(index))
                {
                    used.start.fate = place.fate;
                }
            }
            return;
        };
        // The colours content begins with are set where its first operation begins.
        if self.opening.replace(false) == Some(true)
            && let Some(slot) = self.placed.get_mut(found.first)
        {
            slot.fate = Fate::Rewritten;
        }
        // An inline image across streams stays as it is.
        let across = inline && found.first != found.last;
        if across && let Some(&(holder, _)) = self.stack.first() {
            let _new: bool = self.spans.insert(holder);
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

impl Walk {
    /// Notes the `ExtGState` dictionary `found` and its soft mask where they hold a backdrop,
    /// which is in the resources walked, with the rendering intent `intent` as the parameters
    /// before the soft mask set it (8.4.5, 8.6.5.6, 8.6.5.8, 11.6.5.2).
    fn backdrops(
        &mut self,
        run: &Run<'_, '_>,
        found: &Resolved,
        mut intent: Intent,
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
        for held in [found, &mask] {
            if data::pairs(held.value()).is_some_and(coloured) {
                self.scoped(run, held.id(), intent)?;
            }
        }
        Ok(())
    }

    /// Counts `states` saved states more as held, within the decoded limit.
    fn hold(&mut self, job: &Job<'_>, states: usize) -> Result<(), PdfError> {
        self.held = size(states).saturating_mul(STATE).saturating_add(self.held);
        if self.held > job.objects.decoded_limit() {
            return Err(job.limit());
        }
        self.told(job);
        Ok(())
    }

    /// The `ExtGState` resource `key` set: its backdrops where first set (8.4.5, 8.6.5.6,
    /// 11.6.5.2).
    fn masked(&mut self, run: &Run<'_, '_>, key: &[u8]) -> Result<(), PdfError> {
        let job = run.job;
        let Some(found) = data::named(job, &run.scope, Category::ExtGState, key)? else {
            return Ok(());
        };
        if found.id().is_some_and(|id| self.masks.contains(&id.number)) {
            return Ok(());
        }
        self.backdrops(run, &found, run.state.intent)?;
        if let Some(id) = found.id() {
            counted(job.objects, self.masks.len())?;
            let _new: bool = self.masks.insert(id.number);
        }
        Ok(())
    }

    /// The shading `key` drawn: noted with the resources that draw it, unless colour may not be
    /// given (8.7.3.3, 8.7.4.3).
    fn noted(&mut self, run: &Run<'_, '_>, key: &[u8]) -> Result<(), PdfError> {
        let job = run.job;
        if run.locked_color {
            return Ok(());
        }
        let Some(found) = data::named(job, &run.scope, Category::Shading, key)? else {
            return Ok(());
        };
        self.scoped(run, found.id(), run.state.intent)
    }

    /// Notes the content stream `id` drawn as `made`: the first use, or one of an object holding
    /// it not yet noted; its index, none where not noted.
    fn record(
        &mut self,
        job: &Job<'_>,
        id: ObjectId,
        made: Use,
    ) -> Result<Option<usize>, PdfError> {
        let first = !self.drawn.contains_key(&id.number);
        if !first && (made.holder == 0 || self.used.contains(&(id.number, made.holder))) {
            // Drawn where colour may be given: the use that stands for it, drawn first where it
            // may not, begins as this one (8.7.3.3, 9.6.4).
            let standing = self.drawn.get_mut(&id.number).and_then(|found| {
                let at = found
                    .uses
                    .iter()
                    .position(|used| used.holder == made.holder)
                    .unwrap_or(0);
                found.uses.get_mut(at)
            });
            if !made.start.locked
                && let Some(used) = standing.filter(|used| used.start.locked)
            {
                let states = Saved::count(made.start.saved.as_ref());
                used.start = made.start;
                used.source = made.source;
                self.hold(job, states)?;
            }
            return Ok(None);
        }
        counted(job.objects, self.used.len())?;
        // What its start holds, beside what uses before hold.
        self.hold(job, Saved::count(made.start.saved.as_ref()))?;
        let _new: bool = self.used.insert((id.number, made.holder));
        let found = self.drawn.entry(id.number).or_insert_with(|| Drawn {
            first: 0,
            id,
            uses: Vec::new(),
        });
        found
            .uses
            .try_reserve(1)
            .map_err(|_error| PdfError::new(ErrorCode::LimitExceeded, OPERATION))?;
        found.uses.push(made);
        Ok(Some(found.uses.len().saturating_sub(1)))
    }

    /// The states saved before the page's next content stream, which the walk holds as
    /// `saved`: shared with the uses before (8.4.2).
    fn saved(&mut self, saved: &[State]) -> Option<Rc<Saved>> {
        if Saved::depth(self.states.as_ref()) != saved.len() {
            // Saved otherwise than told: taken as the walk holds them.
            self.states = None;
            for state in saved {
                Saved::push(&mut self.states, Colours::of(state));
            }
        }
        self.states.clone()
    }

    /// Notes the object `id` drawn first: the rendering intent `intent`, and the resources being
    /// walked where they have default spaces (8.6.5.6, 8.6.5.8).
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
        let source = defaulted(job, &run.scope, &DEFAULTS)?
            .then(|| self.stack.last().map_or(Source::None, |top| top.1.clone()));
        let first = (source, intent);
        let _before: Option<(Option<Source>, Intent)> = self.scopes.insert(found.number, first);
        Ok(())
    }

    /// The shading pattern the fill, or the stroke where `stroking`, paints with: noted with its
    /// shading where it paints, with the rendering intent the content that selected it began with
    /// unless the pattern's `ExtGState` sets one, and that `ExtGState` and its soft mask where they
    /// hold a backdrop (8.6.5.8, 8.7.4.2, 11.6.5.2).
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
        if !matches!(*kind.value(), Object::Integer(2))
            || found
                .id()
                .is_some_and(|id| self.scopes.contains_key(&id.number))
        {
            return Ok(());
        }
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
        self.scoped(run, shading.id(), intent)?;
        self.scoped(run, found.id(), intent)?;
        self.backdrops(run, &own, begun)
    }

    /// Counts in [`Self::named`] the references of the `ColorSpace` dictionary, given directly,
    /// of the resources `run` draws with, once for the object holding them (7.8.3).
    fn tally(&mut self, run: &Run<'_, '_>) -> Result<(), PdfError> {
        let Some(&(holder, ref source)) = self.stack.last() else {
            return Ok(());
        };
        // A glyph's own, given directly, are held by its font.
        if matches!(*source, Source::Held(_)) || self.tallied.contains(&holder) {
            return Ok(());
        }
        let objects = run.job.objects;
        counted(objects, self.tallied.len())?;
        let _new: bool = self.tallied.insert(holder);
        let listed = data::pairs(data::stored(run.scope.resources.value(), b"ColorSpace"));
        for pair in listed.map_or(&[][..], Vec::as_slice) {
            if let Object::Reference(id) = pair.1 {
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
            bounds.set_holding(self.held.saturating_add(places));
        }
    }
}

/// The `Background` of the shading `owner` in `space`, grey with `intent`, as the renderer reads
/// it (8.7.4.3).
pub(super) fn background(
    job: &Job<'_>,
    (space, intent): (&Space, Intent),
    owner: &Object,
) -> Result<Behind, PdfError> {
    let Some(given) = readable(shading::background_values(job, owner, space))? else {
        return Ok(Behind::Refused);
    };
    let Some(values) = given else {
        return Ok(Behind::Absent);
    };
    Ok(toned(job, (space, intent), &values)?.map_or(Behind::Refused, Behind::Grey))
}

/// The first 8 bytes of `digest` as a number, its top bit set.
fn head(digest: &[u8; 32]) -> u64 {
    let found = digest.iter().take(8).fold(0_u64, |value, &byte| {
        value.wrapping_shl(8) | u64::from(byte)
    });
    found | 1_u64.wrapping_shl(63)
}

/// The digest of `data` of `objects` as stored, read in pieces, each digested after the digest
/// before.
fn digested(objects: Objects<'_>, data: &Data) -> Result<[u8; 32], PdfError> {
    let mut stored = as_stored(objects, data)?;
    let mut buffer = vec![0; CHUNK.saturating_add(32)];
    let mut state = [0; 32];
    loop {
        let (before, rest) = buffer.split_at_mut(32);
        before.copy_from_slice(&state);
        let filled = fill(&mut *stored, rest)?;
        if filled == 0 {
            return Ok(state);
        }
        state = sha256(buffer.get(..filled.saturating_add(32)).unwrap_or_default());
    }
}

/// A number for `intent`, 0 for the default.
pub(super) const fn rank(intent: Intent) -> u64 {
    match intent {
        Intent::Relative => 0,
        Intent::Absolute => 1,
        Intent::Perceptual => 2,
        Intent::Saturation => 3,
    }
}

/// The backdrop of `entries`, drawn with `resources` and `intent`, as the renderer reads it;
/// none: black, or none for other than a luminosity mask with one (11.6.5.2).
fn lit(
    job: &Job<'_>,
    (resources, intent): (&Object, Intent),
    entries: &Dictionary,
) -> Result<Option<[u16; 3]>, PdfError> {
    if !named(job, entries, (b"S", b"Luminosity"))? || !entries.iter().any(|pair| pair.0 == b"BC") {
        return Ok(None);
    }
    let owner = Object::Dictionary(entries.clone());
    run_on(job, resources, |run| {
        run.state.intent = intent;
        let group = data::entry(run.job, &owner, b"G")?;
        mask::backdrop(run, &owner, &group)
    })
}

/// Whether `entries` or a dictionary they hold has a key that colour depends on: a colour space,
/// a shading or a backdrop.
fn coloured(entries: &Dictionary) -> bool {
    entries.iter().any(|pair| {
        matches!(
            pair.0.as_slice(),
            b"BC" | b"CS" | b"ColorSpace" | b"ShadingType"
        ) || data::items(&pair.1).map_or_else(
            || data::pairs(&pair.1).is_some_and(coloured),
            |items| {
                items
                    .iter()
                    .any(|item| data::pairs(item).is_some_and(coloured))
            },
        )
    })
}

/// The role of the dictionary `entries`, read in `job`, as they say; none for one holding no
/// colour (8.4.5, 8.7.4.2, 8.7.4.3, 11.6.5.2, 11.6.6).
fn inferred(job: &Job<'_>, entries: &Dictionary) -> Result<Option<Role>, PdfError> {
    let has = |keys: &[&[u8]]| entries.iter().any(|pair| keys.contains(&pair.0.as_slice()));
    let is = |key: &[u8], value: &[u8]| -> Result<bool, PdfError> {
        Ok(readable(named(job, entries, (key, value)))? == Some(true))
    };
    let kind = entries.iter().find(|pair| pair.0 == b"PatternType");
    let shading = match kind {
        Some(pair) => readable(data::resolve(job, &pair.1))?
            .is_some_and(|found| matches!(*found.value(), Object::Integer(2))),
        None => false,
    };
    Ok(if has(&[b"ShadingType"]) {
        Some(Role::Shading)
    } else if shading {
        Some(Role::Pattern)
    } else if is(b"S", b"Transparency")? {
        Some(Role::Group)
    } else if is(b"S", b"Luminosity")? || is(b"S", b"Alpha")? {
        Some(Role::Mask)
    } else if has(&[b"SMask"]) {
        Some(Role::State)
    } else if has(&[b"AcroForm", b"DR", b"Group", b"Resources"]) {
        Some(Role::Holder)
    } else if has(&[b"ColorSpace", b"ExtGState", b"Font", b"Pattern", b"Shading"]) {
        Some(Role::Resources)
    } else {
        None
    })
}

/// The grey `tone` as a number, to thousandths.
pub(super) fn decimal(tone: u16) -> String {
    match thousandths(tone) {
        0 => String::from("0"),
        1000.. => String::from("1"),
        part => {
            let text = format!("0.{part:03}");
            String::from(text.trim_end_matches('0'))
        }
    }
}

/// Whether object `id` of `read` is an array, read without its items (7.3.6).
fn is_array((objects, overlay): (Objects<'_>, &Overlay), id: ObjectId) -> Result<bool, PdfError> {
    Ok(match overlay.get(objects, id.number)? {
        Some((generation, object)) => {
            generation == id.generation && matches!(object, Object::Array(_))
        }
        None => matches!(objects.resolve(id)?, Value::Array(_)),
    })
}

/// Whether the stream of `entries` of `objects` and `overlay` is a form or a tiling pattern,
/// content with its own resources (7.3.10, 8.7.3.1, 8.10).
fn drawn(read: (Objects<'_>, &Overlay), entries: &Dictionary) -> Result<bool, PdfError> {
    let form = data::name(&listed(read, entries, b"Subtype")?) == Some(b"Form");
    Ok(form || matches!(listed(read, entries, b"PatternType")?, Object::Integer(1)))
}

/// The grey of the opaque colour `colour`, weighed (10.4.2.2).
pub(super) fn grey(colour: [u16; 3]) -> u16 {
    let weighed = colour
        .iter()
        .zip([30_u32, 59, 11])
        .fold(50_u32, |sum, (part, weight)| {
            sum.saturating_add(u32::from(*part).saturating_mul(weight))
        });
    u16::try_from(weighed.checked_div(100).unwrap_or_default()).unwrap_or(u16::MAX)
}

/// Whether `scope` has one of the default colour spaces `keys` (8.6.5.6).
pub(super) fn defaulted(job: &Job<'_>, scope: &Scope, keys: &[&[u8]]) -> Result<bool, PdfError> {
    for key in keys {
        if data::named(job, scope, Category::ColorSpace, key)?.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `entries`, of an image or shading drawn with `resources` that stays as it is in `family`, where
/// that is `DeviceGray`, in the `DefaultGray` that stands for it there, as the renderer takes it,
/// which grey resources no longer hold; none where none stands (8.6.5.6).
pub(super) fn standing(
    job: &Job<'_>,
    resources: &Object,
    entries: &Dictionary,
    family: Option<&[u8]>,
) -> Result<Option<Dictionary>, PdfError> {
    if family != Some(b"DeviceGray".as_slice()) {
        return Ok(None);
    }
    let scope = scoped(job, resources)?;
    let named = data::named(job, &scope, Category::ColorSpace, b"DefaultGray");
    let Some(found) = readable(named)?.flatten() else {
        return Ok(None);
    };
    // Of one component and not `Indexed`, read without defaults of its own.
    let bare = scoped(job, &Object::Null)?;
    let read = readable(colour::resolve(job, &mut Spaces::default(), &bare, &found))?;
    if !read.is_some_and(|space| space.components() == 1 && space.highest().is_none()) {
        return Ok(None);
    }
    let value = found
        .id()
        .map_or_else(|| found.value().clone(), Object::Reference);
    let mut made: Dictionary = entries
        .iter()
        .filter(|pair| pair.0 != b"ColorSpace")
        .cloned()
        .collect();
    made.push((b"ColorSpace".to_vec(), value));
    Ok(Some(made))
}

/// Whether `object`, a shading drawn with `resources` and `intent` in `job`, stays as it is in
/// colour that a default space other than `DefaultGray` may stand for, and is painted (8.6.5.6,
/// 8.7.4.5).
fn unshaded(
    job: &Job<'_>,
    (resources, intent): (&Object, Intent),
    object: &Object,
) -> Result<bool, PdfError> {
    let Some(entries) = data::pairs(object) else {
        return Ok(false);
    };
    let family = data::entry(job, object, b"ColorSpace")?;
    if !entries.iter().any(|pair| pair.0 == b"ShadingType")
        || data::name(family.value()) == Some(b"DeviceGray".as_slice())
    {
        return Ok(false);
    }
    // A mesh without a function is turned grey as its vertices are.
    let stays = if matches!(
        *data::entry(job, object, b"Function")?.value(),
        Object::Null
    ) {
        mesh::stays(job, (resources, intent), object)?
    } else {
        shade::stays(job, (&mut Spaces::default(), resources, intent), entries)?
    };
    Ok(stays && readable(shade::paints(job, resources, object))? == Some(true))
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

/// The value of `key` of `entries` of `objects` and `overlay`, resolved; null when missing
/// (7.3.10).
fn listed(
    (objects, overlay): (Objects<'_>, &Overlay),
    entries: &Dictionary,
    key: &[u8],
) -> Result<Object, PdfError> {
    let found = entries.iter().find(|pair| pair.0 == key);
    overlay.direct(objects, found.map_or(Object::Null, |pair| pair.1.clone()))
}

/// Whether `entries` has `key` the name `value`, resolved in `job` (7.3.10).
fn named(
    job: &Job<'_>,
    entries: &Dictionary,
    (key, value): (&[u8], &[u8]),
) -> Result<bool, PdfError> {
    let found = entries.iter().find(|pair| pair.0 == key);
    let read = data::resolve(job, found.map_or(&Object::Null, |pair| &pair.1))?;
    Ok(data::name(read.value()) == Some(value))
}

/// The `ColorSpace` entry `value` of `resources`, which `holder` holds: their named spaces grey,
/// but those it says they keep; what it refers to turned grey once where drawn alike; none for no
/// dictionary (7.3.10, 7.8.3, 8.6.5.6).
fn named_spaces(
    job: &Job<'_>,
    (spaces, resources, intent): (&mut Spaces, &Object, Intent),
    value: &Object,
    holder: Holder<'_, '_>,
) -> Result<Option<Object>, PdfError> {
    let Some(read) = readable(data::resolve(job, value))? else {
        return Ok(None);
    };
    let Object::Dictionary(ref listed) = *read.value() else {
        return Ok(None);
    };
    // `DefaultGray` would stand for the grey written.
    let named = listed.iter().any(|pair| !GRAY.contains(&pair.0.as_slice()));
    let kept = if named {
        holder.keeps(job, (resources, intent))?
    } else {
        Kept::Nothing
    };
    let drawn = (spaces, resources, intent);
    let Object::Reference(id) = *value else {
        return names(job, drawn, (listed, kept), Some(holder));
    };
    let mark = match kept {
        Kept::Defaults => 'd',
        Kept::Named => 'n',
        Kept::Nothing => '-',
    };
    let context = sha256(format!("{} {mark}", rank(intent)).as_bytes());
    holder.shared((id, context), || names(job, drawn, (listed, kept), None))
}

/// The named spaces `listed` of `resources` grey, with their default spaces and `intent`, but
/// those `kept` says they keep; what they refer to turned grey once where drawn alike, where
/// `holder` holds them; none where none changes (7.3.10, 8.6.5.6, 8.7.3.3).
fn names(
    job: &Job<'_>,
    (spaces, resources, intent): (&mut Spaces, &Object, Intent),
    (listed, kept): (&Dictionary, Kept),
    holder: Option<Holder<'_, '_>>,
) -> Result<Option<Object>, PdfError> {
    // Where kept, pattern spaces still turn grey, told by their grey: given directly.
    let sharing = holder.filter(|_found| !matches!(kept, Kept::Named));
    let mut changed = false;
    let mut made = Vec::new();
    for pair in listed {
        let key = pair.0.as_slice();
        if DEFAULTS.contains(&key) {
            if matches!(kept, Kept::Defaults | Kept::Named) && COLOURED.contains(&key) {
                made.push(pair.clone());
            } else {
                changed = true;
            }
            continue;
        }
        let found = shared_space(job, (&mut *spaces, resources, intent), &pair.1, sharing)?;
        // Content selects a pattern space by name, its colour grey (8.7.3.3).
        let first = found
            .as_ref()
            .and_then(data::items)
            .and_then(|items| items.first());
        let patterned = first.and_then(data::name) == Some(b"Pattern".as_slice());
        match found {
            Some(greyed) if patterned || !matches!(kept, Kept::Named) => {
                changed = true;
                made.push((pair.0.clone(), greyed));
            }
            Some(_) | None => made.push(pair.clone()),
        }
    }
    Ok(changed.then_some(Object::Dictionary(made)))
}

/// The colour space `value` grey, as [`space`] gives it, with `resources`' default spaces and
/// `intent`; where it refers to one, turned grey once where drawn alike, where `holder` holds it
/// (7.3.10).
fn shared_space(
    job: &Job<'_>,
    (spaces, resources, intent): (&mut Spaces, &Object, Intent),
    value: &Object,
    holder: Option<Holder<'_, '_>>,
) -> Result<Option<Object>, PdfError> {
    let (Some(found), &Object::Reference(id)) = (holder, value) else {
        return space(job, (spaces, resources, intent), value);
    };
    let scope = scoped(job, resources)?;
    // What the grey depends on beside it: the default spaces and the intent (8.6.5.6, 8.6.5.8).
    let mut text = rank(intent).to_string();
    for key in DEFAULTS {
        text.push(' ');
        match readable(data::named(job, &scope, Category::ColorSpace, key))? {
            Some(Some(given)) => given
                .id()
                .map_or_else(|| given.value().clone(), Object::Reference)
                .syntax(&mut text),
            Some(None) => text.push('-'),
            None => text.push('!'),
        }
    }
    let context = sha256(text.as_bytes());
    found.shared((id, context), || {
        space(job, (spaces, resources, intent), value)
    })
}

/// `result`'s value; none for a part that cannot be read, which stays as it is. Past a limit it
/// fails, as colour would stay.
pub(super) fn readable<T>(result: Result<T, PdfError>) -> Result<Option<T>, PdfError> {
    match result {
        Err(error) if error.code() == ErrorCode::LimitExceeded => Err(error),
        other => kept(other),
    }
}

/// The unit value `tone` as a number, to thousandths.
pub(super) fn real(tone: u16) -> Object {
    match thousandths(tone) {
        0 => Object::Integer(0),
        1000.. => Object::Integer(1),
        _ => Object::Real(decimal(tone).parse().unwrap_or_default()),
    }
}

/// `object`, a dictionary of `role`, with every colour space it holds there grey, and every
/// shading, with `resources`' default spaces and `intent`, a luminosity mask whose backdrop the
/// renderer refuses `None`, as it sets none then, default spaces kept where `holder`, which holds
/// it, says; none when it holds none (11.6.5.2).
fn recolour(
    job: &Job<'_>,
    (spaces, resources, intent): (&mut Spaces, &Object, Intent),
    (object, role): (&Object, Role),
    holder: Holder<'_, '_>,
) -> Result<Option<Object>, PdfError> {
    let Object::Dictionary(ref entries) = *object else {
        return Ok(None);
    };
    let found = if matches!(role, Role::Own) {
        let Some(known) = inferred(job, entries)? else {
            return Ok(None);
        };
        known
    } else {
        role
    };
    if matches!(found, Role::Shading) {
        if !entries.iter().any(|pair| pair.0 == b"ShadingType") {
            return Ok(None);
        }
        let made = shade::shading(job, (spaces, resources, intent), entries)?;
        return Ok(made.map(Object::Dictionary));
    }
    let backdrop = if matches!(found, Role::Mask) {
        match lit(job, (resources, intent), entries) {
            Err(error) if error.code() == ErrorCode::Malformed => {
                return Ok(Some(Object::Name(b"None".to_vec())));
            }
            other => readable(other)?.flatten(),
        }
    } else {
        None
    };
    let drawn = (spaces, resources, intent);
    Ok(recoloured(job, drawn, (entries, backdrop), (found, holder))?.map(Object::Dictionary))
}

/// The dictionary `entries` of `role` with the space of a transparency group's `CS` grey, the
/// named spaces of resources, a luminosity mask's backdrop, read as `backdrop`, and what it holds
/// of roles known, with the default spaces of `resources`, or of `entries` where they are
/// resources, and `intent`, default spaces kept where `holder`, which holds them, says; none when
/// nothing changes (8.6, 8.6.5.6, 11.6.5.2, 11.6.6).
fn recoloured(
    job: &Job<'_>,
    (spaces, resources, intent): (&mut Spaces, &Object, Intent),
    (entries, backdrop): (&Dictionary, Option<[u16; 3]>),
    (role, holder): (Role, Holder<'_, '_>),
) -> Result<Option<Dictionary>, PdfError> {
    let listing = entries.iter().find(|pair| pair.0 == b"ColorSpace");
    let own = match listing {
        Some(pair) => readable(data::resolve(job, &pair.1))?
            .is_some_and(|found| matches!(*found.value(), Object::Dictionary(_))),
        None => false,
    };
    let held = own.then(|| Object::Dictionary(entries.clone()));
    let inner = held.as_ref().unwrap_or(resources);
    let mut changed: Option<Dictionary> = None;
    for (at, pair) in entries.iter().enumerate() {
        let drawn = (&mut *spaces, inner, intent);
        let made = match (role, pair.0.as_slice()) {
            (Role::Group, b"CS") => shared_space(job, drawn, &pair.1, Some(holder))?,
            (Role::Mask, b"BC") => backdrop.map(|tone| Object::Array(vec![real(grey(tone))])),
            (Role::Resources, b"ColorSpace") => named_spaces(job, drawn, &pair.1, holder)?,
            (found, key) => match found.within(key) {
                Some(inside) => recolour(job, drawn, (&pair.1, inside), holder)?,
                None => None,
            },
        };
        if let Some(found) = made
            && let Some(slot) = changed.get_or_insert_with(|| entries.clone()).get_mut(at)
        {
            slot.1 = found;
        }
    }
    Ok(changed)
}

/// `object` with each reference to object `number` in it `copy`.
fn replace(object: &mut Object, number: u32, copy: &Object) {
    match *object {
        Object::Reference(id) if id.number == number => *object = copy.clone(),
        Object::Array(ref mut items) => {
            for item in items {
                replace(item, number, copy);
            }
        }
        Object::Dictionary(ref mut entries) | Object::Stream(ref mut entries, _) => {
            for pair in entries {
                replace(&mut pair.1, number, copy);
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
}

/// Runs `work` on content with `resources` in `job`, painting nothing.
pub(super) fn run_on<T, F>(job: &Job<'_>, resources: &Object, work: F) -> Result<T, PdfError>
where
    F: FnOnce(&mut Run<'_, '_>) -> Result<T, PdfError>,
{
    let mut caches = Caches::default();
    let mut surface = Surface::new(job, Area::default(), None)?;
    let mut run = Run {
        active: Vec::new(),
        caches: &mut caches,
        depth: 0,
        hidden: 0,
        job,
        locked_color: false,
        scope: Rc::new(scoped(job, resources)?),
        state: State::new(Matrix::identity(), Area::default()),
        surface: &mut surface,
    };
    work(&mut run)
}

/// The scope of `resources`.
pub(super) fn scoped(job: &Job<'_>, resources: &Object) -> Result<Scope, PdfError> {
    Ok(Scope::new(data::resolve(job, resources)?))
}

/// The colour space `value` grey, with `resources`' default spaces and `intent`: `DeviceGray`,
/// or that as a pattern's or an `Indexed` space's base, or a `Separation` that paints nothing;
/// none for `DeviceGray` and what cannot be read (8.6.5.6, 8.6.6.3 to 8.6.6.5, 8.7.3.3).
pub(super) fn space(
    job: &Job<'_>,
    (spaces, resources, intent): (&mut Spaces, &Object, Intent),
    value: &Object,
) -> Result<Option<Object>, PdfError> {
    let Some(read) = readable(data::space(job, value))? else {
        return Ok(None);
    };
    let parts = data::items(read.value()).unwrap_or_else(|| slice::from_ref(read.value()));
    let Some(first) = parts.first() else {
        return Ok(None);
    };
    let family = data::resolve(job, first)?;
    let gray = || Object::Name(b"DeviceGray".to_vec());
    match data::name(family.value()) {
        Some(b"DeviceGray") | None => return Ok(None),
        Some(b"Pattern") => {
            let Some(base) = parts.get(1) else {
                return Ok(None);
            };
            if space(job, (&mut *spaces, resources, intent), base)?.is_none() {
                return Ok(None);
            }
            return Ok(Some(Object::Array(vec![
                Object::Name(b"Pattern".to_vec()),
                gray(),
            ])));
        }
        Some(_) => {}
    }
    let scope = scoped(job, resources)?;
    let Some(found) = readable(colour::resolve(job, spaces, &scope, &read))? else {
        return Ok(None);
    };
    if data::name(family.value()) == Some(b"Indexed".as_slice()) {
        let Some(high) = found.highest() else {
            return Ok(None);
        };
        let mut table = Vec::new();
        for index in 0..=high {
            let tone = found.rgb(job, &[Fixed::from_i64(index)], intent)?;
            table.push(fixed::byte(grey(tone)));
        }
        // A higher index clamps to hival, so a trailing run of one grey ends at its start.
        let last = table.last().copied();
        let end = table
            .iter()
            .rposition(|&tone| Some(tone) != last)
            .map_or(0, |at| at.saturating_add(1));
        table.truncate(end.saturating_add(1));
        return Ok(Some(Object::Array(vec![
            Object::Name(b"Indexed".to_vec()),
            gray(),
            Object::Integer(i64::try_from(end).unwrap_or(high)),
            Object::String(table),
        ])));
    }
    if found.marks() {
        return Ok(Some(gray()));
    }
    // One less the tint: it paints nothing, as `None` (8.6.6.4).
    let tint = Object::Dictionary(vec![
        (b"FunctionType".to_vec(), Object::Integer(2)),
        (
            b"Domain".to_vec(),
            Object::Array(vec![Object::Integer(0), Object::Integer(1)]),
        ),
        (b"C0".to_vec(), Object::Array(vec![Object::Integer(1)])),
        (b"C1".to_vec(), Object::Array(vec![Object::Integer(0)])),
        (b"N".to_vec(), Object::Integer(1)),
    ]);
    Ok(Some(Object::Array(vec![
        Object::Name(b"Separation".to_vec()),
        Object::Name(b"None".to_vec()),
        gray(),
        tint,
    ])))
}

/// The colour `values` in `space` grey with `intent`, a number in an array; none where it cannot
/// be read.
pub(super) fn toned(
    job: &Job<'_>,
    (space, intent): (&Space, Intent),
    values: &[Fixed],
) -> Result<Option<Object>, PdfError> {
    let found = readable(space.rgb(job, values, intent))?;
    Ok(found.map(|tone| Object::Array(vec![real(grey(tone))])))
}

/// The unit value `tone` in thousandths, rounded to the nearest.
fn thousandths(tone: u16) -> u32 {
    u32::from(tone)
        .saturating_mul(1000)
        .saturating_add(0x7FFF)
        .checked_div(0xFFFF)
        .unwrap_or_default()
}
