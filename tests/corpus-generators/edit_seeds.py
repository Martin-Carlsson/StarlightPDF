"""Seeds of fuzz target edit-text, tests/corpus/edit-seeds.

A line of the box, x, y, width and height, and options, then one of `=` and the text,
or `-` for none, then a whole file or the content of a 200 by 200 page with fonts F,
Helvetica; G, Type 0; H, Type 3; form X; and layer L, form feeds between its streams.
"""

from blocks import CATALOG, sans
from pdf import stream, write
from redact import PAIR, SANS, type0
from security import AESV2, IV, cbc, encrypted, object_key
from xref import TREE

ALL = "0 0 200 200"
# The box of PARAGRAPH, whose baselines are 40, 52 and 64 below the page's top.
BOX = "15 25 170 45"
PARAGRAPH = (
    b"BT /F 10 Tf 12 TL 20 160 Td (The quick brown) Tj T* (fox jumps over) Tj T* "
    b"(the dog) Tj ET"
)
LINE = b"BT /F 10 Tf 20 160 Td (Ada) Tj ET"


def seed(box: str, text: str | None, rest: bytes) -> bytes:
    """Return a seed of the line `box`, the `text`, unset if none, and `rest`."""
    return f"{box}\n{'-' if text is None else f'={text}'}\n".encode() + rest


def tagged() -> bytes:
    """Return two turned pages sharing a stream, its text in a structure element.

    The element and the marked content have ActualText and E (14.9.4, 14.9.5).
    """
    page = (
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /CropBox [10 10 190 190] "
        "/Rotate 90 /UserUnit 2 /StructParents 0 /Contents 5 0 R "
        "/Resources << /Font << /F 6 0 R >> >> >>"
    )
    return write(
        [
            (
                "<< /Type /Catalog /Pages 2 0 R /MarkInfo << /Marked true >> "
                "/StructTreeRoot 8 0 R >>"
            ),
            PAIR,
            page,
            page,
            stream(
                "<< ",
                b"/P << /MCID 0 /ActualText (Ada) /E (Ada) >> BDC " + LINE + b" EMC",
            ),
            sans(32, 126, "/Encoding /WinAnsiEncoding ", descriptor=7),
            SANS,
            (
                "<< /Type /StructTreeRoot /K 9 0 R /ParentTree << /Nums "
                "[0 [9 0 R]] >> >>"
            ),
            (
                "<< /Type /StructElem /S /P /P 8 0 R /Pg 3 0 R /K 0 "
                "/ActualText (Ada) /E (Ada) >>"
            ),
        ]
    )


def vertical() -> bytes:
    """Return a page of text in an Identity-V font (9.7.5)."""
    return write(
        [
            CATALOG,
            TREE[1],
            (
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] "
                "/Resources << /Font << /F 5 0 R >> >> /Contents 4 0 R >>"
            ),
            stream("<< ", b"BT /F 10 Tf 100 160 Td <00410042> Tj ET"),
            *type0("Identity-V", embedded=False),
        ]
    )


def sealed() -> bytes:
    """Return an AES-128 encrypted page of LINE, its user password user (7.6)."""
    return encrypted(
        4,
        AESV2,
        [
            CATALOG,
            TREE[1],
            (
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] "
                "/Resources << /Font << /F 5 0 R >> >> /Contents 4 0 R >>"
            ),
            stream("<< ", cbc(object_key(4), IV, LINE)),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
        ],
    )


def layouts() -> dict[str, bytes]:
    """Return seeds of how text is laid out and styled."""
    more = "The quick brown and red fox jumps over the dog"
    turned = (
        b"BT /F 10 Tf 12 TL 0.866 0.5 -0.3 0.866 60 100 Tm (The quick) Tj T* (fox) "
        b"Tj ET"
    )
    justified = (
        b"BT /F 10 Tf 12 TL 20 160 Td 4 Tw (The quick) Tj T* 9 Tw (fox is) Tj T* "
        b"0 Tw (red) Tj ET"
    )
    bold = (
        b"BT /F 10 Tf 20 160 Td (The ) Tj 1 0 0 rg 0.5 Tc 90 Tz [(qu) -50 (ick)] TJ "
        b"0 g 3 Ts ( fox) Tj ET"
    )
    many = b"BT /F 2 Tf 3 TL 10 195 Td" + (b" (" + b"A b " * 16 + b") '") * 60 + b" ET"
    return {
        "wrap": seed(BOX, more, PARAGRAPH),
        "justified": seed(BOX, more, justified),
        "turned": seed(ALL, more, turned),
        "mixed": seed(BOX, "The quicker fox", bold),
        "restyle": seed(
            f"{BOX} font=SLFox-Regular font_size=14 color=#f00", None, PARAGRAPH
        ),
        "fallback": seed(
            f"{BOX} fallback=Times-Roman,SLFox-Regular", "\u03a9 fox", LINE
        ),
        # Many characters replaced by many lines of one column.
        "many": seed(f"{ALL} font_size=1.5", "x y " * 500, many),
    }


def contents() -> dict[str, bytes]:
    """Return seeds of the fonts, content and files around text."""
    marked = (
        b"q 0 0 200 200 re W n /OC /L BDC /Span << /ActualText (Ada) /E (Ada) >> BDC "
        + LINE
        + b" EMC EMC 3 Tr BT /F 10 Tf 20 148 Td (Lace) Tj ET Q 0 0 30 200 re f"
    )
    return {
        # Its two lines' box, about the first of two drawings.
        "form": seed(
            "15 35 100 30",
            "The brown fox",
            b"q 1 0 0 1 20 150 cm /X Do Q q 1 0 0 1 20 80 cm /X Do Q",
        ),
        "marked": seed(ALL, "Ada Love", marked),
        "streams": seed(
            BOX,
            "The brown fox",
            b"BT /F 10 Tf 20 160 Td (The)\x0cTj 12 TL T*\x0c(fox) Tj ET",
        ),
        # The quick / fox, two bytes a glyph.
        "type0": seed(
            BOX,
            "The brown fox",
            b"BT /G 10 Tf 12 TL 20 160 Td <0012000A00070003000F001000010006000B> Tj T* "
            b"<0004000D0011> Tj ET",
        ),
        "type3": seed(BOX, "CAB A", b"BT /H 10 Tf 20 160 Td (ABC) Tj ET"),
        "vertical": seed(ALL, "A", vertical()),
        "tagged": seed("0 0 400 400", "Adam", tagged()),
        "encrypted": seed(f"{BOX} font=SLFox-Regular", "fox", sealed()),
    }


def boxes() -> dict[str, bytes]:
    """Return seeds of boxes and texts at the edges of what an edit takes."""
    return {
        "box-empty": seed("20 40 0 0", "Eva", LINE),
        "box-huge": seed("0 0 1.7e308 1.7e308", "Eva", LINE),
        "box-negative": seed("25 45 -10 -10", "Eva", LINE),
        "box-not-finite": seed("NaN 0 inf 200", "Eva", LINE),
        "size-huge": seed(f"{BOX} font_size=1e300", "Eva", PARAGRAPH),
        "text-empty": seed(BOX, "", PARAGRAPH),
        "text-breaks": seed(BOX, r"\nThe quick\n\nfox\n", PARAGRAPH),
        "text-controls": seed(BOX, "A\td\ra\0\x7f\u0085\u2028", LINE),
        "text-right-to-left": seed(BOX, "Ada \u05e9\u05dc\u05d5\u05dd", LINE),
    }


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    seeds = layouts() | contents() | boxes()
    return {f"edit-seeds/{name}.bin": data for name, data in seeds.items()}
