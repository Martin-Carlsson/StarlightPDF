"""Runs `draw_*` cases and reads what a page gives after a draw."""

from __future__ import annotations

import functools
import re
from typing import TYPE_CHECKING, TypedDict, cast

import starlightpdf

from conformance import (
    EDITS,
    IMAGE_READS,
    any_real,
    blocks,
    chosen,
    flag,
    image_read,
    integer,
    one_of,
    open_document,
    parse,
    policy_of,
    real_number,
    reopen,
    source,
    turned,
    twice,
    warnings,
)
from conformance.render import RenderOptions, render_options, shown_at

if TYPE_CHECKING:
    from collections.abc import Callable

    # The stub's names of each kind.
    from starlightpdf import (
        _Align as Align,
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
FORMATS = {"Gif", "Jpeg", "Png"}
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
CASE = SIZE | {"fit", "index", "read"}  # Of a row; its other keys are a draw's.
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


def saved(document: starlightpdf.Document) -> bytes | None:
    """Save `document` with default options; None when that fails."""
    sink = starlightpdf.Sink.in_memory()
    try:
        document.save(sink)
    except starlightpdf.PdfError:
        return None
    return sink.take_bytes()


def attempt(
    document: starlightpdf.Document, expected: str, call: Callable[[], None]
) -> None:
    """Draw by `call`; where `expected` is a code, a failed one must change nothing."""
    code = expected.isascii() and expected.isalpha()
    before = saved(document) if code else None
    try:
        call()
    except starlightpdf.PdfError as error:
        if code and saved(document) != before:
            msg = f"failing with {error.code}, the draw changed the document"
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
    way: str,
    options: RenderOptions,
    expected: str,
) -> str:
    """Save, reopen strict and read `way` of page `index`; a warning is a fault.

    `render`: the pixels `expected` names, rendered with `options`; `blocks`: its
    characters; else `ok`.
    """
    strict = {"strict": ""}
    reopened = reopen(twice(document, {}, strict), strict)
    value = "ok"
    if way == "render":
        value = shown_at(reopened, index, options, expected)
    elif way == "blocks":
        characters = {"index": str(index), "unit": "Character"}
        value = blocks(reopened, characters, lambda: None)
    found = warnings(reopened, {})
    if found != "none":
        msg = f"warnings: {found}"
        raise ValueError(msg)
    return value


def drawn(args: list[str], expected: str) -> str:
    """Draw the image first in `args` `draws=` times on a page; save, reopen, read."""
    path, *options = args
    values = {"format": one_of(FORMATS), "read": one_of(IMAGE_READS | {"render"})}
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
        return read(document, index, "render", {}, expected)
    return image_read(reopen(twice(document, {}), given), index, given["read"])


def draw(operation: str, args: list[str], expected: str) -> str:
    """Draw on the PDF first in `args`, or with `-` on a new page; read `read=`.

    Each `then` ends the options of one draw.
    """
    path, *options = args
    values = PATH_VALUES if operation == "draw_path" else TEXT_VALUES
    whole = [arg for arg in options if arg.partition("=")[0] in CASE]
    given = parse(whole, CASE, set(), {"read": one_of({"blocks", "render"})})
    draws: list[list[str]] = [[]]
    for arg in options:
        if arg == "then":
            draws.append([])
        elif arg not in whole:
            draws[-1].append(arg)
    drawings = [parse(each, set(values), set(), values) for each in draws]
    way = given.get("read", "ok")
    barred = {"index"} if path == "-" else SIZE
    if barred & given.keys() or ("fit" in given and way != "render"):
        msg = "keys that do not go together"
        raise ValueError(msg)
    index = integer(given.get("index", "0"))
    if path == "-":
        document = starlightpdf.Document.create()
        page = blank(document, given)
    else:
        document = open_document(source("bytes", path), {})
        page = document.page(index=index)
    for each in drawings:
        found = chosen(each, values)
        call = (
            functools.partial(page.draw_path, **cast("PathOptions", found))
            if operation == "draw_path"
            else functools.partial(page.draw_text, **cast("TextOptions", found))
        )
        attempt(document, expected, call)
    return read(document, index, way, render_options(given), expected)
