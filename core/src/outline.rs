//! The document outline: bookmarks read and added (ISO 32000-2:2020, 12.3.3), their targets as
//! destinations and actions (12.3.2, 12.6.4.2, 12.6.4.8; RFC 8118, 3).

use alloc::collections::BTreeSet;
use alloc::sync::Arc;
use std::sync::{Mutex, PoisonError};

use crate::annotations::{colour, css, kept, number, numbers};
use crate::metadata::{text, text_string};
use crate::navigation::{AddBookmarkOptions, BookmarkInfo};
use crate::objects::ObjectId;
use crate::overlay::{Dictionary, Object, Overlay};
use crate::page::display::{cropped, decimal, fixed, units};
use crate::page::tree;
use crate::part::{Pages, resolve};
use crate::store::{Objects, Store};
use crate::syntax::{Keyword, Token, Value};
use crate::{ErrorCode, PdfError};

/// A destination's page outside the page tree.
const ASTRAY: &str = "destination page not in the page tree";

/// An item not a dictionary.
const BROKEN: &str = "outline item not a dictionary";

/// An item or root whose `Count` is not its visible items.
const COUNTED: &str = "outline Count wrong";

/// An item reached twice.
const CYCLE: &str = "outline item reached twice";

/// An item direct, not an indirect reference.
const DIRECT: &str = "outline item direct";

/// The destination keys of a fragment, in the order [`aimed`] keeps them (RFC 8118, 3).
const KEYS: [&str; 4] = ["page", "view", "zoom", "nameddest"];

/// A malformed page box, counted as absent.
const UNBOXED: &str = "page box malformed";

/// An item without a `Title` string.
const UNTITLED: &str = "outline item without Title";

/// What a target names.
enum Aim {
    /// A named destination (12.3.2.4).
    Named(Vec<u8>),
    /// Nothing.
    Nowhere,
    /// A page, 1-based, its explicit destination's kind and values after it, positions as RFC
    /// 8118, 3 measures them (12.3.2.2).
    Page(u32, Vec<u8>, Vec<Option<i128>>),
    /// A URI (12.6.4.8).
    Uri(Vec<u8>),
}

/// Objects read to change, each once, by id.
struct Edits(Vec<(ObjectId, Object)>);

impl Edits {
    /// Object `id` as changed so far.
    fn get(&mut self, id: ObjectId) -> Option<&mut Object> {
        self.0
            .iter_mut()
            .find(|entry| entry.0 == id)
            .map(|entry| &mut entry.1)
    }

    /// Object `id` as changed so far, read first; [`ErrorCode::Malformed`] when no dictionary.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for no dictionary; reading, as [`Overlay::resolve`].
    fn load(
        &mut self,
        objects: Objects<'_>,
        overlay: &Overlay,
        id: ObjectId,
    ) -> Result<&mut Object, PdfError> {
        if self.0.iter().all(|entry| entry.0 != id) {
            let found = overlay.resolve(objects, id)?;
            if !matches!(found, Object::Dictionary(_)) {
                return Err(objects.malformed());
            }
            self.0.push((id, found));
        }
        self.get(id).ok_or_else(|| objects.malformed())
    }
}

/// What [`kept`] gave when a page index was first needed, and the index once read.
pub(crate) type Index<'held> = (Option<(u64, bool)>, &'held Mutex<Option<Pages>>);

/// An outline item as read.
#[derive(Clone, Copy, Debug)]
struct Item {
    /// Its first child.
    first: Option<usize>,
    /// Its object.
    id: ObjectId,
    /// Its next sibling.
    next: Option<usize>,
}

/// A level of the outline being read.
struct Level {
    /// The holder's `Count`, where an integer.
    count: Option<i64>,
    /// The holder: an item, or the root.
    holder: Option<usize>,
    /// The last item read at this level.
    last: Option<usize>,
    /// The next item, as its holder or sibling gives it.
    next: Option<Object>,
    /// The holder's object number, where indirect.
    number: Option<u32>,
    /// The items visible were the holder open.
    visible: u64,
}

/// A document's outline as read, and its page index once needed.
#[derive(Debug)]
pub(crate) struct Outline {
    /// The items, depth-first.
    items: Vec<Item>,
    /// The document's changes when read, see [`kept`].
    kept: Option<(u64, bool)>,
    /// The page index, once read.
    pages: Mutex<Option<Pages>>,
    /// The first top-level item.
    top: Option<usize>,
}

impl Outline {
    /// Where item `id` is.
    pub(crate) fn find(&self, id: ObjectId) -> Option<usize> {
        self.items.iter().position(|item| item.id == id)
    }

    /// The first child of item `at`, or for `None` the first top-level item.
    pub(crate) fn first(&self, at: Option<usize>) -> Option<usize> {
        let Some(found) = at else {
            return self.top;
        };
        self.items.get(found)?.first
    }

    /// Whether read since the document of `objects` and `overlay` last changed.
    pub(crate) fn fresh(&self, objects: Objects<'_>, overlay: &Overlay) -> bool {
        self.kept == kept(objects, overlay)
    }

    /// Item `at`'s object and its next sibling.
    pub(crate) fn item(&self, at: usize) -> Option<(ObjectId, Option<usize>)> {
        self.items.get(at).map(|item| (item.id, item.next))
    }
}

/// Adds the bookmark `options` describe under item `parent`, or at the top level, and gives its
/// object; a failure changes nothing (ISO 32000-2:2020, 12.3.3).
///
/// # Errors
///
/// [`ErrorCode::InvalidArgument`] for a colour, target or index not valid, [`ErrorCode::StaleHandle`] for a parent no longer an item, [`ErrorCode::Malformed`] for a catalog or `Outlines` direct, `Outlines` or an item not a dictionary, an item without `Parent`, siblings in a cycle or a damaged object, [`ErrorCode::LimitExceeded`] past a limit, for nesting past the depth limit or once object numbers run out; reading, [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Unsupported`].
pub(crate) fn add(
    objects: Objects<'_>,
    overlay: &Overlay,
    parent: Option<ObjectId>,
    options: &AddBookmarkOptions,
) -> Result<ObjectId, PdfError> {
    let limit = || PdfError::new(ErrorCode::LimitExceeded, objects.operation());
    let mut item = described(objects, overlay, options)?;
    let (Some(catalog_id), mut catalog) = overlay.catalog(objects)? else {
        return Err(objects.malformed());
    };
    let outlines = catalog.get(b"Outlines").unwrap_or(Object::Null);
    let (root, ended) = overlay.ended(objects, outlines)?;
    let Some(root_id) = ended.filter(|_| !matches!(root, Object::Null)) else {
        if !matches!(root, Object::Null) {
            return Err(objects.malformed());
        }
        if options.index.is_some_and(|index| index > 0) {
            return Err(PdfError::new(
                ErrorCode::InvalidArgument,
                objects.operation(),
            ));
        }
        // Both numbers checked and the entries paid first, so that a failure adds nothing.
        let _: u32 = overlay.next().checked_add(2).ok_or_else(limit)?;
        overlay.room(3, objects.operation())?;
        let made = overlay.add(Object::Null, objects.operation())?;
        item.push((b"Parent".to_vec(), Object::Reference(made)));
        let added = overlay.add(Object::Dictionary(item), objects.operation())?;
        let mut made_root = vec![
            (b"First".to_vec(), Object::Reference(added)),
            (b"Last".to_vec(), Object::Reference(added)),
        ];
        if options.open {
            made_root.push((b"Count".to_vec(), Object::Integer(1)));
        }
        overlay.set(made, Object::Dictionary(made_root), objects.operation())?;
        catalog.set(b"Outlines", Some(Object::Reference(made)));
        overlay.set(catalog_id, catalog, objects.operation())?;
        return Ok(added);
    };
    let holder = parent.unwrap_or(root_id);
    let mut edits = Edits(Vec::new());
    let held = edits.load(objects, overlay, holder).map_err(|error| {
        if parent.is_some() && error.code() == ErrorCode::Malformed {
            PdfError::new(ErrorCode::StaleHandle, objects.operation())
        } else {
            error
        }
    })?;
    let (before, after) = placed(objects, overlay, held, options.index)?;
    for sibling in [before, after].into_iter().flatten() {
        let _: &mut Object = edits.load(objects, overlay, sibling)?;
    }
    counted(
        objects,
        overlay,
        &mut edits,
        (holder, root_id),
        options.open,
    )?;
    item.push((b"Parent".to_vec(), Object::Reference(holder)));
    item.extend(before.map(|id| (b"Prev".to_vec(), Object::Reference(id))));
    item.extend(after.map(|id| (b"Next".to_vec(), Object::Reference(id))));
    overlay.room(edits.0.len().saturating_add(1), objects.operation())?;
    let added = overlay.add(Object::Dictionary(item), objects.operation())?;
    let sides: [(_, &[u8], &[u8]); 2] = [(before, b"Next", b"First"), (after, b"Prev", b"Last")];
    for (sibling, link, end) in sides {
        let (id, key) = sibling.map_or((holder, end), |found| (found, link));
        if let Some(object) = edits.get(id) {
            object.set(key, Some(Object::Reference(added)));
        }
    }
    for (id, object) in edits.0 {
        overlay.set(id, object, objects.operation())?;
    }
    Ok(added)
}

/// The `Dest` or `A` entry that goes to the target `text`; none for an empty one
/// (ISO 32000-2:2020, 12.3.2, 12.6.4.2, 12.6.4.8).
///
/// # Errors
///
/// [`ErrorCode::InvalidArgument`] for a target not valid or past the last page; [`ErrorCode::Malformed`] under strict for a malformed page box under a position; reading the page tree, as [`tree::find`]; for a named destination, as [`catalogued`].
pub(crate) fn aim(
    objects: Objects<'_>,
    overlay: &Overlay,
    text: &str,
) -> Result<Option<(Vec<u8>, Object)>, PdfError> {
    let invalid = || PdfError::new(ErrorCode::InvalidArgument, objects.operation());
    Ok(Some(match aimed(text).ok_or_else(invalid)? {
        Aim::Named(name) => {
            let dest = if catalogued(objects, overlay, &name)? {
                Object::Name(name)
            } else {
                Object::String(name)
            };
            (b"Dest".to_vec(), dest)
        }
        Aim::Nowhere => return Ok(None),
        Aim::Page(page, kind, mut values) => {
            let index = u64::from(page.checked_sub(1).ok_or_else(invalid)?);
            let id = tree::find(objects, overlay, index)?.ok_or_else(invalid)?;
            let bad = || objects.deviation("7.7.3.3", UNBOXED, Some(id.number), None);
            let page_box = || cropped(objects, overlay, &Object::Reference(id), bad);
            moved(&kind, &mut values, page_box, true)?;
            let mut destination = vec![Object::Reference(id), Object::Name(kind)];
            destination.extend(
                values
                    .into_iter()
                    .map(|value| value.map_or(Object::Null, number)),
            );
            (b"Dest".to_vec(), Object::Array(destination))
        }
        Aim::Uri(uri) => (
            b"A".to_vec(),
            Object::Dictionary(vec![
                (b"S".to_vec(), Object::Name(b"URI".to_vec())),
                (b"URI".to_vec(), Object::String(uri)),
            ]),
        ),
    }))
}

/// The target `text` names; `None` when not valid: empty, `#` and RFC 8118 fragment of a page,
/// with `view` or `zoom`, or of `nameddest`, or an absolute URI other than `javascript:`.
fn aimed(text: &str) -> Option<Aim> {
    if text.is_empty() {
        return Some(Aim::Nowhere);
    }
    let Some(fragment) = text.strip_prefix('#') else {
        let (scheme, _) = text.split_once(':')?;
        let mut characters = scheme.chars();
        let valid = characters
            .next()
            .is_some_and(|first| first.is_ascii_alphabetic())
            && characters.all(|other| other.is_ascii_alphanumeric() || "+-.".contains(other))
            && !scheme.eq_ignore_ascii_case("javascript")
            && text.bytes().all(|byte| byte.is_ascii_graphic());
        return valid.then(|| Aim::Uri(text.as_bytes().to_vec()));
    };
    let mut found = [None; 4];
    for parameter in fragment.split('&') {
        let (key, value) = parameter.split_once('=')?;
        let slot = found.get_mut(KEYS.iter().position(|known| *known == key)?)?;
        if slot.replace(value).is_some() {
            return None;
        }
    }
    match found {
        [None, None, None, Some(name)] if !name.is_empty() => Some(Aim::Named(decoded(name)?)),
        [Some(digits), view, zoom, None] => {
            let page = digits
                .bytes()
                .all(|byte| byte.is_ascii_digit())
                .then(|| digits.parse().ok())
                .flatten()?;
            let (kind, values) = match (view, zoom) {
                (None, None) => (b"XYZ".to_vec(), vec![None; 3]),
                (Some(shown), None) => viewed(shown)?,
                (None, Some(shown)) => zoomed(shown)?,
                (Some(_), Some(_)) => return None,
            };
            Some(Aim::Page(page, kind, values))
        }
        _ => None,
    }
}

/// Whether the catalog's `Dests` dictionary holds `name` and its `Dests` name tree does not, as a
/// value not null; of `Dests` only `name` is read (ISO 32000-2:2020, 7.3.9, 7.3.10, 7.9.6,
/// 12.3.2.4).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a catalog not a dictionary; reading, as [`Overlay::direct`] and [`resolve`].
fn catalogued(objects: Objects<'_>, overlay: &Overlay, name: &[u8]) -> Result<bool, PdfError> {
    let (_, catalog) = overlay.catalog(objects)?;
    let held = |value: Option<Object>| {
        overlay
            .direct(objects, value.unwrap_or(Object::Null))
            .map(|found| !matches!(found, Object::Null))
    };
    let mut dests = catalog.get(b"Dests").unwrap_or(Object::Null);
    for _ in 0..=objects.depth_limit() {
        let Object::Reference(id) = dests else {
            return Ok(matches!(dests, Object::Dictionary(_))
                && held(dests.get(name))?
                && !held(resolve(objects, (overlay, &catalog), vec![name.to_vec()])?.find(name))?);
        };
        dests = match overlay.get_entries(objects, id.number, &[name])? {
            Some((generation, found)) if generation == id.generation => found,
            Some(_) => Object::Null,
            None => {
                let numbered = |error: PdfError| error.in_object(id.number);
                // A stream's dictionary is followed by `stream`; none is packed (7.3.8, 7.5.7).
                let (value, stream) = match objects.located(id).map_err(numbered)? {
                    Some(mut reader) => (
                        reader.value(objects.depth_limit()).map_err(numbered)?,
                        reader.next_token().map_err(numbered)?
                            == Some(Token::Keyword(Keyword::Stream)),
                    ),
                    None => (objects.resolve(id)?, false),
                };
                match value {
                    Value::Dictionary(at) if !stream => Object::Dictionary(
                        objects
                            .owned_entry(id, at, name)
                            .map_err(numbered)?
                            .map(|found| (name.to_vec(), found))
                            .into_iter()
                            .collect(),
                    ),
                    Value::Reference(next) => Object::Reference(next),
                    Value::Array(_)
                    | Value::Boolean(_)
                    | Value::Dictionary(_)
                    | Value::Integer(_)
                    | Value::Name(_)
                    | Value::Null
                    | Value::Real(_)
                    | Value::String(_) => Object::Null,
                }
            }
        };
    }
    Err(PdfError::unended(objects.operation()))
}

/// The `Count` of `object`, where an integer.
///
/// # Errors
///
/// Reading, as [`Overlay::entry`].
fn count(
    objects: Objects<'_>,
    overlay: &Overlay,
    object: &Object,
) -> Result<Option<i64>, PdfError> {
    let found = overlay.entry(objects, object, b"Count")?;
    Ok(if let Object::Integer(value) = found {
        Some(value)
    } else {
        None
    })
}

/// Updates the `Count`s from `holder` up its `Parent`s to `root` for one item more under it, as
/// far as visible (ISO 32000-2:2020, 12.3.3 Tables 151 and 153).
///
/// A root without `Count` gets one when the item is `open` or visible under an item.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for one not a dictionary or an item without `Parent`, [`ErrorCode::LimitExceeded`] for a `Count` past an integer or the new item nested past the depth limit; reading, as [`Overlay::resolve`].
fn counted(
    objects: Objects<'_>,
    overlay: &Overlay,
    edits: &mut Edits,
    (holder, root): (ObjectId, ObjectId),
    open: bool,
) -> Result<(), PdfError> {
    let limit = || PdfError::new(ErrorCode::LimitExceeded, objects.operation());
    let mut more = true;
    let mut at = holder;
    // The new item and each item above it count against the depth limit.
    for _ in 0..objects.depth_limit() {
        let node = if more {
            edits.load(objects, overlay, at)?.clone()
        } else {
            overlay.resolve(objects, at)?
        };
        let found = count(objects, overlay, &node)?;
        if at == root {
            let value = match found {
                Some(old) if more => old.checked_add(1),
                None if open || (more && holder != root) => visible(objects, overlay, &node)?
                    .and_then(|total| total.checked_add(i64::from(more))),
                _ => return Ok(()),
            };
            let changed = Some(Object::Integer(value.ok_or_else(limit)?));
            edits.load(objects, overlay, root)?.set(b"Count", changed);
            return Ok(());
        }
        if more {
            // An item's Count is negative when closed.
            let value;
            (value, more) = match found {
                Some(old) if old >= 0 => (old.checked_add(1), true),
                Some(old) => (old.checked_sub(1), false),
                None => (Some(-1), false),
            };
            let changed = Some(Object::Integer(value.ok_or_else(limit)?));
            edits.load(objects, overlay, at)?.set(b"Count", changed);
        }
        let Some(Object::Reference(parent)) = node.get(b"Parent") else {
            return Err(objects.malformed());
        };
        at = parent;
    }
    Err(limit())
}

/// `text` with each `%` and two hexadecimal digits decoded; `None` for a `%` without them
/// (RFC 3986, 2.1).
fn decoded(text: &str) -> Option<Vec<u8>> {
    let digit = |found: Option<u8>| char::from(found?).to_digit(16);
    let mut bytes = text.bytes();
    let mut decoded = Vec::new();
    while let Some(byte) = bytes.next() {
        decoded.push(if byte == b'%' {
            let high = digit(bytes.next())?;
            u8::try_from(high.checked_mul(16)?.checked_add(digit(bytes.next())?)?).ok()?
        } else {
            byte
        });
    }
    Some(decoded)
}

/// The outline item `options` describe, without its place.
///
/// # Errors
///
/// [`ErrorCode::InvalidArgument`] for a colour or target not valid or past the last page; [`ErrorCode::Malformed`] under strict for a malformed page box under a position; reading the page tree, as [`tree::find`]; for a named destination, as [`catalogued`].
fn described(
    objects: Objects<'_>,
    overlay: &Overlay,
    options: &AddBookmarkOptions,
) -> Result<Dictionary, PdfError> {
    let invalid = || PdfError::new(ErrorCode::InvalidArgument, objects.operation());
    let color = if options.color.is_empty() {
        None
    } else {
        Some(
            colour(&options.color)
                .filter(|found| found.len() == 3)
                .ok_or_else(invalid)?,
        )
    };
    let mut item = vec![(
        b"Title".to_vec(),
        Object::String(text_string(&options.title)),
    )];
    item.extend(aim(objects, overlay, &options.target)?);
    if options.open {
        item.push((b"Count".to_vec(), Object::Integer(0)));
    }
    if let Some(found) = color {
        let components = found.into_iter().map(number).collect();
        item.push((b"C".to_vec(), Object::Array(components)));
    }
    let flags = i64::from(options.italic) | i64::from(options.bold).wrapping_shl(1);
    if flags != 0 {
        item.push((b"F".to_vec(), Object::Integer(flags)));
    }
    Ok(item)
}

/// The explicit destination `items` as a fragment: `#page=`, then `view` or `zoom` as RFC 8118,
/// 3 gives them, nulls left out, positions from the top-left of the page's crop box.
///
/// Pages are numbered by `index` while the document has not changed since it was made.
///
/// A page outside the page tree gives none and a malformed page box counts as absent, each
/// recording a deviation (ISO 32000-2:2020, 7.7.3.3, 12.3.2.2).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] under strict for either; as [`Pages::read`]; reading, as [`Overlay::direct`].
fn explicit(
    (objects, store): (Objects<'_>, &Arc<Store>),
    overlay: &Overlay,
    destination: Vec<Object>,
    cache: Option<Index<'_>>,
) -> Result<String, PdfError> {
    let mut items = destination.into_iter();
    let Some(Object::Reference(page)) = items.next() else {
        return Ok(String::new());
    };
    let index =
        if let Some((_, kept_pages)) = cache.filter(|found| found.0 == kept(objects, overlay)) {
            objects.ensure_free()?;
            let mut pages = kept_pages.lock().unwrap_or_else(PoisonError::into_inner);
            if pages.is_none() {
                *pages = Some(Pages::read(objects, overlay, store)?);
            }
            pages.as_ref().and_then(|held| held.page(page.number))
        } else {
            Pages::read(objects, overlay, store)?.page(page.number)
        };
    let Some(shown) = index.and_then(|found| found.checked_add(1)) else {
        objects.deviation("12.3.2.2", ASTRAY, Some(page.number), None)?;
        return Ok(String::new());
    };
    let mut fragment = format!("#page={shown}");
    let Object::Name(kind) = overlay.direct(objects, items.next().unwrap_or(Object::Null))? else {
        return Ok(fragment);
    };
    let mut values = Vec::new();
    for item in items.take(4) {
        values.push(units(&overlay.direct(objects, item)?));
    }
    let bad = || objects.deviation("7.7.3.3", UNBOXED, Some(page.number), None);
    let page_box = || cropped(objects, overlay, &Object::Reference(page), bad);
    moved(&kind, &mut values, page_box, false)?;
    // The first `count` values, each after a comma; `None` when one is missing.
    let listed = |count: usize| {
        values
            .get(..count)?
            .iter()
            .map(|value| value.map(|found| format!(",{}", decimal(found))))
            .collect::<Option<String>>()
    };
    let view = match kind.as_slice() {
        b"Fit" | b"FitB" => Some(String::new()),
        b"FitH" | b"FitV" | b"FitBH" | b"FitBV" => Some(listed(1).unwrap_or_default()),
        b"FitR" => listed(4),
        b"XYZ" => {
            let [left, top, zoom] = [0, 1, 2].map(|at| values.get(at).copied().flatten());
            if left.is_some() || top.is_some() || zoom.is_some() {
                let scale = zoom
                    .unwrap_or_default()
                    .checked_mul(100)
                    .unwrap_or_default();
                fragment.push_str("&zoom=");
                fragment.push_str(&decimal(scale));
                if left.is_some() && top.is_some() {
                    fragment.push_str(&listed(2).unwrap_or_default());
                }
            }
            None
        }
        _ => None,
    };
    if let Some(arguments) = view {
        fragment.push_str("&view=");
        fragment.push_str(&String::from_utf8_lossy(&kind));
        fragment.push_str(&arguments);
    }
    Ok(fragment)
}

/// The bookmark item `id` describes. Pages are numbered by `outline`'s page index while it is
/// fresh (ISO 32000-2:2020, 12.3.3).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] under strict for a malformed page box under a position or a destination's page outside the page tree, as [`Pages::read`] or for a damaged object; [`ErrorCode::LimitExceeded`] past a limit; reading, [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Unsupported`].
pub(crate) fn info(
    (objects, store): (Objects<'_>, &Arc<Store>),
    overlay: &Overlay,
    id: ObjectId,
    outline: Option<&Outline>,
) -> Result<BookmarkInfo, PdfError> {
    let item = overlay.direct(objects, Object::Reference(id))?;
    let title = if let Object::String(bytes) = overlay.entry(objects, &item, b"Title")? {
        text(&bytes)
    } else {
        String::new()
    };
    let open = count(objects, overlay, &item)?.is_some_and(|found| found >= 0);
    let flags = if let Object::Integer(found) = overlay.entry(objects, &item, b"F")? {
        found
    } else {
        0
    };
    let color = numbers(objects, overlay, item.get(b"C"))?
        .filter(|found| found.len() == 3)
        .map_or_else(String::new, |found| css(&found));
    let index = outline.map(|held| (held.kept, &held.pages));
    let target = target((objects, store), overlay, &item, index)?;
    Ok(BookmarkInfo {
        bold: flags & 2 != 0,
        color,
        italic: flags & 1 != 0,
        open,
        target,
        title,
    })
}

/// Moves the values after a destination's `kind` into RFC 8118, 3's space, or `back`.
///
/// That space measures points down and to the right from the top-left corner of the crop box
/// `page_box` gives, read only for a value to move (ISO 32000-2:2020, 12.3.2.2). A value out of
/// range becomes null.
///
/// # Errors
///
/// As `page_box`.
fn moved(
    kind: &[u8],
    values: &mut [Option<i128>],
    page_box: impl FnOnce() -> Result<[i128; 4], PdfError>,
    back: bool,
) -> Result<(), PdfError> {
    let across: &[bool] = match kind {
        b"XYZ" => &[true, false],
        b"FitH" | b"FitBH" => &[false],
        b"FitV" | b"FitBV" => &[true],
        b"FitR" => &[true, false, true, false],
        _ => &[],
    };
    if values.iter().zip(across).all(|(value, _)| value.is_none()) {
        return Ok(());
    }
    let [left, _, _, top] = page_box()?;
    for (value, &horizontal) in values.iter_mut().zip(across) {
        *value = value.and_then(|found| match (horizontal, back) {
            (true, true) => found.checked_add(left),
            (true, false) => found.checked_sub(left),
            (false, _) => top.checked_sub(found),
        });
    }
    Ok(())
}

/// The number `text` gives, decimal digits with an optional `-` and `.`, in fixed point.
fn parsed(text: &str) -> Option<i128> {
    let digits = text.strip_prefix('-').unwrap_or(text);
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    let valid = !(whole.is_empty() && fraction.is_empty())
        && whole
            .bytes()
            .chain(fraction.bytes())
            .all(|byte| byte.is_ascii_digit());
    valid.then(|| fixed(text.parse().ok()?)).flatten()
}

/// Where among the children of `holder` an item goes at `index`, `None` last: the items before and
/// after it; past the count is [`ErrorCode::InvalidArgument`].
///
/// # Errors
///
/// [`ErrorCode::InvalidArgument`] past the count, [`ErrorCode::Malformed`] for siblings in a cycle; reading, as [`Overlay::resolve`].
fn placed(
    objects: Objects<'_>,
    overlay: &Overlay,
    holder: &Object,
    index: Option<u32>,
) -> Result<(Option<ObjectId>, Option<ObjectId>), PdfError> {
    let reference = |value: Option<Object>| {
        if let Some(Object::Reference(id)) = value {
            Some(id)
        } else {
            None
        }
    };
    if index.is_none()
        && let Some(last) = reference(holder.get(b"Last"))
    {
        return Ok((Some(last), None));
    }
    let (mut before, mut after) = (None, reference(holder.get(b"First")));
    let mut left = index;
    let mut seen = BTreeSet::new();
    while left != Some(0) {
        let Some(at) = after else {
            if index.is_some() {
                return Err(PdfError::new(
                    ErrorCode::InvalidArgument,
                    objects.operation(),
                ));
            }
            break;
        };
        if !seen.insert(at.number) {
            return Err(objects.malformed());
        }
        before = Some(at);
        after = reference(overlay.resolve(objects, at)?.get(b"Next"));
        left = left.map(|count| count.saturating_sub(1));
    }
    Ok((before, after))
}

/// The outline of the document of `objects` and `overlay`, each item once.
///
/// An item reached twice, not an indirect dictionary or without a `Title`, or a `Count` other than
/// the items visible, records a deviation; the walk ends at the first two (ISO 32000-2:2020,
/// 12.3.3).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for those under strict or a damaged object, [`ErrorCode::LimitExceeded`] for nesting past the depth limit or past a limit; reading, [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Unsupported`].
pub(crate) fn read(objects: Objects<'_>, overlay: &Overlay) -> Result<Outline, PdfError> {
    let mut outline = Outline {
        items: Vec::new(),
        kept: kept(objects, overlay),
        pages: Mutex::new(None),
        top: None,
    };
    let catalog = overlay.catalog(objects)?.1;
    let (root, root_id) =
        overlay.ended(objects, catalog.get(b"Outlines").unwrap_or(Object::Null))?;
    let mut seen: BTreeSet<u32> = root_id.map(|id| id.number).into_iter().collect();
    let depth = usize::try_from(objects.depth_limit()).unwrap_or(usize::MAX);
    let mut stack = vec![Level {
        count: count(objects, overlay, &root)?,
        holder: None,
        last: None,
        next: root.get(b"First"),
        number: root_id.map(|id| id.number),
        visible: 0,
    }];
    while let Some(level) = stack.last_mut() {
        let Some(held) = level.next.take() else {
            let Some(done) = stack.pop() else {
                break;
            };
            let open = done.count.is_some_and(|found| found >= 0);
            if done.count.is_some_and(|found| {
                found.unsigned_abs() != done.visible || (done.holder.is_none() && !open)
            }) {
                objects.deviation("12.3.3", COUNTED, done.number, None)?;
            }
            if open && let Some(up) = stack.last_mut() {
                up.visible = up.visible.saturating_add(done.visible);
            }
            continue;
        };
        if matches!(held, Object::Null) {
            continue;
        }
        let Object::Reference(id) = held else {
            objects.deviation("12.3.3", DIRECT, level.number, None)?;
            continue;
        };
        if !seen.insert(id.number) {
            objects.deviation("12.3.3", CYCLE, Some(id.number), None)?;
            continue;
        }
        let item = overlay.direct(objects, held)?;
        if !matches!(item, Object::Dictionary(_)) {
            objects.deviation("12.3.3", BROKEN, Some(id.number), None)?;
            continue;
        }
        if !matches!(overlay.entry(objects, &item, b"Title")?, Object::String(_)) {
            objects.deviation("12.3.3", UNTITLED, Some(id.number), None)?;
        }
        let at = outline.items.len();
        outline.items.push(Item {
            first: None,
            id,
            next: None,
        });
        let link = match (level.last, level.holder) {
            (Some(before), _) => outline.items.get_mut(before).map(|found| &mut found.next),
            (None, Some(holder)) => outline.items.get_mut(holder).map(|found| &mut found.first),
            (None, None) => Some(&mut outline.top),
        };
        if let Some(slot) = link {
            *slot = Some(at);
        }
        level.last = Some(at);
        level.visible = level.visible.saturating_add(1);
        level.next = item.get(b"Next");
        if stack.len() > depth {
            return Err(PdfError::new(ErrorCode::LimitExceeded, objects.operation()));
        }
        stack.push(Level {
            count: count(objects, overlay, &item)?,
            holder: Some(at),
            last: None,
            next: item.get(b"First"),
            number: Some(id.number),
            visible: 0,
        });
    }
    Ok(outline)
}

/// The target of the outline item or link `item`: its `Dest`, else its `GoTo` or `URI` action;
/// empty for none or another (ISO 32000-2:2020, 12.3.2, 12.3.3, 12.6.4.2, 12.6.4.8).
///
/// Pages are numbered as [`explicit`] numbers them.
///
/// # Errors
///
/// As [`explicit`].
pub(crate) fn target(
    (objects, store): (Objects<'_>, &Arc<Store>),
    overlay: &Overlay,
    item: &Object,
    index: Option<Index<'_>>,
) -> Result<String, PdfError> {
    let mut destination = overlay.entry(objects, item, b"Dest")?;
    if matches!(destination, Object::Null) {
        let action = overlay.entry(objects, item, b"A")?;
        let Object::Name(kind) = overlay.entry(objects, &action, b"S")? else {
            return Ok(String::new());
        };
        match kind.as_slice() {
            b"GoTo" => destination = overlay.entry(objects, &action, b"D")?,
            b"URI" => {
                let uri = overlay.entry(objects, &action, b"URI")?;
                return Ok(if let Object::String(bytes) = uri {
                    String::from_utf8_lossy(&bytes).into_owned()
                } else {
                    String::new()
                });
            }
            _ => return Ok(String::new()),
        }
    }
    if let Object::Array(items) = destination {
        return explicit((objects, store), overlay, items, index);
    }
    let (Object::Name(name) | Object::String(name)) = destination else {
        return Ok(String::new());
    };
    let mut fragment = String::from("#nameddest=");
    for byte in name {
        if byte.is_ascii_graphic() && !b"%&=#".contains(&byte) {
            fragment.push(char::from(byte));
        } else {
            fragment.push('%');
            for digit in [byte >> 4_u32, byte & 0x0F] {
                fragment.extend(
                    char::from_digit(u32::from(digit), 16).map(|found| found.to_ascii_uppercase()),
                );
            }
        }
    }
    Ok(fragment)
}

/// The explicit destination's kind and values after it for `view=` `text`: `Fit` or `FitB`;
/// `FitH`, `FitV`, `FitBH` or `FitBV` and a number or none; `FitR` and four (ISO 32000-2:2020,
/// 12.3.2.2).
fn viewed(text: &str) -> Option<(Vec<u8>, Vec<Option<i128>>)> {
    let mut parts = text.split(',');
    let kind = parts.next()?;
    let mut values = parts
        .map(|part| parsed(part).map(Some))
        .collect::<Option<Vec<_>>>()?;
    let most = match kind {
        "Fit" | "FitB" => 0,
        "FitH" | "FitV" | "FitBH" | "FitBV" => 1,
        "FitR" if values.len() == 4 => 4,
        _ => return None,
    };
    if values.len() > most {
        return None;
    }
    values.resize(most, None);
    Some((kind.as_bytes().to_vec(), values))
}

/// The items visible in the outline `root`: each top-level item, and of one open its `Count`; the
/// walk ends at an item met again (ISO 32000-2:2020, 12.3.3).
///
/// # Errors
///
/// Reading, as [`Overlay::resolve`].
fn visible(
    objects: Objects<'_>,
    overlay: &Overlay,
    root: &Object,
) -> Result<Option<i64>, PdfError> {
    let mut total = Some(0_i64);
    let mut seen = BTreeSet::new();
    let mut next = root.get(b"First");
    while let Some(Object::Reference(id)) = next {
        if !seen.insert(id.number) {
            break;
        }
        let item = overlay.resolve(objects, id)?;
        let shown = count(objects, overlay, &item)?.unwrap_or_default().max(0);
        total = total.and_then(|sum| sum.checked_add(shown)?.checked_add(1));
        next = item.get(b"Next");
    }
    Ok(total)
}

/// The explicit destination's kind and values after it for `zoom=` `text`: a percentage, and a
/// left and top or none (ISO 32000-2:2020, 12.3.2.2).
fn zoomed(text: &str) -> Option<(Vec<u8>, Vec<Option<i128>>)> {
    let values = text.split(',').map(parsed).collect::<Option<Vec<i128>>>()?;
    let (scale, left, top) = match *values.as_slice() {
        [scale] => (scale, None, None),
        [scale, left, top] => (scale, Some(left), Some(top)),
        _ => return None,
    };
    Some((
        b"XYZ".to_vec(),
        vec![left, top, Some(scale.checked_div(100)?)],
    ))
}
