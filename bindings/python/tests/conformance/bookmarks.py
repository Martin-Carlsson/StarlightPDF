"""The bookmarks cases: bookmarks added, pages inserted, saved and read back.

ISO 32000-2:2020, 12.3.3; RFC 8118, 3.
"""

from __future__ import annotations

from typing import TYPE_CHECKING, NamedTuple, TypedDict

import starlightpdf

from conformance import (
    U32,
    Name,
    Obj,
    Ref,
    entry,
    integer,
    number,
    open_document,
    reopen,
    resolve,
    source,
    twice,
)

if TYPE_CHECKING:
    from collections.abc import Callable

# Most bookmarks a case lists: past them the library missed a cycle.
MOST = 10_000
FLAGS = {"open", "bold", "italic"}
# The calls `closed=` names.
CALLS = {"add", "bookmarks", "children", "info", "next"}


class BookmarkOptions(TypedDict, total=False):
    """The add options a step gives; the others keep the binding's defaults."""

    bold: bool
    color: str
    index: int
    italic: bool
    open: bool
    target: str
    title: str


class Add(NamedTuple):
    """`add …`: under the bookmark the `parent`-th add gave, 1-based, or at the top.

    0 is the document's first bookmark.
    """

    parent: int | None
    options: BookmarkOptions


class Insert(NamedTuple):
    """`insert=<corpus>@<index>`: inserted before page index `before`."""

    path: str
    before: int


class Saved(NamedTuple):
    """`saved`: saved twice and reopened."""


Step = Add | Insert | Saved


class Request(NamedTuple):
    """The steps of a case, its open options, `object=` and `closed=`, if any."""

    steps: list[Step]
    given: dict[str, str]
    path: str | None
    closing: str | None


def added(step: str, adds: int) -> Add:
    """Read the `add` step `step`, the `adds`-th."""
    word, *words = step.split(" ")
    if word != "add":
        msg = f"bad step {step!r}"
        raise ValueError(msg)
    options = BookmarkOptions()
    parent = None
    seen: set[str] = set()
    for word in words:
        key, equals, value = word.partition("=")
        if key in seen or (key in FLAGS) == bool(equals):
            msg = f"bad add {word!r}"
            raise ValueError(msg)
        seen.add(key)
        if key != "parent":
            option(options, key, value)
        elif 0 <= integer(value) < adds:
            parent = integer(value)
        else:
            msg = f"bad add {word!r}"
            raise ValueError(msg)
    return Add(parent, options)


def option(options: BookmarkOptions, key: str, value: str) -> None:
    """Set the add option `key` to `value`."""
    match key:
        case "title":
            options["title"] = value
        case "target":
            options["target"] = value
        case "color":
            options["color"] = value
        case "index":
            options["index"] = integer(value, U32)
        case "open":
            options["open"] = True
        case "bold":
            options["bold"] = True
        case "italic":
            options["italic"] = True
        case _:
            msg = f"bad add key {key!r}"
            raise ValueError(msg)


def parsed(steps: list[str]) -> Request:
    """Read the steps of a case."""
    request = Request([], {}, None, None)
    seen: set[str] = set()
    adds = 0
    for step in steps:
        if request.path is not None:
            msg = "object= comes last"
            raise ValueError(msg)
        if step == "add" or step.startswith("add "):
            adds += 1
            request.steps.append(added(step, adds))
            continue
        key = step.partition("=")[0]
        if key in seen and key not in {"insert", "saved"}:
            msg = f"repeated {key}"
            raise ValueError(msg)
        seen.add(key)
        request = setting(request, step)
    return request


def setting(request: Request, step: str) -> Request:
    """Take the step `step`, not an add, into `request`."""
    key, equals, value = step.partition("=")
    if step == "saved":
        request.steps.append(Saved())
    elif step == "strict":
        request.given["strict"] = ""
    elif key == "depth_limit" and equals:
        request.given["depth_limit"] = str(integer(value))
    elif key == "insert" and not value.startswith("@") and "@" in value:
        at, _, index = value.rpartition("@")
        request.steps.append(Insert(at, integer(index, U32)))
    elif key == "object" and value:
        request = request._replace(path=value)
    elif key == "closed" and value in CALLS:
        request = request._replace(closing=value)
    else:
        msg = f"bad step {step!r}"
        raise ValueError(msg)
    return request


def bookmarks(kind: str, args: list[str]) -> str:
    """Run the steps after the path first in `args`; list the bookmarks.

    `-` is a new document. A failed add must leave `has_changes` as it was.
    `parent=` may name a bookmark of the document before a save.
    """
    path, *steps = args
    request = parsed(steps)
    given = request.given
    document = (
        created(given) if path == "-" else open_document(source(kind, path), given)
    )
    closing = request.closing
    made: list[starlightpdf.Bookmark] = []
    for step in request.steps:
        match step:
            case Add(parent, options):
                under = mark(document, made, parent)
                if closing == "add":
                    return shut_add(document, under, options)
                made.append(add(document, under, options))
            case Insert(at, index):
                inserted = open_document(source(kind, at), {})
                document.insert_pages(inserted, index=index)
            case Saved():
                document = reopen(twice(document, {}), given)
    if request.path is not None:
        return destination(document, request.path)
    return listed(document, closing)


def mark(
    document: starlightpdf.Document,
    made: list[starlightpdf.Bookmark],
    parent: int | None,
) -> starlightpdf.Bookmark | None:
    """Return the bookmark `parent=` names: the `parent`-th added, 0 the first."""
    if parent is None:
        return None
    if parent == 0:
        return next(document.bookmarks)
    return made[parent - 1]


def created(given: dict[str, str]) -> starlightpdf.Document:
    """Create a document with the limit `given`, if any."""
    if "depth_limit" in given:
        limit = integer(given["depth_limit"])
        return starlightpdf.Document.create(
            starlightpdf.ResourcePolicy(depth_limit=limit)
        )
    return starlightpdf.Document.create()


def add(
    document: starlightpdf.Document,
    under: starlightpdf.Bookmark | None,
    options: BookmarkOptions,
) -> starlightpdf.Bookmark:
    """Add a bookmark under `under`, or at the top level."""
    changed = document.has_changes
    try:
        return document.add_bookmark(under, **options)
    except starlightpdf.PdfError as error:
        if document.has_changes != changed:
            msg = f"failing with {error.code}, the add changed has_changes"
            raise ValueError(msg) from error
        raise


def shown(depth: int, info: starlightpdf.BookmarkInfo) -> str:
    """`<depth>:<title>:<target>`, then ` open`, ` bold`, ` italic`, ` color=`."""
    line = f"{depth}:{info.title}:{info.target}"
    flags = ((info.open, " open"), (info.bold, " bold"), (info.italic, " italic"))
    line += "".join(word for is_set, word in flags if is_set)
    return f"{line} color={info.color}" if info.color else line


def shut_add(
    document: starlightpdf.Document,
    under: starlightpdf.Bookmark | None,
    options: BookmarkOptions,
) -> str:
    """Close `document`, then add a bookmark as `shut` does."""
    return shut(document, lambda: document.add_bookmark(under, **options))


def shut_bookmark(
    document: starlightpdf.Document,
    bookmark: starlightpdf.Bookmark,
    call: str,
) -> str:
    """Close `document`, then read `bookmark`'s `info` or `children` as `shut`."""
    if call == "info":
        return shut(document, lambda: bookmark.info)
    return shut(document, lambda: bookmark.children)


def shut(document: starlightpdf.Document, call: Callable[[], object]) -> str:
    """Close `document`, then give `ok` or the code `call` fails with."""
    document.close()
    try:
        call()
    except starlightpdf.PdfError as error:
        return error.code
    return "ok"


def listed(document: starlightpdf.Document, closing: str | None) -> str:
    """Each bookmark depth-first, ` | `-joined, `-` for none, then the warnings.

    With `closing`, the document closes right before that call, giving `shut`.
    """
    found: list[str] = []
    if closing == "bookmarks":
        return shut(document, lambda: document.bookmarks)
    levels = [document.bookmarks]
    while levels:
        level = levels[-1]
        if closing == "next":
            return shut(document, level.__next__)
        bookmark = next(level, None)
        if bookmark is None:
            levels.pop()
            continue
        if len(found) >= MOST:
            msg = f"more than {MOST} bookmarks"
            raise ValueError(msg)
        if closing in {"info", "children"}:
            return shut_bookmark(document, bookmark, closing)
        found.append(shown(len(levels) - 1, bookmark.info))
        levels.append(bookmark.children)
    value = " | ".join(found) or "-"
    clauses = [deviation.clause for deviation in document.warnings]
    return f"{value} warnings={';'.join(clauses)}" if clauses else value


def destination(document: starlightpdf.Document, path: str) -> str:
    """Show the array or number `path` reaches from the catalog.

    Past a missing last key it is null (7.3.9); a page in an array is
    `page=N` (12.3.2.2).
    """
    pages = {}
    for index in range(document.page_count):
        found = document.page(index=index).id
        pages[found.number, found.generation] = index + 1
    catalog = document.catalog
    value: Obj | None = Ref(catalog.number, catalog.generation)
    steps = path.split("/")
    for at, step in enumerate(steps, 1):
        held = resolve(document, value)
        if isinstance(held, list):
            fits = step.isdigit() and int(step) < len(held)
            value = held[int(step)] if fits else None
        else:
            value = entry(held, step)
        if value is None and at == len(steps):
            return "null"
        if value is None:
            msg = f"path {path} misses {step}"
            raise ValueError(msg)
    items = resolve(document, value)
    if isinstance(items, str):
        return word(items, pages)
    if not isinstance(items, list):
        msg = f"path {path} reaches no array or number"
        raise TypeError(msg)
    return f"[{' '.join(word(item, pages) for item in items)}]"


def word(item: Obj, pages: dict[tuple[int, int], int]) -> str:
    """Show a destination's `item`: a page of `pages` as `page=N`, else as itself."""
    if isinstance(item, Ref) and (item.number, item.generation) in pages:
        return f"page={pages[item.number, item.generation]}"
    if isinstance(item, Name):
        return f"/{item.value}"
    if item == "null":
        return item
    if isinstance(item, str):
        return number(float(item))
    msg = "a destination holds what the runner cannot show"
    raise TypeError(msg)
