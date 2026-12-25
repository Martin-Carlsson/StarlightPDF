"""Corpus files of tests/corpus/convert: headings and paragraphs to convert.

Each 200 by 200 page shows lines at x 10 in font F, codes 500 wide: body text in 10
points, the lines of a paragraph 15 apart, paragraphs 20 or more; a larger size is a
heading (blocks.py's paragraph.pdf and headings.pdf).
"""

from blocks import sans, single, to_unicode
from pdf import stream, write
from redact import SANS

# ISO 32000-2:2020, D.2: WinAnsiEncoding names codes 32 to 126 as in ASCII.
ENCODING = "/Encoding /WinAnsiEncoding "


def shown(*rows: tuple[int, int, str]) -> bytes:
    """Return content showing each row: its size, baseline y and text, at x 10."""
    return b" ".join(
        f"BT /F {size} Tf 10 {y} Td ({text}) Tj ET".encode() for size, y, text in rows
    )


def pages() -> bytes:
    """Return a heading over a paragraph of two lines and one of one; no text; one line.

    Its Info's Title is A & B <c>.
    """
    contents = [
        shown(
            (20, 175, "Head"),
            (10, 140, "First line"),
            (10, 125, "second one"),
            (10, 95, "Last words"),
        ),
        b"10 10 50 50 re f",
        shown((10, 150, "Page three")),
    ]
    return write(
        [
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R] /Count 3 >>",
            *(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] "
                f"/Resources << /Font << /F 9 0 R >> >> /Contents {6 + page} 0 R >>"
                for page in range(3)
            ),
            *(stream("<< ", data) for data in contents),
            sans(32, 126, ENCODING, descriptor=10),
            SANS,
            "<< /Title (A & B <c>) >>",
        ],
        "<< /Size {size} /Root 1 0 R /Info 11 0 R >>",
    )


def marks() -> bytes:
    """Return headings in 16 and 14 points over one-line paragraphs of Markdown marks.

    No Info. ToUnicode maps code 127 to a, tab, LF, VT, FF, CR, b (9.10.3).
    """
    return single(
        "/MediaBox [0 0 200 200] /Resources << /Font << /F 5 0 R >> >>",
        shown(
            (16, 180, "#1 & <h>"),
            (14, 155, "x_y"),
            (10, 130, "*a* _b_ # <c> & \\\\"),
            (10, 110, "1. one"),
            (10, 90, "- two"),
            (10, 70, '12\\) `x` [y] ~z~ "q"'),
            (10, 50, "+ 3.5"),
            (10, 30, "\\177"),
        ),
        sans(32, 127, f"{ENCODING}/ToUnicode 7 0 R "),
        SANS,
        stream("<< ", to_unicode("<7F> <00610009000A000B000C000D0062>", last="FF")),
    )


def files() -> dict[str, bytes]:
    """Return each file's path under tests/corpus and its bytes."""
    return {"convert/pages.pdf": pages(), "convert/marks.pdf": marks()}
