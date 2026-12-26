"""Corpus files of tests/corpus/blocks: characters with their text and boxes.

Unless noted, a 200 by 200 page shows text at 20, 100 in 10 points, each code 500
wide and its font 0.8 em above the baseline and 0.2 em below, so each character is
5 wide, 10 high and its top at 92 from the page's top.
"""

from pdf import flate, stream, write
from redact import SANS, type0

# Hebrew and Arabic words, as read.
SHALOM = "\u05e9\u05dc\u05d5\u05dd"
OLAM = "\u05e2\u05d5\u05dc\u05dd"
ARABIC = "\u0639\u0631\u0628\u064a"
# ARABIC in presentation forms: initial, final, initial, final.
FORMS = "\ufecb\ufeae\ufe91\ufef2"
# A character of each Bidi_Class: L, R, AN, EN, CS, ES, ET, NSM, ON.
CLASSES = str.maketrans("LRNECSTMO", "a\u05d0\u06611,+$\u05b0!")
# Classes shown left to right that take a search to read; SOLVED has one exact order.
SOLVED = "LCTTMTMMCSTRCMMTMMTEMNCNTRL"
COSTLY = "TSTMOTEESETORMMMMTNNMMCNENMMENNMECERLL"

CATALOG = "<< /Type /Catalog /Pages 2 0 R >>"
TREE = "<< /Type /Pages /Kids [3 0 R] /Count 1 >>"


def single(entries: str, data: bytes, *rest: str | bytes) -> bytes:
    """Return a file of one page with `entries`, content `data`, objects 5 on `rest`."""
    return write(
        [
            CATALOG,
            TREE,
            f"<< /Type /Page /Parent 2 0 R {entries} /Contents 4 0 R >>",
            stream("<< ", data),
            *rest,
        ]
    )


def sans(
    first: int, last: int, rest: str = "", descriptor: int = 6, width: int = 500
) -> str:
    """Return a Type 1 font not embedded, codes `first` to `last` `width` wide."""
    widths = " ".join([str(width)] * (last - first + 1))
    return (
        f"<< /Type /Font /Subtype /Type1 /BaseFont /SLSans /FirstChar {first} "
        f"/LastChar {last} /Widths [{widths}] {rest}/FontDescriptor {descriptor} 0 R >>"
    )


def standard(name: str, first: int, last: int, rest: str = "") -> str:
    """Return the standard font `name`, codes `first` to `last` 500 wide."""
    widths = " ".join(["500"] * (last - first + 1))
    return (
        f"<< /Type /Font /Subtype /Type1 /BaseFont /{name} /FirstChar {first} "
        f"/LastChar {last} /Widths [{widths}] {rest}>>"
    )


def descriptor(name: str, flags: int, rest: str) -> str:
    """Return a descriptor of a font not embedded, its metrics `rest`."""
    return (
        f"<< /Type /FontDescriptor /FontName /{name} /Flags {flags} /ItalicAngle 0 "
        f"/CapHeight 700 /StemV 80 {rest} >>"
    )


def shown(
    data: bytes, entries: str = "/MediaBox [0 0 200 200]", width: int = 500
) -> bytes:
    """Return a page of `entries` showing `data` in font F, object 5, of SANS.

    Its codes are `width` wide.
    """
    return single(
        f"{entries} /Resources << /Font << /F 5 0 R >> >>",
        data,
        sans(65, 70, width=width),
        SANS,
    )


# ISO 32000-2:2020, 9.10.3: a ToUnicode CMap of one-byte codes.
SIMPLE_CMAP = b"""/CIDInit /ProcSet findresource begin
12 dict begin
begincmap
/CIDSystemInfo << /Registry (SL) /Ordering (UCS) /Supplement 0 >> def
/CMapName /SL-UCS def
/CMapType 2 def
1 begincodespacerange
<00> <FF>
endcodespacerange
1 beginbfchar
<41> <0058>
endbfchar
2 beginbfrange
<42> <43> <0061>
<44> <45> [<00660069> <D83DDE00>]
endbfrange
endcmap
CMapName currentdict /CMap defineresource pop
end
end
"""


def to_unicode(*pairs: str, last: str = "FFFF") -> bytes:
    """Return a ToUnicode CMap of codes to `last`, `pairs` each a code and its text."""
    return f"""/CIDInit /ProcSet findresource begin
12 dict begin
begincmap
/CIDSystemInfo << /Registry (SL) /Ordering (UCS) /Supplement 0 >> def
/CMapName /SL-UCS2 def
/CMapType 2 def
1 begincodespacerange
<{"0" * len(last)}> <{last}>
endcodespacerange
{len(pairs)} beginbfchar
{chr(10).join(pairs)}
endbfchar
endcmap
CMapName currentdict /CMap defineresource pop
end
end
""".encode()


def wide(*, cmap: bool) -> bytes:
    """Return a page showing codes 0041 and 0102 of a Type 0 Identity-H font.

    Its CIDs are 1000 wide and 0.8 em high, with a ToUnicode CMap when `cmap`.
    """
    unicode = "/ToUnicode 10 0 R " if cmap else ""
    return single(
        "/MediaBox [0 0 200 200] /Resources << /Font << /F 5 0 R >> >>",
        b"BT /F 10 Tf 20 100 Td <00410102> Tj ET",
        (
            "<< /Type /Font /Subtype /Type0 /BaseFont /SLTest /Encoding /Identity-H "
            f"{unicode}/DescendantFonts [6 0 R] >>"
        ),
        # Objects 6 to 9: its CIDFont, descriptor, program and CIDToGIDMap.
        *type0("Identity-H", embedded=True)[1:],
        *(
            [stream("<< ", to_unicode("<0041> <0058>", "<0102> <00E9>"))]
            if cmap
            else []
        ),
    )


def form() -> bytes:
    """Return a page showing AA, a form's D through a cm and its Matrix, then B, C."""
    return single(
        "/MediaBox [0 0 200 200] /Resources << /Font << /F 5 0 R >> "
        "/XObject << /X 7 0 R >> >>",
        b"BT /F 10 Tf 20 100 Td (AA) Tj ET q 1 0 0 1 30 0 cm /X Do Q "
        b"BT /F 10 Tf 1 Tc 20 20 Td [(B) -1000 (C)] TJ ET",
        sans(65, 70),
        SANS,
        stream(
            "<< /Type /XObject /Subtype /Form /BBox [0 0 200 200] "
            "/Matrix [0.5 0 0 0.5 0 0] /Resources << /Font << /F 5 0 R >> >> ",
            b"BT /F 10 Tf 20 100 Td (D) Tj ET",
        ),
    )


def extents() -> bytes:
    """Return a page showing A in a font without Ascent and Descent, then with both 0.

    Both descriptors' FontBBox reaches from 0.3 em below the baseline to 0.7 above.
    """
    bounds = "/FontBBox [0 -300 1000 700]"
    return single(
        "/MediaBox [0 0 200 200] /Resources << /Font << /F1 5 0 R /F2 6 0 R >> >>",
        b"BT /F1 10 Tf 20 100 Td (A) Tj /F2 10 Tf (A) Tj ET",
        sans(65, 65, descriptor=7),
        sans(65, 65, descriptor=8),
        descriptor("SLSans", 32, bounds),
        descriptor("SLSans", 32, f"{bounds} /Ascent 0 /Descent 0"),
    )


def type3() -> bytes:
    """Return a page showing A in a Type 3 font of FontMatrix 0.01.

    Its FontBBox reaches from 10 units, 0.1 em, below the baseline to 90 above.
    """
    return single(
        "/MediaBox [0 0 200 200] /Resources << /Font << /F 5 0 R >> >>",
        b"BT /F 10 Tf 20 100 Td (A) Tj ET",
        (
            "<< /Type /Font /Subtype /Type3 /FontBBox [0 -10 100 90] "
            "/FontMatrix [0.01 0 0 0.01 0 0] /FirstChar 65 /LastChar 65 /Widths [50] "
            "/Encoding << /Differences [65 /A] >> /CharProcs << /A 6 0 R >> "
            "/Resources << >> >>"
        ),
        stream("<< ", b"50 0 0 0 50 80 d1 0 0 50 80 re f"),
    )


def flat() -> bytes:
    """Return a page showing AB, BA 5 after, AB 15 lower in a Type 3 font of no height.

    Its FontBBox is all 0 and FontMatrix 0.01; A and B are 50 units, 0.5 em, wide.
    """
    return single(
        "/MediaBox [0 0 200 200] /Resources << /Font << /F 5 0 R >> >>",
        b"BT /F 10 Tf 20 100 Td [(AB) -500 (BA)] TJ 0 -15 Td (AB) Tj ET",
        (
            "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 0 0] "
            "/FontMatrix [0.01 0 0 0.01 0 0] /FirstChar 65 /LastChar 66 "
            "/Widths [50 50] /Encoding << /Differences [65 /A /B] >> "
            "/CharProcs << /A 6 0 R /B 6 0 R >> /Resources << >> >>"
        ),
        stream("<< ", b"50 0 d0 0 0 50 80 re f"),
    )


def builtin() -> bytes:
    """Return a page showing Symbol's alpha, parenlefttp, ZapfDingbats' a1, a71.

    Each by the font's built-in encoding (ISO 32000-2:2020, D.5, D.6).
    """
    metrics = "/FontBBox [0 -200 1000 800] /Ascent 800 /Descent -200"
    return single(
        "/MediaBox [0 0 200 200] /Resources << /Font << /F1 5 0 R /F2 6 0 R >> >>",
        b"BT /F1 10 Tf 20 100 Td (a\\346) Tj /F2 10 Tf (!l) Tj ET",
        standard("Symbol", 97, 230, "/FontDescriptor 7 0 R "),
        standard("ZapfDingbats", 33, 108, "/FontDescriptor 8 0 R "),
        descriptor("Symbol", 4, metrics),
        descriptor("ZapfDingbats", 4, metrics),
    )


def lines(*rows: tuple[int, float, float, str]) -> bytes:
    """Return a page showing each row: its size, x, baseline y and text."""
    return shown(
        b" ".join(
            f"BT /F {size} Tf {x:g} {y:g} Td ({text}) Tj ET".encode()
            for size, x, y, text in rows
        )
    )


def mapped(*rows: tuple[int, str]) -> bytes:
    """Return a page showing each row: its baseline y and characters, left to right.

    ToUnicode maps codes from 65, at most 26, to the characters.
    """
    characters = sorted({ord(character) for _, text in rows for character in text})
    codes = {character: 65 + index for index, character in enumerate(characters)}
    pairs = [f"<{code:02X}> <{character:04X}>" for character, code in codes.items()]
    return single(
        "/MediaBox [0 0 200 200] /Resources << /Font << /F 5 0 R >> >>",
        b" ".join(
            f"BT /F 10 Tf 20 {y} Td ({text.translate(codes)}) Tj ET".encode()
            for y, text in rows
        ),
        sans(65, 64 + len(codes), "/ToUnicode 7 0 R "),
        SANS,
        stream("<< ", to_unicode(*pairs, last="FF")),
    )


def many() -> bytes:
    """Return a page of 64 lines of 64 A in 2 points, 3 apart, compressed."""
    data = b"BT /F 2 Tf 3 TL 10 195 Td" + (b" (" + b"A" * 64 + b") '") * 64 + b" ET"
    return write(
        [
            CATALOG,
            TREE,
            (
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] "
                "/Resources << /Font << /F 5 0 R >> >> /Contents 4 0 R >>"
            ),
            flate("<< /Filter /FlateDecode ", data),
            sans(65, 70),
            SANS,
        ]
    )


def files() -> dict[str, bytes]:
    """Return each file's path under tests/corpus and its bytes."""
    ab = b"BT /F 12 Tf 72 720 Td (AB) Tj ET"
    letter = "/MediaBox [0 0 612 792]"
    return {
        "blocks/ab.pdf": shown(ab, letter, 600),
        "blocks/ab-rotate-90.pdf": shown(ab, f"{letter} /Rotate 90", 600),
        "blocks/ab-crop.pdf": shown(ab, f"{letter} /CropBox [10 20 600 780]", 600),
        "blocks/order.pdf": form(),
        "blocks/angle.pdf": shown(b"BT /F 10 Tf 0.6 0.8 -0.8 0.6 100 100 Tm (A) Tj ET"),
        "blocks/extent-descriptor.pdf": extents(),
        "blocks/extent-standard.pdf": single(
            "/MediaBox [0 0 200 200] /Resources << /Font << /F 5 0 R >> >>",
            b"BT /F 10 Tf 20 100 Td (A) Tj ET",
            standard("Helvetica", 65, 65),
        ),
        "blocks/extent-type3.pdf": type3(),
        "blocks/flat.pdf": flat(),
        "blocks/to-unicode.pdf": single(
            "/MediaBox [0 0 200 200] /Resources << /Font << /F 5 0 R >> >>",
            b"BT /F 10 Tf 20 100 Td (ABCDEF) Tj ET",
            sans(65, 70, "/Encoding /WinAnsiEncoding /ToUnicode 7 0 R "),
            SANS,
            stream("<< ", SIMPLE_CMAP),
        ),
        "blocks/to-unicode-type0.pdf": wide(cmap=True),
        "blocks/type0.pdf": wide(cmap=False),
        "blocks/names.pdf": single(
            "/MediaBox [0 0 200 200] /Resources << /Font << /F 5 0 R >> >>",
            b"BT /F 10 Tf 20 100 Td (ABCD\\351) Tj ET",
            sans(
                65,
                233,
                "/Encoding << /BaseEncoding /WinAnsiEncoding /Differences "
                "[65 /ntilde /uni0416 /u1F600 /SLnone] >> ",
            ),
            SANS,
        ),
        "blocks/names-builtin.pdf": builtin(),
        "blocks/modes.pdf": shown(b"BT /F 10 Tf 3 Tr 20 100 Td (A) Tj 7 Tr (B) Tj ET"),
        # No bundled face holds a glyph named zzzz.
        # Size 10: B 2.5 after A, 4 up; D 6 up; E, F 3 apart, then A 20; B, C 21.
        "blocks/line.pdf": lines(
            (10, 10, 100, "A"),
            (10, 17.5, 104, "B"),
            (10, 50, 100, "C"),
            (10, 56, 106, "D"),
            (10, 90, 100, "E"),
            (10, 98, 100, "F"),
            (10, 123, 100, "A"),
            (10, 156, 100, "B"),
            (10, 182, 100, "C"),
        ),
        # Below AB: CD 15 apart, 16 apart, in 8 points, and beside it.
        "blocks/paragraph.pdf": lines(
            (10, 10, 150, "AB"),
            (10, 10, 135, "CD"),
            (10, 50, 150, "AB"),
            (10, 50, 134, "CD"),
            (10, 90, 150, "AB"),
            (8, 90, 138, "CD"),
            (10, 130, 150, "AB"),
            (10, 141, 140, "CD"),
        ),
        # Below a line 20 wide, one 15 wide overlapping it by 11, one 10 wide by 8.
        "blocks/columns.pdf": lines(
            (10, 10, 150, "ABCD"),
            (10, 19, 120, "CDE"),
            (10, 70, 150, "ABCD"),
            (10, 82, 120, "EF"),
        ),
        "blocks/lower-first.pdf": lines((10, 20, 50, "CD"), (10, 20, 150, "AB")),
        "blocks/ab-turned-30.pdf": shown(
            b"BT /F 10 Tf 0.8660254 0.5 -0.5 0.8660254 50 100 Tm (AB) Tj ET"
        ),
        # A heading in 20 points across two columns of two paragraphs each.
        "blocks/heading-columns.pdf": lines(
            (20, 10, 170, "EEEEEEEEEE"),
            (10, 10, 140, "AAAA"),
            (10, 10, 110, "BBBB"),
            (10, 90, 140, "CCCC"),
            (10, 90, 110, "DDDD"),
        ),
        # Sizes 17 down to 11 above BBB in 10 points.
        "blocks/headings.pdf": lines(
            *((size, 10, 180 - 25 * (17 - size), "A") for size in range(17, 10, -1)),
            (10, 10, 10, "BBB"),
        ),
        "blocks/many.pdf": many(),
        # Right-to-left words, written as read, reversed to be shown left to right.
        "blocks/rtl-word.pdf": mapped((100, SHALOM[::-1])),
        "blocks/rtl-mixed.pdf": mapped(
            (150, f"abc {SHALOM[::-1]} def"),
            (100, f"123 {SHALOM[::-1]}"),
        ),
        "blocks/rtl-order.pdf": mapped(
            (150, f"{OLAM[::-1]} abc 123 {SHALOM[::-1]}"),
            (100, f"2-1 {ARABIC[::-1]}"),
            (50, f"ab {SHALOM[::-1]} cd"),
        ),
        "blocks/rtl-lines.pdf": mapped(
            (150, f"{OLAM[::-1]} {SHALOM[::-1]}"),
            (135, f"{SHALOM[::-1]} {OLAM[::-1]}"),
        ),
        "blocks/rtl-forms.pdf": mapped((100, FORMS[::-1])),
        "blocks/rtl-solve.pdf": mapped((100, SOLVED.translate(CLASSES))),
        "blocks/rtl-costly.pdf": mapped(
            *((30 * row, COSTLY.translate(CLASSES)) for row in range(300))
        ),
        "blocks/unheld-invisible.pdf": single(
            "/MediaBox [0 0 200 200] /Resources << /Font << /F 5 0 R >> >>",
            b"BT /F 10 Tf 3 Tr 20 100 Td (A) Tj ET",
            sans(65, 65, "/Encoding << /Differences [65 /zzzz] >> "),
            SANS,
        ),
    }
