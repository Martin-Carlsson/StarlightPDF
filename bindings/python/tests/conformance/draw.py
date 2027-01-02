"""Runs `draw_*` cases and reads what a page gives after a draw."""

from __future__ import annotations

import functools
import re
from typing import TYPE_CHECKING, TypedDict, cast

import starlightpdf

from conformance import (
    EDITS,
    IMAGE_READS,
    ROOT,
    U32,
    after,
    any_real,
    blocks,
    chosen,
    content,
    flag,
    hit_text,
    image_read,
    integer,
    integers,
    kid,
    one_of,
    open_document,
    parse,
    policy_of,
    real_number,
    reopen,
    save,
    source,
    tokens,
    turned,
    twice,
    warnings,
)
from conformance.fonts import entries, finds, held, program
from conformance.render import render_options, shown_at

if TYPE_CHECKING:
    from collections.abc import Callable

    # The stub's names of each kind.
    from starlightpdf import (
        _Align as Align,
    )
    from starlightpdf import (
        _Anchor as Anchor,
    )
    from starlightpdf import (
        _BlendMode as BlendMode,
    )
    from starlightpdf import (
        _FillRule as FillRule,
    )
    from starlightpdf import (
        _ImageFormat as ImageFormat,
    )
    from starlightpdf import (
        _TextDirection as TextDirection,
    )

    from conformance import Sheet


ALIGNS = {"Center", "End", "Justify", "Start"}
ANCHORS = {
    "Bottom",
    "BottomLeft",
    "BottomRight",
    "Center",
    "Left",
    "Right",
    "Top",
    "TopLeft",
    "TopRight",
}
BLEND_MODES = {
    "Color",
    "ColorBurn",
    "ColorDodge",
    "Darken",
    "Difference",
    "Exclusion",
    "HardLight",
    "Hue",
    "Lighten",
    "Luminosity",
    "Multiply",
    "Normal",
    "Overlay",
    "Saturation",
    "Screen",
    "SoftLight",
}
DIRECTIONS = {"Auto", "LeftToRight", "RightToLeft", "Vertical"}
FILL_RULES = {"EvenOdd", "NonZero"}
FORMATS = {"Gif", "Jpeg", "Png", "Tiff"}
SIZE = {"page_height", "page_width"}
IMAGE = SIZE | {
    "decoded_limit",
    "draws",
    "format",
    "frame",
    "height",
    "ignore_orientation",
    "index",
    "mask",
    "on",
    "opacity",
    "read",
    "strict",
    "width",
    "x",
    "y",
}
# Of a row; its other keys are a draw's.
CASE = SIZE | {"at", "find", "fit", "index", "read", "unit"}
# What only some `read=` take.
NEEDS = {
    "at": {"font"},
    "find": {"program", "search"},
    "fit": {"render"},
    "unit": {"blocks"},
}
# The keys of a text draw besides its options.
ADDS = {"add", "page", "whole"}
# Text with no other escape, nor one of a surrogate; and an escape.
ESCAPED = re.compile(
    r"(?:[^\\]|\\\\|\\n|\\u(?![Dd][89A-Fa-f])[0-9A-Fa-f]{4})*", re.DOTALL
)
ESCAPE = re.compile(r"\\(?:\\|n|u.{4})")


class ImageOptions(TypedDict, total=False):
    """The image options a case gives; the others keep the binding's defaults."""

    x: float
    y: float
    width: float
    height: float
    ignore_orientation: bool
    format: ImageFormat
    frame: int
    opacity: float


class PathOptions(TypedDict, total=False):
    """The path options a draw gives; the others keep the binding's defaults."""

    blend_mode: BlendMode
    clip: str
    dash: list[float]
    fill: str
    fill_rule: FillRule
    opacity: float
    path: str
    pattern: str
    pattern_size: float
    stroke: str
    stroke_width: float


class StampOptions(TypedDict, total=False):
    """The options a stamp gives; the others keep the binding's defaults."""

    anchor: Anchor
    bates_start: int
    color: str
    degrees: float
    font: str
    font_size: float
    height: float
    margin: float
    opacity: float
    pages: list[int]
    text: str
    under: bool
    width: float


class TextOptions(TypedDict, total=False):
    """The text options a draw gives; the others keep the binding's defaults."""

    align: Align
    color: str
    direction: TextDirection
    fallback: list[str]
    font: str
    font_size: float
    line_height: float
    opacity: float
    text: str
    width: float
    x: float
    y: float


def unescaped(text: str) -> str:
    r"""Read `text`: `\\` a backslash, `\n` a line feed, `\uXXXX` that code point."""
    if not ESCAPED.fullmatch(text):
        msg = f"bad text {text!r}"
        raise ValueError(msg)

    def character(match: re.Match[str]) -> str:
        escape = match.group()
        named = {r"\\": "\\", r"\n": "\n"}
        return named.get(escape) or chr(int(escape.removeprefix(r"\u"), 16))

    return ESCAPE.sub(character, text)


# Each option's value from its case value.
IMAGE_VALUES: dict[str, Callable[[str], object]] = {
    "x": real_number,
    "y": real_number,
    "width": real_number,
    "height": real_number,
    "ignore_orientation": flag,
    "format": str,
    "frame": integer,
    "opacity": any_real,
}
PATH_VALUES: dict[str, Callable[[str], object]] = {
    "blend_mode": one_of(BLEND_MODES),
    "clip": str,
    "dash": lambda text: [any_real(item) for item in text.split(",")],
    "fill": str,
    "fill_rule": one_of(FILL_RULES),
    "opacity": any_real,
    "path": str,
    "pattern": str,
    "pattern_size": any_real,
    "stroke": str,
    "stroke_width": any_real,
}
STAMP_VALUES: dict[str, Callable[[str], object]] = {
    "anchor": one_of(ANCHORS),
    "bates_start": integer,
    "color": str,
    "degrees": any_real,
    "font": str,
    "font_size": any_real,
    "height": any_real,
    "margin": any_real,
    "opacity": any_real,
    "pages": functools.partial(integers, most=U32),
    "text": unescaped,
    "under": flag,
    "width": any_real,
}
TEXT_VALUES: dict[str, Callable[[str], object]] = {
    "align": one_of(ALIGNS),
    "color": str,
    "direction": one_of(DIRECTIONS),
    "fallback": lambda text: text.split(","),
    "font": str,
    "font_size": any_real,
    "line_height": any_real,
    "opacity": any_real,
    "text": unescaped,
    "width": any_real,
    "x": any_real,
    "y": any_real,
}


def saved(document: starlightpdf.Document, mode: str = "") -> bytes | None:
    """Save `document` in any `mode`; None when that fails."""
    sink = starlightpdf.Sink.in_memory()
    try:
        save(document, sink, {"mode": mode} if mode else {})
    except starlightpdf.PdfError:
        return None
    return sink.take_bytes()


def attempt(
    document: starlightpdf.Document,
    expected: str,
    call: Callable[[], None],
    modes: tuple[str, ...] = ("",),
) -> None:
    """Draw by `call`; where `expected` is a code, a failed one must change nothing.

    That is what `document` saves in each of `modes`.
    """
    code = expected.isascii() and expected.isalpha()
    before = [saved(document, mode) for mode in modes] if code else []
    try:
        call()
    except starlightpdf.PdfError as error:
        if code and [saved(document, mode) for mode in modes] != before:
            msg = f"failing with {error.code}, the call changed the document"
            raise ValueError(msg) from error
        raise


def blank(document: starlightpdf.Document, given: dict[str, str]) -> starlightpdf.Page:
    """Insert a page of `page_width=` and `page_height=` into `document`."""
    found = chosen(given, dict.fromkeys(SIZE, real_number))
    sheet = {key.removeprefix("page_"): value for key, value in found.items()}
    return document.insert_blank_page(**cast("Sheet", sheet))


def read(
    document: starlightpdf.Document,
    index: int,
    given: dict[str, str],
    expected: str,
    mode: str = "",
) -> str:
    """Save in any `mode`, reopen strict and read page `index`; a warning is a fault.

    By `read=` of `given`, `render`: the pixels `expected` names, rendered with
    `given`; `blocks`: its blocks in `unit=`, by default characters; `matrix`: as
    `image_read`; `artifact`: as `artifact`; `font`, `fonts` and `program`: as
    `entries`, `held` and `program`; `search`: the hits of `find=`; else `ok`.
    """
    units = {"index": str(index), "unit": given.get("unit", "Character")}
    reads: dict[str, Callable[[starlightpdf.Document], str]] = {
        "ok": lambda _: "ok",
        "render": lambda kept: shown_at(kept, index, render_options(given), expected),
        "blocks": lambda kept: blocks(kept, units, lambda: None),
        "matrix": lambda kept: image_read(kept, index, "matrix"),
        "artifact": lambda kept: artifact(kept, index),
        "font": lambda kept: entries(kept, index, given["at"]),
        "fonts": held,
        "program": lambda kept: program(kept, index, finds(given["find"])),
        "search": lambda kept: hits(kept, given["find"]),
    }
    return resaved(document, mode, {"strict": ""}, reads[given.get("read", "ok")])


def hits(document: starlightpdf.Document, query: str) -> str:
    """Give the hits of the case value `query`, `;`-separated, or `none`."""
    found = document.search(query=unescaped(query))
    return ";".join(map(hit_text, found)) or "none"


def resaved(
    document: starlightpdf.Document,
    mode: str,
    strict: dict[str, str],
    seen: Callable[[starlightpdf.Document], str],
) -> str:
    """Save in any `mode`, reopen with `strict`; what `seen` gives, without warnings."""
    reopened = reopen(twice(document, {"mode": mode} if mode else {}, strict), strict)
    value = seen(reopened)
    found = warnings(reopened, {})
    if found != "none":
        msg = f"warnings: {found}"
        raise ValueError(msg)
    return value


def drawn(args: list[str], expected: str) -> str:
    """Draw the image first in `args` `draws=` times on a page; save, reopen, read."""
    path, *options = args
    reads = IMAGE_READS | {f"form_{way}" for way in IMAGE_READS} | {"render"}
    values = {"format": one_of(FORMATS), "read": one_of(reads)}
    given = parse(options, IMAGE | EDITS, {"read"}, values)
    index = integer(given.get("index", "0"))
    if "on" in given:
        document = open_document(source("bytes", given["on"]), given)
        turned(document, options)
        page = document.page(index=index)
    else:
        document = starlightpdf.Document.create(policy_of(given))
        page = blank(document, given)
        turned(document, options)
    image = source("bytes", path)
    mask = source("bytes", given["mask"]) if "mask" in given else None
    drawing = cast("ImageOptions", chosen(given, IMAGE_VALUES))
    call = functools.partial(page.draw_image, image, mask, **drawing)
    for _ in range(max(integer(given.get("draws", "1")), 1)):
        attempt(document, expected, call)
    if given["read"] == "render":
        return read(document, index, {"read": "render"}, expected)
    return image_read(reopen(twice(document, {}), given), index, given["read"])


def requested(
    args: list[str],
    reads: set[str],
    takes: set[str],
    values: dict[str, Callable[[str], object]],
) -> tuple[dict[str, str], list[dict[str, str]]]:
    """Return the keys of the row `args` and those of each draw, of `takes`.

    Each `then` ends the options of one draw.
    """
    path, *options = args
    whole = [arg for arg in options if arg.partition("=")[0] in CASE]
    find = finds if "read=program" in whole else unescaped
    given = parse(whole, CASE, set(), {"find": find, "read": one_of(reads)})
    draws: list[list[str]] = [[]]
    for arg in options:
        if arg == "then":
            draws.append([])
        elif arg not in whole:
            draws[-1].append(arg)
    barred = {"index"} if path == "-" else SIZE
    way = given.get("read")
    unread = any(key in given and way not in need for key, need in NEEDS.items())
    lacking = any(key not in given for key in ("at", "find") if way in NEEDS[key])
    if barred & given.keys() or unread or lacking:
        msg = "keys that do not go together"
        raise ValueError(msg)
    return given, [parse(each, takes, set(), values) for each in draws]


def added(document: starlightpdf.Document, given: dict[str, str]) -> None:
    """Add the fonts `add=` of `given` lists to `document`, with `whole` so."""
    for path in given["add"].split(",") if "add" in given else []:
        document.add_font(source("bytes", path), whole="whole" in given)


def draw(operation: str, args: list[str], expected: str) -> str:
    """Draw on the PDF first in `args`, or with `-` on a new page; read `read=`.

    Where a draw adds fonts, a new document is saved and opened first, and an
    incremental save must read as a rewrite.
    """
    path = args[0]
    writes = operation == "draw_text"
    values = TEXT_VALUES if writes else PATH_VALUES
    reads = {"blocks", "render"} | (
        {"font", "fonts", "program", "search"} if writes else set()
    )
    takes = values.keys() | (ADDS if writes else set())
    grammar = values | {"page": functools.partial(integer, most=U32)}
    given, drawings = requested(args, reads, takes, grammar)
    index = integer(given.get("index", "0"))
    adds = any("add" in each for each in drawings)
    if path == "-":
        document = starlightpdf.Document.create()
        page = blank(document, given)
        if adds:
            document = reopen(twice(document, {}), {})
            page = document.page(index=0)
    else:
        document = open_document(source("bytes", path), {})
        page = document.page(index=index)
    for each in drawings:
        if "whole" in each and "add" not in each:
            msg = "whole needs add="
            raise ValueError(msg)
        found = chosen(each, values)
        own = document.page(index=integer(each["page"])) if "page" in each else page

        def call(
            each: dict[str, str] = each,
            found: dict[str, object] = found,
            own: starlightpdf.Page = own,
        ) -> None:
            if writes:
                added(document, each)
                own.draw_text(**cast("TextOptions", found))
            else:
                own.draw_path(**cast("PathOptions", found))

        attempt(document, expected, call)
    value = read(document, index, given, expected)
    if adds:
        updated = read(document, index, given, expected, "Incremental")
        if updated != value:
            msg = f"{value!r} of a rewrite, {updated!r} of an incremental save"
            raise ValueError(msg)
    return value


def artifact(document: starlightpdf.Document, index: int) -> str:
    """Return whether what kid `index` paints is an artifact (14.8.2.2.2).

    `artifact` when each operator showing text or painting an XObject is in an
    `Artifact` marked-content sequence (14.6), `content` when one is not, `none`
    without one; unbalanced sequences are a fault.
    """
    opened: list[bool] = []
    operands: list[str] = []
    found = "none"
    for word in tokens(content(document, kid(document, index))):
        if word in {"BMC", "BDC"}:
            opened.append(operands[:1] == ["/Artifact"])
        elif word == "EMC":
            opened.pop()
        elif word in {"Tj", "TJ", "'", '"', "Do"}:
            inside = any(opened) and found != "content"
            found = "artifact" if inside else "content"
        elif not word[:1].isalpha():
            operands.append(word)
            continue
        operands.clear()
    if opened:
        msg = "marked content does not balance"
        raise ValueError(msg)
    return found


def stamped(args: list[str], expected: str) -> str:
    """Stamp the PDF first in `args`, or with `-` a new page; read `read=`.

    `copies`: how often the last stamp's image file is in the saved bytes.
    """
    path = args[0]
    reads = {"artifact", "blocks", "copies", "matrix", "render"}
    takes = STAMP_VALUES.keys() | {"add", "cancel", "image"}
    given, stamps = requested(args, reads, takes, STAMP_VALUES)
    if path == "-":
        document = starlightpdf.Document.create()
        blank(document, given)
    else:
        document = open_document(source("bytes", path), {})
    for each in stamps:
        image = source("bytes", each["image"]) if "image" in each else None
        progress = after(integer(each["cancel"] or "0")) if "cancel" in each else None
        options = cast("StampOptions", chosen(each, STAMP_VALUES))

        def call(
            each: dict[str, str] = each,
            image: starlightpdf.Source | None = image,
            progress: Callable[[int, int], bool] | None = progress,
            options: StampOptions = options,
        ) -> None:
            added(document, each)
            document.stamp(image, progress, **options)

        attempt(document, expected, call)
    if given.get("read") == "copies":
        if "image" not in stamps[-1]:
            msg = "read=copies needs image="
            raise ValueError(msg)
        data = (ROOT / stamps[-1]["image"]).read_bytes()
        return str(twice(document, {}).count(data))
    index = integer(given.get("index", "0"))
    return read(document, index, given, expected)
