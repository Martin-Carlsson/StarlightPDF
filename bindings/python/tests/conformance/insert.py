"""The insert_pages cases: pages of one document inserted into another.

ISO 32000-2:2020, 7.7.3.2, 7.7.3.4, 12.3.2.2 and 12.3.2.4.
"""

from __future__ import annotations

import re
from typing import TypedDict

import starlightpdf

from conformance import (
    U32,
    Name,
    Obj,
    Ref,
    as_id,
    entry,
    integer,
    integers,
    number,
    object_at,
    open_document,
    parse,
    policy_of,
    reopen,
    resolve,
    source,
    stream_bytes,
    string_bytes,
    text,
    tokens,
    twice,
)

# Most ancestors looked through for an inherited entry, and levels of a name tree.
DEPTH = 32
KEYS = {"allow_loss", "from", "index", "memory_budget", "pages", "password"}
# White-space runs (ISO 32000-2:2020, 7.2.3).
WHITE_RUN = re.compile(rb"[\0\t\n\f\r ]+")
# The bytes a tag shows as themselves: `!` to `~`.
GRAPHIC = range(0x21, 0x7F)


class InsertOptions(TypedDict, total=False):
    """The insert options a case gives; the others keep the binding's defaults."""

    allow_loss: bool
    index: int
    pages: list[int]


def insert_pages(kind: str, args: list[str]) -> str:
    """Insert the pages of `from=` into the file first in `args`; describe the result.

    `-` is a document created under the case's policy.

    Saves twice and reopens without a password first. A failed insert must leave
    the target unchanged. `password=` opens the source, so the target too when
    that is itself, and the result.
    """
    path, *options = args
    given = parse(options, KEYS, {"from"})
    policy = policy_of(given)
    itself = given["from"] == "itself"
    password = given.get("password", "") if itself else ""
    opening = {"password": password} if password else {}
    target = (
        starlightpdf.Document.create(policy)
        if path == "-"
        else starlightpdf.Document.open(source(kind, path), policy, password=password)
    )
    other = {"password": given["password"]} if "password" in given else {}
    add(
        target,
        None if itself else open_document(source(kind, given["from"]), other),
        given,
    )
    data = twice(target, {}, opening)
    if opening:
        locked(data)
    return described(reopen(data, opening))


def add(
    target: starlightpdf.Document,
    other: starlightpdf.Document | None,
    given: dict[str, str],
) -> None:
    """Insert pages of `other`, else of `target` itself, into `target` as `given` says.

    A failed insert must leave the target unchanged.
    """
    changed = target.has_changes
    count = target.page_count
    chosen = InsertOptions()
    if "allow_loss" in given:
        chosen["allow_loss"] = True
    if "index" in given:
        chosen["index"] = integer(given["index"], U32)
    if "pages" in given:
        chosen["pages"] = integers(given["pages"], most=U32)
    try:
        target.insert_pages(target if other is None else other, **chosen)
    except starlightpdf.PdfError as error:
        if target.has_changes != changed or target.page_count != count:
            msg = f"failing with {error.code}, the insert changed the target"
            raise ValueError(msg) from error
        raise


def locked(data: bytes) -> None:
    """Fail unless `data` needs a password to open.

    An unencrypted file opens with any password, so without one it must fail
    (ISO 32000-2:2020, 7.6.4.4).
    """
    try:
        reopen(data, {})
    except starlightpdf.PdfError as error:
        if error.code != "InvalidPassword":
            raise
    else:
        msg = "the result opens without its password"
        raise ValueError(msg)


def described(document: starlightpdf.Document) -> str:
    """Each page: crop box `WxH`, rotation, `tag` and the pages its links lead to.

    The links' pages, `-` for none, are comma-separated and left out when there
    are none; pages are `;`-separated.
    """
    pages = [document.page(index=index) for index in range(document.page_count)]
    indices = {
        (page.id.number, page.id.generation): at for at, page in enumerate(pages)
    }
    lines = []
    for page in pages:
        crop = page.boundary(kind="Crop")
        page_object = object_at(document, Ref(page.id.number, page.id.generation))
        line = (
            f"{number(crop.width)}x{number(crop.height)} {page.rotation}"
            f" {tag(document, page_object)}"
        )
        links = led(document, page_object, indices)
        lines.append(f"{line} {','.join(links)}" if links else line)
    return ";".join(lines)


def collapsed(data: bytes) -> str:
    """Show `data`: white space as `_`, bytes outside `!`-`~` as `?`, `-` if empty."""
    words = [word for word in WHITE_RUN.sub(b" ", data).split(b" ") if word]
    shown = (
        "".join(chr(byte) if byte in GRAPHIC else "?" for byte in word)
        for word in words
    )
    return "_".join(shown) or "-"


def contents(document: starlightpdf.Document, value: Obj | None) -> bytes:
    """Return a page's `Contents`, decoded, each stream followed by a newline."""
    if value is None:
        return b""
    held = object_at(document, value) if isinstance(value, Ref) else value
    items = held if isinstance(held, list) else [value]
    data = b""
    for item in items:
        if not isinstance(item, Ref):
            msg = "Contents holds no stream"
            raise TypeError(msg)
        data += stream_bytes(document, as_id(item), decode=True) + b"\n"
    return data


def inherited(document: starlightpdf.Document, page: Obj, key: str) -> Obj | None:
    """Return `key` of `page` or its nearest ancestor holding it (7.7.3.4)."""
    node = page
    for _ in range(DEPTH):
        value = entry(node, key)
        if value is not None:
            return resolve(document, value)
        parent = entry(node, "Parent")
        if parent is None:
            return None
        node = resolve(document, parent)
    msg = f"{key} past {DEPTH} ancestors"
    raise ValueError(msg)


def tag(document: starlightpdf.Document, page: Obj) -> str:
    """`collapsed` content of `page`, then `>` and that of each form a `Do` paints.

    The form is found in the resources `page` has or inherits (7.7.3.4, 8.10).
    """
    content = contents(document, entry(page, "Contents"))
    found = collapsed(content)
    operand: str | None = None
    for word in tokens(content.decode("latin-1")):
        if word == "Do":
            if operand is None or not operand.startswith("/"):
                msg = "Do takes a name"
                raise ValueError(msg)
            name = operand.removeprefix("/")
            resources = inherited(document, page, "Resources")
            forms = None if resources is None else entry(resources, "XObject")
            form = None if forms is None else entry(resolve(document, forms), name)
            if not isinstance(form, Ref):
                msg = f"no XObject /{name} in the resources"
                raise TypeError(msg)
            found += ">" + collapsed(stream_bytes(document, as_id(form), decode=True))
        operand = word
    return found


def led(
    document: starlightpdf.Document, page: Obj, indices: dict[tuple[int, int], int]
) -> list[str]:
    """For each link of `page`, the index of the page it leads to, or `-`.

    By its `Dest` or `GoTo` action (12.5.6.5, 12.6.4.2).
    """
    annotations = entry(page, "Annots")
    if annotations is None:
        return []
    items = resolve(document, annotations)
    if not isinstance(items, list):
        msg = "Annots is no array"
        raise TypeError(msg)
    found = []
    for item in items:
        annotation = resolve(document, item)
        if entry(annotation, "Subtype") != Name("Link"):
            continue
        goal = entry(annotation, "Dest")
        action = entry(annotation, "A")
        if goal is None and action is not None:
            resolved = resolve(document, action)
            if entry(resolved, "S") == Name("GoTo"):
                goal = entry(resolved, "D")
        target = None if goal is None else destination(document, goal)
        if target is None:
            found.append("-")
        elif (target.number, target.generation) in indices:
            found.append(str(indices[target.number, target.generation]))
        else:
            msg = "a link leads to no page"
            raise ValueError(msg)
    return found


def destination(document: starlightpdf.Document, value: Obj) -> Ref | None:
    """Return the page `value` leads to; None for null (12.3.2).

    Through a name of the catalog's `Dests`, a string of its `Dests` name tree
    and a dictionary's `D`.
    """
    found: Obj = value
    for _ in range(DEPTH):
        if isinstance(found, list):
            if not found or not isinstance(found[0], Ref):
                msg = "a destination's page is no reference"
                raise ValueError(msg)
            return found[0]
        if isinstance(found, Ref):
            found = object_at(document, found)
        elif isinstance(found, dict):
            found = resolve(document, entry(found, "D"))
        elif found == "null":
            return None
        else:
            found = resolve(document, named(document, found))
    msg = "a destination too deep"
    raise ValueError(msg)


def named(document: starlightpdf.Document, key: Name | str) -> Obj | None:
    """Return the destination the name or string `key` names (12.3.2.4)."""
    catalog = document.catalog
    root = object_at(document, Ref(catalog.number, catalog.generation))
    if isinstance(key, Name):
        return entry(resolve(document, entry(root, "Dests")), key.value)
    names = resolve(document, entry(root, "Names"))
    tree = resolve(document, entry(names, "Dests"))
    return leaf(document, tree, string_bytes(text(key)), DEPTH)


def leaf(
    document: starlightpdf.Document, node: Obj, key: bytes, depth: int
) -> Obj | None:
    """Return the value `key` names in the name tree `node`, if any (7.9.6)."""
    if depth == 0:
        msg = "a name tree too deep"
        raise ValueError(msg)
    names = entry(node, "Names")
    pairs = resolve(document, names) if names is not None else []
    if isinstance(pairs, list):
        for name, value in zip(pairs[::2], pairs[1::2], strict=False):
            if string_bytes(text(resolve(document, name))) == key:
                return value
    kids = entry(node, "Kids")
    held = resolve(document, kids) if kids is not None else []
    for kid in held if isinstance(held, list) else []:
        found = leaf(document, resolve(document, kid), key, depth - 1)
        if found is not None:
            return found
    return None
