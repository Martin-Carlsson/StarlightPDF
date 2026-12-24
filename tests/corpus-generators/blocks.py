"""Corpus files of tests/corpus/blocks: characters with their text and boxes.

Unless noted, a 200 by 200 page shows text at 20, 100 in 10 points, each code 500
wide and its font 0.8 em above the baseline and 0.2 em below, so each character is
5 wide, 10 high and its top at 92 from the page's top.
"""

from pdf import stream, write
from redact import SANS, type0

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
        "blocks/unheld-invisible.pdf": single(
            "/MediaBox [0 0 200 200] /Resources << /Font << /F 5 0 R >> >>",
            b"BT /F 10 Tf 3 Tr 20 100 Td (A) Tj ET",
            sans(65, 65, "/Encoding << /Differences [65 /zzzz] >> "),
            SANS,
        ),
    }
