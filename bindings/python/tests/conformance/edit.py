"""Runs the `edit_text` cases and reads what a page gives after an edit."""

from __future__ import annotations

import contextlib
import functools
import re
from typing import TYPE_CHECKING, NamedTuple, TypedDict, cast

import starlightpdf

from conformance import (
    OPEN,
    U32,
    Name,
    Obj,
    Ref,
    any_real,
    blocks,
    chosen,
    contents,
    decoded,
    entry,
    integer,
    kid,
    named,
    object_at,
    one_of,
    open_document,
    parse,
    parse_object,
    places,
    policy_of,
    reopen,
    resolve,
    source,
    spans,
    string_bytes,
    text,
)
from conformance.annotation import ADD_VALUES, GRAMMAR, add, infos
from conformance.draw import (
    ADDS,
    SIZE,
    TEXT_VALUES,
    added,
    attempt,
    blank,
    hits,
    resaved,
    unescaped,
)
from conformance.fonts import values
from conformance.redact import (
    DEPTH,
    STRING,
    Applied,
    area,
    content_tokens,
    is_operator,
    rendered,
    same,
    snapshot,
)
from conformance.render import render_options, shown_at

if TYPE_CHECKING:
    from collections.abc import Callable, Iterable, Iterator

    from conformance import decode
    from conformance.draw import TextOptions


# Each read= and the keys that only it takes; those it needs.
READS = {
    "blocks": {"unit"},
    "info": set(),
    "marked": set(),
    "object": {"at"},
    "pixels": {"except"},
    "render": {"fit"},
    "search": {"find"},
    "text": {"reading_order"},
}
NEEDS = {"at", "find", "unit"}
# Of a new document.
BLANK = SIZE | {"page_count"}
# Of a case; its other keys are a draw's or an edit's.
CASE = OPEN | BLANK | {"index", "read", "redacted"} | set[str]().union(*READS.values())
# The entries of a property list that `read=marked` gives.
PROPERTIES = ("MCID", "ActualText", "E")
# A subset tag but the corpus files' own (ISO 32000-2:2020, 9.9.2).
TAG = re.compile(r"\[(?!ABCDEF\+)[A-Z]{6}\+")


class EditOptions(TypedDict, total=False):
    """The options an edit gives; the others keep the binding's defaults."""

    color: str
    fallback: list[str]
    font: str
    font_size: float
    height: float
    text: str
    width: float
    x: float
    y: float


# Each option's value from its case value.
EDIT_VALUES: dict[str, Callable[[str], object]] = {
    "height": any_real,
    **{
        key: TEXT_VALUES[key]
        for key in ("color", "fallback", "font", "font_size", "text", "width", "x", "y")
    },
}


class Request(NamedTuple):
    """The keys of a case, and those of each of its draws, annotations and edits."""

    given: dict[str, str]
    draws: list[dict[str, str]]
    annotations: list[dict[str, str]]
    edits: list[dict[str, str]]


class Sequence(NamedTuple):
    """A marked-content sequence: its tag, its properties and the codes shown in it."""

    tag: str
    properties: str
    codes: bytearray


class Marks(NamedTuple):
    """The sequences of a page's content and forms begun so far, and those not ended."""

    document: starlightpdf.Document
    found: list[Sequence]
    opened: list[Sequence]

    def show(self, strings: Iterable[str]) -> None:
        """Add the codes of `strings`, shown now, to each sequence not ended."""
        codes = b"".join(map(string_bytes, strings))
        for sequence in self.opened:
            sequence.codes.extend(codes)


@contextlib.contextmanager
def outside(way: str) -> Iterator[None]:
    """Make a library error of the step `way` a fault, so no expected code hides it."""
    try:
        yield
    except starlightpdf.PdfError as error:
        msg = f"{way}: {error.code}, {error}"
        raise ValueError(msg) from error


def split(args: list[str]) -> list[list[str]]:
    """Return each part of `args`, split at each `then`, without the case's keys."""
    found: list[list[str]] = [[]]
    for arg in args:
        if arg == "then":
            found.append([])
        elif arg.partition("=")[0] not in CASE:
            found[-1].append(arg)
    return found


def parts(
    args: list[str], options: dict[str, Callable[[str], object]]
) -> list[dict[str, str]]:
    """Return the keys of each draw or edit of `args`."""
    grammar = options | {"page": functools.partial(integer, most=U32)}
    given = [parse(each, options.keys() | ADDS, set(), grammar) for each in split(args)]
    if any("whole" in each and "add" not in each for each in given):
        msg = "whole needs add="
        raise ValueError(msg)
    return given


def requested(args: list[str]) -> Request:
    """Return the request of `args`: any draws and annotations, `edit`, the edits."""
    path, *options = args
    shared = [arg for arg in options if arg.partition("=")[0] in CASE]
    grammar: dict[str, Callable[[str], object]] = {
        "find": unescaped,
        "page_count": integer,
        "read": one_of(set(READS)),
    }
    given = parse(shared, CASE, set(), grammar)
    way = given.get("read", "")
    own = READS.get(way, set())
    others = set[str]().union(*READS.values()) - own
    if path != "-":
        others |= BLANK
    elif "page_count" not in given:
        others |= {"index"}
    if not way:
        others |= {"redacted"}
    at = options.index("edit") if "edit" in options else None
    if others & given.keys() or not own & NEEDS <= given.keys() or at == 0:
        msg = "keys that do not go together"
        raise ValueError(msg)
    if at is None:
        return Request(given, [], [], parts(options, EDIT_VALUES))
    before, edits = options[:at], parts(options[at + 1 :], EDIT_VALUES)
    if "annotate" not in before:
        return Request(given, parts(before, TEXT_VALUES), [], edits)
    marked = before.index("annotate")
    draws = parts(before[:marked], TEXT_VALUES) if marked else []
    takes = ADD_VALUES.keys() | {"add"}
    annotations = [
        parse(each, takes, {"add"}, GRAMMAR) for each in split(before[marked + 1 :])
    ]
    return Request(given, draws, annotations, edits)


def begun(path: str, request: Request) -> starlightpdf.Document:
    """Open the PDF at `path`, or make a new one of `page_count=` pages for `-`.

    Then draw and annotate.

    A new document, or one drawn on or annotated, is saved and opened again.
    """
    given = request.given
    if path == "-":
        document = starlightpdf.Document.create(policy_of(given))
        for _ in range(integer(given.get("page_count", "1"))):
            blank(document, given)
    else:
        document = open_document(source("bytes", path), given)
    page = document.page(index=integer(given.get("index", "0")))
    for each in request.draws:
        own = document.page(index=integer(each["page"])) if "page" in each else page
        added(document, each)
        own.draw_text(**cast("TextOptions", chosen(each, TEXT_VALUES)))
    for each in request.annotations:
        add(page, each)
    if path != "-" and not request.draws and not request.annotations:
        return document
    return reopen(snapshot(document, {}), given)


def edit_text(args: list[str], expected: str) -> str:
    """Edit the PDF first in `args`, or with `-` a new page; read `read=`.

    An incremental save must read as a rewrite. Only an edit fails with its code.
    """
    # `query=` is `find=` by the name a draw gives it.
    request = requested([re.sub("^query=", "find=", arg) for arg in args])
    given = request.given
    index = integer(given.get("index", "0"))
    with outside("before the edit"):
        document = begun(args[0], request)
        page = document.page(index=index)
        before = rendered(document, index) if given.get("read") == "pixels" else None
    for each in request.edits:
        with outside("the page"):
            own = document.page(index=integer(each["page"])) if "page" in each else page

        def call(each: dict[str, str] = each, own: starlightpdf.Page = own) -> None:
            added(document, each)
            own.edit_text(**cast("EditOptions", chosen(each, EDIT_VALUES)))

        attempt(document, expected.partition(" ")[0], call, ("", "Incremental"))
    return read_saved(document, given, before, expected)


def read_saved(
    document: starlightpdf.Document,
    given: dict[str, str],
    before: decode.Image | None,
    expected: str,
) -> str:
    """Read `read=` of `document` saved, alike after a rewrite and an incremental save.

    Its page rendered as `before` before the edits.
    """
    kept = {key: value for key, value in given.items() if key in {"cmaps", "password"}}
    strict = kept | {"strict": ""}

    def seen(saved: starlightpdf.Document) -> str:
        return shown(saved, given, before, expected)

    with outside("after a rewrite"):
        rewritten = resaved(document, "", strict, seen)
    with outside("after an incremental save"):
        updated = resaved(document, "Incremental", strict, seen)
    if updated != rewritten:
        msg = f"{rewritten!r} of a rewrite, {updated!r} of an incremental save"
        raise ValueError(msg)
    return rewritten


def shown(
    saved: starlightpdf.Document,
    given: dict[str, str],
    before: decode.Image | None,
    expected: str,
) -> str:
    """Read `read=` of `saved`, whose page rendered as `before` before the edits.

    With `redacted`, once its redaction marks are applied.
    """
    index = integer(given.get("index", "0"))
    if "redacted" in given:
        saved.apply_redactions()
    at = {"index": str(index)}

    def reached() -> str:
        found = saved.catalog
        catalog = object_at(saved, Ref(found.number, found.generation))
        return values(saved, catalog, given["at"])

    def pixels() -> str:
        excluded = given["except"].split(";") if "except" in given else []
        areas = [area(places(item)) for item in excluded]
        return same(Applied(saved, b"", [], before), index, areas)

    reads: dict[str, Callable[[], str]] = {
        "": lambda: "ok",
        "blocks": lambda: blocks(saved, given | at, lambda: None),
        "info": lambda: infos(saved, index),
        "marked": lambda: marked(saved, index),
        "object": reached,
        "pixels": pixels,
        "render": lambda: shown_at(saved, index, render_options(given), expected),
        "search": lambda: hits(saved, given["find"]),
        "text": lambda: TAG.sub("[TAG+", spans(saved, given | at, lambda: None)),
    }
    return reads[given.get("read", "")]()


def marked(document: starlightpdf.Document, index: int) -> str:
    """List the marked-content sequences of page `index` and its forms (14.6).

    Each, in the order begun, as `TAG [CODES]` and its properties; or `none`.
    """
    page = kid(document, index)
    marks = Marks(document, [], [])
    content = contents(document, entry(page, "Contents"))
    walk(marks, content, entry(page, "Resources"), 0)
    return (
        ";".join(
            f"{each.tag} [{each.codes.hex()}]{each.properties}" for each in marks.found
        )
        or "none"
    )


def walk(marks: Marks, content: bytes, resources: Obj | None, depth: int) -> None:
    """Read `content`, drawn with `resources`, following forms `depth` deep."""
    ended = len(marks.opened)
    operands: list[str] = []
    for word in content_tokens(content):
        if not is_operator(word):
            operands.append(word)
            continue
        if word in {"BMC", "BDC"}:
            begin(marks, operands, resources)
        elif word == "EMC":
            if len(marks.opened) <= ended:
                msg = "marked content does not balance"
                raise ValueError(msg)
            marks.opened.pop()
        elif word in {"Tj", "TJ", "'", '"'}:
            marks.show(filter(STRING.fullmatch, operands))
        elif word == "Do":
            form(marks, name(operands[-1:]), resources, depth)
        operands.clear()
    if len(marks.opened) != ended:
        msg = "marked content does not balance"
        raise ValueError(msg)


def name(operands: list[str]) -> str:
    """Return the name first in `operands`, without its slash."""
    if not operands or not operands[0].startswith("/"):
        msg = f"no name in {operands}"
        raise ValueError(msg)
    return operands[0][1:]


def begin(marks: Marks, operands: list[str], resources: Obj | None) -> None:
    """Begin the sequence of `operands`: a tag and any property list.

    That is direct or, by name, in `resources` (14.6.2).
    """
    tag = name(operands)
    properties = ""
    if len(operands) > 1:
        listed, _ = parse_object(operands, 1)
        if isinstance(listed, Name):
            found = named(marks.document, resources, "Properties", listed.value)
            listed = resolve(marks.document, found)
        for key in PROPERTIES:
            value = entry(listed, key)
            if value is None:
                continue
            token = text(resolve(marks.document, value))
            if STRING.fullmatch(token):
                token = f"<{string_bytes(token).hex()}>"
            properties += f" {key}={token}"
    sequence = Sequence(tag, properties, bytearray())
    marks.found.append(sequence)
    marks.opened.append(sequence)


def form(marks: Marks, label: str, resources: Obj | None, depth: int) -> None:
    """Read the form `label` names in `resources`, if it is one (8.10.1)."""
    found = named(marks.document, resources, "XObject", label)
    if not isinstance(found, Ref):
        msg = f"no XObject /{label}"
        raise TypeError(msg)
    dictionary = object_at(marks.document, found)
    if text(entry(dictionary, "Subtype")) != "Form":
        return
    if depth >= DEPTH:
        msg = "forms nest too deep"
        raise ValueError(msg)
    own = entry(dictionary, "Resources")
    inner = own if own is not None else resources
    walk(marks, decoded(marks.document, found), inner, depth + 1)
