"""Runs the `add_font` cases and reads the fonts of a saved file."""

from __future__ import annotations

import re

import starlightpdf

from conformance import (
    Obj,
    Ref,
    as_id,
    entry,
    hex_bytes,
    kid,
    object_at,
    parse,
    policy_of,
    resolve,
    source,
    stream_bytes,
    text,
)

SFNT = (b"\0\1\0\0", b"OTTO")
# The objects a file's fonts are looked for among.
OBJECTS = range(1, 256)
# A name with a subset tag (ISO 32000-2:2020, 9.9.2).
TAGGED = re.compile(r"([A-Z]{6})\+(.*)", re.DOTALL)


def info(font: starlightpdf.Font) -> str:
    """Return `BASE_FONT KIND embedded|external subset|whole` of `font`."""
    found = font.info
    embedded = "embedded" if found.embedded else "external"
    subset = "subset" if found.subset else "whole"
    return f"{found.base_font} {found.kind} {embedded} {subset}"


def add_font(args: list[str], _expected: str) -> str:
    """Add the font first in `args` and after each `then` to a new document.

    Return each one's info, once all are added, `;`-separated.
    """
    added: list[list[str]] = [[]]
    for arg in args:
        if arg == "then":
            added.append([])
        else:
            added[-1].append(arg)
    limits = {"decoded_limit", "memory_budget"}
    given = parse(
        [arg for _, *rest in added for arg in rest if arg != "whole"], limits, set()
    )
    try:
        document = starlightpdf.Document.create(policy_of(given))
    except starlightpdf.PdfError as error:
        msg = f"{error.code} before the font"
        raise ValueError(msg) from error
    fonts = []
    for path, *rest in added:
        whole = "whole" in parse(rest, limits | {"whole"}, set())
        fonts.append(document.add_font(source("bytes", path), whole=whole))
    return ";".join(map(info, fonts))


def named(document: starlightpdf.Document, index: int) -> Obj:
    """Return the one font the resources of page `index` name."""
    resources = resolve(document, entry(kid(document, index), "Resources"))
    fonts = resolve(document, entry(resources, "Font"))
    if not isinstance(fonts, dict) or len(fonts) != 1:
        msg = f"not one font: {fonts}"
        raise ValueError(msg)
    return resolve(document, *fonts.values())


def walked(document: starlightpdf.Document, start: Obj, path: str) -> Obj | None:
    """Return what `path`, keys and indices, reaches from `start`, if anything."""
    value = start
    for step in path.split("/"):
        found: Obj | None = None
        if isinstance(value, list):
            if step.isdigit() and int(step) < len(value):
                found = value[int(step)]
        else:
            found = entry(value, step)
        if found is None:
            return None
        value = resolve(document, found)
    return value


def entries(document: starlightpdf.Document, index: int, paths: str) -> str:
    """Return the `values` at `paths` of the one font page `index` names."""
    return values(document, named(document, index), paths)


def values(document: starlightpdf.Document, start: Obj, paths: str) -> str:
    """Return the values at `paths` from `start`.

    `none` where nothing is, `dictionary` for one or a stream, else the syntax, a
    subset tag as `TAG+`; two tags that differ are a fault.
    """
    tags = set()
    shown = []
    for path in paths.split(","):
        value = walked(document, start, path)
        if value is None:
            shown.append("none")
        elif isinstance(value, dict):
            shown.append("dictionary")
        elif isinstance(value, list):
            shown.append(f"[{' '.join(map(text, value))}]")
        else:
            token = text(value)
            if tagged := TAGGED.fullmatch(token):
                tags.add(tagged[1])
                token = f"TAG+{tagged[2]}"
            shown.append(token)
    if len(tags) > 1:
        msg = f"subset tags differ: {sorted(tags)}"
        raise ValueError(msg)
    return " ".join(shown)


def held(document: starlightpdf.Document) -> str:
    """List, sorted, the fonts of `document` but CIDFonts, which may be direct.

    With them the font descriptors and the programs, as `sfnt`; or `none`.
    """
    found = []
    for number in OBJECTS:
        reference = Ref(number, 0)
        value = object_at(document, reference)
        kind = entry(value, "Type")
        name = "" if kind is None else text(kind)
        if name == "Font":
            subtype = text(entry(value, "Subtype"))
            if not subtype.startswith("CIDFont"):
                found.append(subtype)
        elif name == "FontDescriptor":
            found.append(name)
        else:
            try:
                data = stream_bytes(document, as_id(reference), decode=True)
            except starlightpdf.PdfError as error:
                # No stream.
                if error.code != "InvalidArgument":
                    raise
            else:
                if data.startswith(SFNT):
                    found.append("sfnt")
    return " ".join(sorted(found)) or "none"


def finds(value: str) -> list[bytes]:
    """Return the byte strings of the comma list `value`, in hexadecimal."""
    return [hex_bytes(part) for part in value.split(",")]


def program(document: starlightpdf.Document, index: int, wanted: list[bytes]) -> str:
    """Return whether the program of the one font page `index` names holds each."""
    path = "DescendantFonts/0/FontDescriptor"
    descriptor = resolve(document, walked(document, named(document, index), path))
    file = entry(descriptor, "FontFile2") or entry(descriptor, "FontFile3")
    if not isinstance(file, Ref):
        msg = "the font has no program"
        raise TypeError(msg)
    data = stream_bytes(document, as_id(file), decode=True)
    return " ".join("present" if find in data else "absent" for find in wanted)
