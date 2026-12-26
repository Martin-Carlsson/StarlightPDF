"""Corpus files of tests/corpus/edit: text to edit, and what its generators share.

Unless noted, a 200 by 200 page shows text of an embedded subset font 0.8 em above the
baseline and 0.2 em below.
"""

from blocks import single
from fonts import Font, Glyphs, file, truetype
from pdf import stream

FIRST, LAST = 32, 126
BOX = "/MediaBox [0 0 200 200]"


def glyphs(advances: dict[int, str]) -> Glyphs:
    """Return each advance's characters, 100 less wide and 700 high, a space empty."""
    return [
        (character, *((0, 0) if character == " " else (advance - 100, 700)), advance)
        for advance, characters in advances.items()
        for character in characters
    ]


# The letters of The quick brown fox jumps and a space, no others.
FOX = Font(
    postscript="SLFox-Regular",
    glyphs=glyphs(
        {
            200: "ij",
            300: " fr",
            400: "ces",
            500: "bhknopqux",
            600: "T",
            700: "w",
            800: "m",
        }
    ),
)
# Every printable ASCII character, 500 wide.
EVEN = Font(
    postscript="SLEven-Regular",
    glyphs=glyphs({500: "".join(map(chr, range(FIRST, LAST + 1)))}),
)


def simple(font: Font, at: int) -> list[str | bytes]:
    """Return objects `at` to `at` + 2: `font`, embedded as a subset, in WinAnsi."""
    advances = {first[0]: advance for first, _, _, advance in font.glyphs}
    widths = " ".join(
        str(advances.get(chr(code), 0)) for code in range(FIRST, LAST + 1)
    )
    name = f"/ABCDEF+{font.postscript}"
    data = file(truetype(font))
    bounds = " ".join(map(str, font.bounds()))
    return [
        (
            f"<< /Type /Font /Subtype /TrueType /BaseFont {name} /FirstChar {FIRST} "
            f"/LastChar {LAST} /Widths [{widths}] /Encoding /WinAnsiEncoding "
            f"/FontDescriptor {at + 1} 0 R >>"
        ),
        (
            f"<< /Type /FontDescriptor /FontName {name} /Flags 32 "
            f"/FontBBox [{bounds}] /ItalicAngle 0 /Ascent {font.ascender} "
            f"/Descent {font.descender} /CapHeight 700 /StemV 80 "
            f"/FontFile2 {at + 2} 0 R >>"
        ),
        stream(f"<< /Length1 {len(data)} ", data),
    ]


def lines(size: float, x: float, y: float, leading: float, *rows: str) -> bytes:
    """Return a text object of `rows` in F, the first at `x`, `y`, `leading` apart."""
    shown = " T* ".join(f"({row}) Tj" for row in rows)
    return f"BT /F {size:g} Tf {leading:g} TL {x:g} {y:g} Td {shown} ET".encode()


def page(data: bytes, font: Font = FOX, entries: str = BOX) -> bytes:
    """Return a file of one page of `entries`, content `data` and `font`, object 5, F.

    The page is object 3, its content 4.
    """
    resources = "/Resources << /Font << /F 5 0 R >> >>"
    return single(f"{entries} {resources}", data, *simple(font, 5))


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    rows = ("The quick brown", "fox jumps")
    return {
        "edit/fox.ttf": file(truetype(FOX)),
        # The paragraph in blue and, 50 below, in red.
        "edit/fox.pdf": page(
            b"0 0 1 rg "
            + lines(10, 20, 170, 12, *rows)
            + b" 1 0 0 rg "
            + lines(10, 20, 120, 12, *rows)
        ),
        # In 20 points, in no color set.
        "edit/fox-large.pdf": page(lines(20, 20, 100, 24, *rows)),
    }
