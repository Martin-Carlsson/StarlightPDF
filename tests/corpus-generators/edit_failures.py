"""Corpus files of tests/corpus/edit: edits that fail."""

from blocks import single, to_unicode
from edit import BOX, FOX, lines, simple
from pdf import stream
from redact import type0

# Codes whose text ToUnicode (9.10.3) says is of a script that needs shaping, or right
# to left: Devanagari, Hebrew, Arabic.
SCRIPTS = {"x": 0x0915, "q": 0x05D0, "k": 0x0627}


def scripts() -> bytes:
    """Return a page of The and a letter of each of SCRIPTS, a line each, 40 apart."""
    font, *rest = simple(FOX, 5)
    pairs = [
        f"<{ord(letter):02X}> <{SCRIPTS.get(letter, ord(letter)):04X}>"
        for letter, _, _, _ in FOX.glyphs
    ]
    return single(
        f"{BOX} /Resources << /Font << /F 5 0 R >> >>",
        lines(10, 20, 170, 40, *(f"The {letter}" for letter in SCRIPTS)),
        f"{font!s}".removesuffix(">>") + "/ToUnicode 8 0 R >>",
        *rest,
        stream("<< ", to_unicode(*pairs, last="FF")),
    )


def vertical() -> bytes:
    """Return a page of fox jumps and, right of it, a glyph in a vertical font."""
    return single(
        f"{BOX} /Resources << /Font << /V 5 0 R /F 10 0 R >> >>",
        lines(10, 20, 170, 12, "fox jumps") + b" BT /V 10 Tf 150 100 Td <0041> Tj ET",
        *type0("Identity-V", embedded=True),
        *simple(FOX, 10),
    )


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    return {
        "edit/failures-scripts.pdf": scripts(),
        "edit/failures-vertical.pdf": vertical(),
    }
