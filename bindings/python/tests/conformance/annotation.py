"""Runs `annotation_*` cases: annotations added, read and edited (12.5)."""

from __future__ import annotations

import functools
import re
from typing import TYPE_CHECKING, TypedDict, TypeVar, cast

import starlightpdf

from conformance import (
    OPEN,
    chosen,
    flag,
    integer,
    one_of,
    open_document,
    parse,
    pieces,
    places,
    real_number,
    reals,
    reopen,
    rounded,
    source,
    twice,
)
from conformance.redact import (
    Applied,
    Area,
    area,
    joined,
    listing,
    rendered,
    same,
    snapshot,
)
from conformance.render import PIXELS, matched

if TYPE_CHECKING:
    from collections.abc import Callable

    # The stub's names of each kind.
    from starlightpdf import (
        _AnnotationKind as AnnotationKind,
    )
    from starlightpdf import (
        _LineEnding as LineEnding,
    )

T = TypeVar("T")
KINDS = {
    "Ellipse",
    "FileAttachment",
    "FreeText",
    "Highlight",
    "Ink",
    "Line",
    "Link",
    "Media",
    "Model3d",
    "Note",
    "Other",
    "Polygon",
    "Polyline",
    "Popup",
    "Rectangle",
    "Redact",
    "RubberStamp",
    "Squiggly",
    "Strikeout",
    "Underline",
    "Widget",
}


class AddOptions(TypedDict, total=False):
    """The add options a case gives; the others keep the binding's defaults."""

    author: str
    color: str
    contents: str
    height: float
    icon: str
    line_ending: LineEnding
    name: str
    opacity: float
    path: str
    popup: bool
    quads: list[float]
    target: str
    width: float
    x: float
    y: float


class SetOptions(TypedDict, total=False):
    """The `set_info` options a case gives; the others are None."""

    author: str
    color: str
    contents: str
    height: float
    opacity: float
    target: str
    width: float
    x: float
    y: float


# Each add option's value from its case value.
ADD_VALUES: dict[str, Callable[[str], object]] = {
    **dict.fromkeys(
        ("author", "color", "contents", "icon", "line_ending", "name", "path"), str
    ),
    **dict.fromkeys(("height", "opacity", "width", "x", "y"), real_number),
    "popup": flag,
    "quads": reals,
    "target": str,
}
# Each `set_info` option's value from its case value.
SET_VALUES: dict[str, Callable[[str], object]] = {
    **dict.fromkeys(("author", "color", "contents", "target"), str),
    **dict.fromkeys(("height", "opacity", "width", "x", "y"), real_number),
}
KEYS = {"add", "at", "except", "index", "read", "saved", *ADD_VALUES}
KEYS |= {f"set_{key}" for key in SET_VALUES}
# Each value's grammar where it is not the suite's own.
GRAMMAR: dict[str, Callable[[str], object]] = {
    "add": one_of(KINDS),
    "at": integer,
    "line_ending": one_of({"ClosedArrow", "OpenArrow", "Plain"}),
    "opacity": real_number,
    "read": one_of({"changes", "info", "list", "render", "warnings"}),
    **{f"set_{key}": read for key, read in SET_VALUES.items()},
}


class ChangedError(Exception):
    """A failed call changed the document; its message is the case's value."""


def kept(document: starlightpdf.Document, call: Callable[[], T]) -> T:
    """Return what `call` gives; when it fails, its failure if a save is as before."""
    before = snapshot(document, {})
    try:
        return call()
    except starlightpdf.PdfError as error:
        if snapshot(document, {}) == before:
            raise
        msg = f"{error.code} changed"
        raise ChangedError(msg) from error


def place(info: starlightpdf.AnnotationInfo) -> Area:
    """Return the area of the rectangle `info` gives."""
    return area([info.x, info.y, info.width, info.height])


def described(info: starlightpdf.AnnotationInfo) -> str:
    """Every property of `info`: `Kind x,y,w,h`, then `|key=value` in name order."""
    rectangle = joined([info.x, info.y, info.width, info.height])
    return (
        f"{info.kind} {rectangle}|author={info.author}|color={info.color}"
        f"|contents={info.contents}|icon={info.icon}"
        f"|line_ending={info.line_ending}|modified={info.modified}"
        f"|name={info.name}|opacity={rounded(info.opacity)}|path={info.path}"
        f"|popup={str(info.popup).lower()}|quads={joined(list(info.quads))}"
        f"|target={info.target}"
    )


def infos(document: starlightpdf.Document, index: int) -> str:
    """Every property of each annotation of page `index`, `;`-joined, or `none`."""
    found = document.page(index=index).annotations
    return ";".join(described(each.info) for each in found) or "none"


def nth(page: starlightpdf.Page, at: int) -> starlightpdf.Annotation:
    """Return the annotation `page` lists `at`."""
    present = list(page.annotations)
    if at >= len(present):
        msg = f"no annotation {at}"
        raise ValueError(msg)
    return present[at]


def position(page: starlightpdf.Page, info: starlightpdf.AnnotationInfo) -> int:
    """Where `page` first lists an annotation of `info`."""
    for at, found in enumerate(page.annotations):
        if found.info == info:
            return at
    msg = "the page lists no such annotation"
    raise ValueError(msg)


def warnings(document: starlightpdf.Document, index: int) -> str:
    """Return the warning clauses after reading and rendering page `index`."""
    for found in document.page(index=index).annotations:
        _ = found.info
    rendered(document, index)
    return ";".join(found.clause for found in document.warnings) or "none"


def changes(applied: Applied, index: int, areas: list[Area], others: list[Area]) -> str:
    """Whether a pixel touching `areas` changed; `same` outside them and `others`."""
    outside = same(applied, index, [*areas, *others])
    earlier, later = applied.before, rendered(applied.document, index)
    inside = earlier is not None and any(
        found.overlaps(column, row)
        for column, row in earlier.differing(later)
        for found in areas
    )
    return f"inside={'changed' if inside else 'unchanged'} outside={outside}"


def checked(given: dict[str, str], expected: str) -> None:
    """Fail unless the keys go together and `expected` suits `read=`."""
    read = given["read"]
    targeted = "add" in given or "at" in given
    setting = any(key.startswith("set_") for key in given)
    code = expected.isascii() and expected.isalpha()
    if (
        (ADD_VALUES.keys() & given.keys() and "add" not in given)
        or ((setting or read in {"changes", "info"}) and not targeted)
        or ("except" in given and read != "changes")
        or (read == "render" and not code and not re.fullmatch(PIXELS, expected))
    ):
        msg = f"keys that do not go together, or a bad expected value {expected!r}"
        raise ValueError(msg)


def annotation(kind: str, args: list[str], expected: str) -> str:
    """Add, pick and set as `args` say on page `index=`; maybe save, reopen; read.

    Or the code of a failed call, then ` changed` if it changed the document.
    """
    path, *options = args
    given = parse(options, OPEN | KEYS, {"read"}, GRAMMAR)
    checked(given, expected)
    try:
        return edited(open_document(source(kind, path), given), given, expected)
    except ChangedError as error:
        return str(error)


def add(
    page: starlightpdf.Page, kind: str, given: dict[str, str]
) -> starlightpdf.Annotation:
    """Add to `page` the annotation of `kind` whose options `given` holds."""
    adding = cast("AddOptions", chosen(given, ADD_VALUES))
    return page.add_annotation(None, kind=cast("AnnotationKind", kind), **adding)


def targeted(
    document: starlightpdf.Document, page: starlightpdf.Page, given: dict[str, str]
) -> tuple[starlightpdf.Annotation | None, list[Area]]:
    """Add, pick and set as `given` says; the target and its area before a set."""
    target = None
    if "add" in given:
        target = kept(document, functools.partial(add, page, given["add"], given))
    if "at" in given:
        target = nth(page, integer(given["at"]))
    setting = {
        key.removeprefix("set_"): value
        for key, value in given.items()
        if key.startswith("set_")
    }
    if not setting:
        return target, []
    if target is None:
        msg = "nothing to set"
        raise ValueError(msg)
    areas = [place(target.info)]
    options = cast("SetOptions", chosen(setting, SET_VALUES))
    kept(document, functools.partial(target.set_info, **options))
    return target, areas


def shown(document: starlightpdf.Document, index: int, expected: str) -> str:
    """Return the size of page `index` rendered, then each pixel `expected` names."""
    if not re.fullmatch(PIXELS, expected):
        msg = "bad pixels"
        raise ValueError(msg)
    image = rendered(document, index)
    tokens = [matched(image, token) for token in expected.split(" ")[1:]]
    return " ".join([f"{image.width}x{image.height}", *tokens])


def edited(
    document: starlightpdf.Document, given: dict[str, str], expected: str
) -> str:
    """Add, pick and set as `given` says; maybe save and reopen strict; read."""
    index = integer(given.get("index", "0"))
    page = document.page(index=index)
    before = rendered(document, index) if given["read"] == "changes" else None
    target, areas = targeted(document, page, given)
    now, picked = document, target
    if "saved" in given:
        at = None if target is None else position(page, target.info)
        password = {"password": given["password"]} if "password" in given else {}
        opening = {"strict": ""} | password
        now = reopen(twice(document, {}, opening), opening)
        picked = None if at is None else nth(now.page(index=index), at)
    info = None if picked is None else picked.info
    if given["read"] == "info":
        if info is None:
            msg = "nothing to read"
            raise ValueError(msg)
        return described(info)
    if info is not None:
        areas.append(place(info))
    others = [
        area(places(item)) for item in pieces(given.get("except", ""), ";", empty=True)
    ]
    reads: dict[str, Callable[[], str]] = {
        "list": lambda: listing(now, index)[0],
        "warnings": lambda: warnings(now, index),
        "render": lambda: shown(now, index, expected),
    }
    changed = functools.partial(
        changes, Applied(now, b"", [], before), index, areas, others
    )
    return reads.get(given["read"], changed)()
