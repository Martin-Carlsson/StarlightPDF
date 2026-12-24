"""Runs `render_*` cases and compares rendered pages."""

from __future__ import annotations

import re
from typing import TYPE_CHECKING, TypedDict, cast

import starlightpdf

from conformance import (
    EDITS,
    IMPOSE,
    IMPOSE_KIND,
    IMPOSED,
    OPEN,
    SAVE,
    SPLIT,
    after,
    chosen,
    decode,
    imposed,
    integer,
    one_of,
    open_document,
    parse,
    picked,
    reopen,
    save,
    source,
    turned,
    twice,
    warnings,
)

if TYPE_CHECKING:
    from collections.abc import Callable

    # The stub's names of each kind.
    from starlightpdf import (
        _ColorSpace as ColorSpace,
    )
    from starlightpdf import (
        _RasterFormat as RasterFormat,
    )
    from starlightpdf import (
        _RenderUsage as RenderUsage,
    )


RASTERS = {"Heif", "Jpeg", "Png", "Tiff"}  # Of render.
RENDER = {
    "cancel",
    "closed",
    "color_space",
    "counted",
    "fit",
    "format",
    "index",
    "quality",
    "read",
    "resolution",
    "usage",
}
MOST_TOLERANCE = 255  # The most a channel of 8 bits may differ.
WITHIN = "within-render"  # Each warning a save records, a render records too.
PIXEL = r"\d+,\d+=!?(?:[0-9a-f]{2}|[0-9a-f]{6})(?:~\d+)?"
PIXELS = rf"\d+x\d+(?: {PIXEL})+"


def within_render(
    document: starlightpdf.Document,
    fresh: starlightpdf.Document,
    given: dict[str, str],
    expected: str,
) -> str:
    """`within-render` when each warning a save with `given` records is a render's.

    By clause and message, one a render of every page of `fresh`, the same file
    opened again, records; else the clauses of those it does not.
    """
    if expected != WITHIN:
        msg = f"bad expected value {expected!r}"
        raise ValueError(msg)
    save(document, starlightpdf.Sink.in_memory(), given)
    saved = [(found.clause, found.message) for found in document.warnings]
    every_page(fresh, {})
    drawn = [(found.clause, found.message) for found in fresh.warnings]
    missing = [clause for clause, message in saved if (clause, message) not in drawn]
    return f"not in a render: {';'.join(missing)}" if missing else WITHIN


class RenderOptions(TypedDict, total=False):
    """The render options a case gives; the others keep the binding's defaults."""

    color_space: ColorSpace
    fit: int
    format: RasterFormat
    quality: int
    resolution: int
    usage: RenderUsage


# Each render option's value from its case value.
RENDER_VALUES: dict[str, Callable[[str], object]] = {
    "color_space": str,
    "fit": integer,
    "format": str,
    "quality": integer,
    "resolution": integer,
    "usage": str,
}


def render_options(given: dict[str, str]) -> RenderOptions:
    """Return the render options among `given`."""
    return cast("RenderOptions", chosen(given, RENDER_VALUES))


def matched(image: decode.Image, token: str) -> str:
    """Give `token` where `image` is within its tolerance, or with `!` is not.

    Else the colour it has.
    """
    place, _, value = token.partition("=")
    differs = value.startswith("!")
    colour, _, allowed = value.removeprefix("!").partition("~")
    column, _, row = place.partition(",")
    found = image.pixel(int(column), int(row))
    if found is None:
        return f"{place}=none"
    wanted = bytes.fromhex(colour)
    tolerance = int(allowed or "0")
    if tolerance > MOST_TOLERANCE:
        msg = f"bad tolerance {allowed!r}"
        raise ValueError(msg)
    close = len(found) == len(wanted) and all(
        abs(have - want) <= tolerance for have, want in zip(found, wanted, strict=True)
    )
    return f"{place}={found.hex()}" if close == differs else token


def combined(given: dict[str, str]) -> None:
    """Fail unless split options have `part=`, impose ones `imposed`, not both.

    And `details` has `read=warnings`.
    """
    part, imposing, shared = "part" in given, "imposed" in given, {"allow_loss"}
    if (
        (part and imposing)
        or (given.keys() & (SPLIT - shared) and not part)
        or (given.keys() & (IMPOSE - shared) and not imposing)
        or ("allow_loss" in given and not part and not imposing)
        or ("details" in given and "read" not in given)
    ):
        msg = (
            "split options need part=, impose options imposed, not both; "
            "details read=warnings"
        )
        raise ValueError(msg)


def render(kind: str, args: list[str], expected: str) -> str:
    """Render the page as `args` say; its size and the pixels `expected` names.

    With `counted`, the pages are counted first; with `closed`, the document
    closes after getting the page.
    """
    path, *options = args
    if "saved" in options:
        return compared(source(kind, path), options, expected)
    # `cancel=N` is `cancel` letting N progress calls through.
    counts = [arg[len("cancel=") :] for arg in options if arg.startswith("cancel=")]
    if not all(re.fullmatch("[0-9]+", count) for count in counts):
        msg = f"bad cancel {counts!r}"
        raise ValueError(msg)
    allowed = [integer(count) for count in counts]
    named = ["cancel" if arg.startswith("cancel=") else arg for arg in options]
    values = {"format": one_of(RASTERS), "read": one_of({"warnings"})} | IMPOSE_KIND
    given = parse(
        named,
        OPEN | RENDER | {"details", "part"} | SPLIT | IMPOSED | EDITS,
        set(),
        values,
    )
    reads = given.get("read")
    combined(given)
    code = expected.isascii() and expected.isalpha()
    if reads is None and not code and not re.fullmatch(PIXELS, expected):
        msg = f"bad expected value {expected!r}"
        raise ValueError(msg)
    chosen = render_options(given)
    document = open_document(source(kind, path), given)
    turned(document, named)
    if "part" in given:
        document = picked(document, given)
    elif "imposed" in given:
        document = imposed(document, given)
    if "counted" in given:
        _ = document.page_count
    shown = document.page(index=integer(given.get("index", "0")))
    if "closed" in given:
        document.close()
    sink = starlightpdf.Sink.in_memory()
    stop = after(allowed[0] if allowed else 0) if "cancel" in given else None
    shown.render(sink, stop, **chosen)
    tokens = [] if code or reads else expected.split(" ")[1:]
    # Only the rows down to the lowest pixel named are unfiltered.
    rows = max(
        (int(token.partition("=")[0].partition(",")[2]) + 1 for token in tokens),
        default=0,
    )
    image = decode.read(sink.take_bytes(), rows)
    if image.jpeg != (given.get("format", "Png") == "Jpeg"):
        msg = "the file is of another format"
        raise ValueError(msg)
    if reads:
        return warnings(document, given)
    size = f"{image.width}x{image.height}"
    return " ".join([size, *(matched(image, token) for token in tokens)])


def shown_at(
    document: starlightpdf.Document, index: int, options: RenderOptions, expected: str
) -> str:
    """Render page `index` with `options`; its size and the pixels `expected` names."""
    if not re.fullmatch(PIXELS, expected):
        msg = f"bad expected value {expected!r}"
        raise ValueError(msg)
    sink = starlightpdf.Sink.in_memory()
    document.page(index=index).render(sink, None, **options)
    image = decode.read(sink.take_bytes())
    size = f"{image.width}x{image.height}"
    tokens = expected.split(" ")[1:]
    return " ".join([size, *(matched(image, token) for token in tokens)])


def compared(made: starlightpdf.Source, options: list[str], expected: str) -> str:
    """Render every page before and after a save, compared as `expected` says.

    `same` or `same~T`: every channel of every pixel within T (default 0) of the
    source's; `grey~T`: every pixel grey and within T of the source's rendered grey
    (10.4.2.2); an error code's name: as `same`. Gives `expected`, `same` for a code,
    when it holds, else what differs.
    """
    code = re.fullmatch("[A-Z][A-Za-z]*", expected) is not None
    if not code and not re.fullmatch("same(?:~[0-9]+)?|grey~[0-9]+", expected):
        msg = f"bad expected value {expected!r}"
        raise ValueError(msg)
    holds = "same" if code else expected
    own = {"resolution", "saved", "usage"}
    ours = [arg for arg in options if arg.partition("=")[0] in own]
    chosen = render_options(parse(ours, own, set()))
    others = [arg for arg in options if arg.partition("=")[0] not in own]
    given = parse(others, OPEN | SAVE | {"set_title"} | EDITS, set())
    mode, _, allowed = holds.partition("~")
    tolerance = int(allowed) if allowed else 0
    if tolerance > MOST_TOLERANCE:
        msg = f"bad expected value {expected!r}"
        raise ValueError(msg)
    grey = mode == "grey"
    document = open_document(made, given)
    if "set_title" in given:
        document.set_info_dictionary(title=given["set_title"])
    turned(document, others)
    chosen["color_space"] = "Gray" if grey else "Rgb"
    before = every_page(document, chosen)
    saved = reopen(twice(document, given), given)
    chosen["color_space"] = "Rgb"
    after = every_page(saved, chosen)
    if len(before) != len(after):
        return f"{len(after)} pages, not {len(before)}"
    faults = []
    for index, (earlier, later) in enumerate(zip(before, after, strict=True)):
        faults += page_faults(f"page {index}", earlier, later, tolerance, grey=grey)
    return "; ".join(faults) or holds


def page_faults(
    page: str,
    earlier: decode.Image,
    later: decode.Image,
    tolerance: int,
    *,
    grey: bool,
) -> list[str]:
    """Return how `later` differs from `earlier` as `compared` judges it."""
    if (earlier.width, earlier.height) != (later.width, later.height):
        size = f"{earlier.width}x{earlier.height}"
        return [f"{page}: {later.width}x{later.height}, not {size}"]
    faults = []
    coloured = differ = most = 0
    for at in range(later.width * later.height):
        was = earlier.samples[at * earlier.channels : (at + 1) * earlier.channels]
        now = later.samples[at * later.channels : (at + 1) * later.channels]
        if grey and now.count(now[0]) != len(now):
            coloured += 1
            continue
        worst = max(abs(old - new) for old, new in zip(was, now, strict=False))
        if worst > tolerance:
            differ += 1
            most = max(most, worst)
    if coloured:
        faults.append(f"{page}: {coloured} not grey")
    if differ:
        faults.append(f"{page}: {differ} differ by up to {most}")
    return faults


def every_page(
    document: starlightpdf.Document, options: RenderOptions
) -> list[decode.Image]:
    """Return each page of `document` rendered with `options` and read back."""
    images = []
    for index in range(document.page_count):
        sink = starlightpdf.Sink.in_memory()
        document.page(index=index).render(sink, None, **options)
        images.append(decode.read(sink.take_bytes()))
    return images
