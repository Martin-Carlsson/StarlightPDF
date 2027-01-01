"""Corpus files of tests/corpus/blocks: a string that cannot be read amid others."""

from blocks import single
from edit import BOX, FOX, simple
from redact import GLYPH, type0, type3


def amid(string: str, *font: str | bytes) -> bytes:
    """Return a page of fox, `string`, jumps right after it and, 40 below fox, quick.

    `string` is in `font`, objects 5 on, the rest in FOX, all in 20 points.
    """
    at = 5 + len(font)
    return single(
        f"{BOX} /Resources << /Font << /G 5 0 R /F {at} 0 R >> >>",
        (
            f"BT /F 20 Tf 20 100 Td (fox) Tj /G 20 Tf {string} Tj "
            "/F 20 Tf (jumps) Tj 0 -40 Td (quick) Tj ET"
        ).encode(),
        *font,
        *simple(FOX, at),
    )


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    return {
        "blocks/type3-widths-empty.pdf": amid(
            "(A)", type3(65, 65, 6).replace("/Widths [1000]", "/Widths []"), GLYPH
        ),
        "blocks/type3-widths-lost.pdf": amid(
            "(A)", type3(65, 65, 6).replace("/Widths [1000] ", ""), GLYPH
        ),
        "blocks/vertical-lost.pdf": amid("<0041>", *type0("Identity-V", embedded=True)),
    }
