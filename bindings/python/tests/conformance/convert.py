"""Runs `convert_to_*` cases: the output as escaped text, `none` for none, or a code."""

from __future__ import annotations

from typing import TYPE_CHECKING, cast

import starlightpdf

from conformance import (
    INTEGER,
    OPEN,
    bounded,
    integer,
    integers,
    one_of,
    open_document,
    parse,
    source,
)
from conformance.draw import unescaped

if TYPE_CHECKING:
    # The stub's names of each kind.
    from starlightpdf import (
        _OutputFormat as OutputFormat,
    )

OUTPUT_FORMATS = {"Docx", "Html", "Json", "Markdown", "Text", "Xlsx", "Xml"}
# Codes that hold in every build, as they come before the capability.
EVERY_BUILD = {"InvalidArgument", "NotImplemented"}


def escaped(text: str) -> str:
    r"""`text` as cases write it: `none` if empty; `\\`, `\n`, `\uXXXX` off ASCII."""
    named = {"\\": "\\\\", "\n": "\\n"}
    return (
        "".join(
            named.get(character)
            or (character if " " <= character <= "~" else f"\\u{ord(character):04X}")
            for character in text
        )
        or "none"
    )


def convert_to(kind: str, args: list[str], expected: str) -> str:
    """Convert the file first in `args` as `format=`, `pages=` and `cancel=N` say.

    Without conversion a case expecting other than `EVERY_BUILD` passes on
    `CapabilityMissing`.
    """
    path, *options = args
    given = parse(
        options,
        OPEN | {"cancel", "format", "pages"},
        {"format"},
        {"format": one_of(OUTPUT_FORMATS)},
    )
    if "cancel" in given and not INTEGER.fullmatch(given["cancel"]):
        msg = "bad argument 'cancel'"
        raise ValueError(msg)
    document = open_document(source(kind, path), given)
    sink = starlightpdf.Sink.in_memory()
    progress = bounded(integer(given["cancel"])) if "cancel" in given else None
    pages = integers(given["pages"]) if "pages" in given else None
    output = cast("OutputFormat", given["format"])
    lacking = "Conversion" not in starlightpdf.capabilities()
    lacking = lacking and expected not in EVERY_BUILD
    try:
        document.convert_to(sink, progress, format=output, pages=pages)
        written = sink.take_bytes()
    except starlightpdf.PdfError as error:
        if not lacking:
            raise
        if error.code == "CapabilityMissing":
            return expected
        msg = f"{error.code} without conversion, not CapabilityMissing"
        raise ValueError(msg) from error
    if lacking:
        msg = "ok without conversion, not CapabilityMissing"
        raise ValueError(msg)
    text = written.decode()
    if text == unescaped(expected) or (not text and expected == "none"):
        return expected
    return escaped(text)
