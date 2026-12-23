"""Corpus files of how text finds its glyphs."""

from blocks import to_unicode
from pdf import BINARY, document, stream
from redact import ID, SLTEST, described, program, truetype, type0

# The 12 standard fonts not Symbol or ZapfDingbats (9.6.2.2).
LATIN = [
    "Courier",
    "Courier-Bold",
    "Courier-Oblique",
    "Courier-BoldOblique",
    "Helvetica",
    "Helvetica-Bold",
    "Helvetica-Oblique",
    "Helvetica-BoldOblique",
    "Times-Roman",
    "Times-Bold",
    "Times-Italic",
    "Times-BoldItalic",
]
JAPAN1 = "<< /Registry (Adobe) /Ordering (Japan1) /Supplement 2 >>"
# Each of LATIN's I, 400 wide and 200 high, in a 240 by 170 cell.
FACES = " ".join(
    f"/F{i} 1 Tf 400 0 0 200 {10 + 240 * (i % 4)} {360 - 170 * (i // 4)} Tm (I) Tj"
    for i in range(len(LATIN))
)


# In LATIN's order, fonts not standard that pick its faces: by an alias Acrobat
# documents (PDF Reference 1.7, Appendix H), else their name, FontWeight or
# ItalicAngle, Flags of no style.
STYLED = [
    "CourierNew",
    "CourierNew,Bold",
    "CourierNew,Italic",
    "CourierNew,BoldItalic",
    "Arial",
    "SLHeavy 32 700 0",
    "SLSlanted 32 400 -12",
    "Arial,BoldItalic",
    "TimesNewRoman",
    "SLText-Bold 34 400 0",
    "TimesNewRoman,Italic",
    "SLText-BoldItalic 34 400 0",
]


def styled(at: int, given: str) -> list[str]:
    """Return the font `given` of STYLED, object `at`, and any descriptor after it."""
    match given.split():
        case [name]:
            return [f"<< /Type /Font /Subtype /Type1 /BaseFont /{name} >>"]
        case [name, flags, weight, angle]:
            return [
                (
                    f"<< /Type /Font /Subtype /Type1 /BaseFont /{name} /FirstChar 73 "
                    f"/LastChar 73 /Widths [300] /FontDescriptor {at + 1} 0 R >>"
                ),
                (
                    f"<< /Type /FontDescriptor /FontName /{name} /Flags {flags} "
                    f"/FontWeight {weight} /ItalicAngle {angle} /FontBBox [0 -200 1000 "
                    "800] /Ascent 800 /Descent -200 /CapHeight 700 /StemV 80 >>"
                ),
            ]
        case _:
            raise ValueError(given)


def styles() -> list[str | bytes]:
    """Return objects 3 on: a page of STYLED's I each, as bundled-faces.pdf's."""
    fonts: list[str | bytes] = []
    named = []
    for i, given in enumerate(STYLED):
        named.append(f"/F{i} {5 + len(fonts)} 0 R")
        fonts += styled(5 + len(fonts), given)
    return [
        page("980 530", " ".join(named)),
        stream("<< ", f"0 0 1 rg BT {FACES} ET".encode()),
        *fonts,
    ]


def page(size: str, fonts: str) -> str:
    """Return a page of `size` under object 2, its content object 4, with `fonts`."""
    return (
        f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {size}] /Resources << /Font "
        f"<< {fonts} >> >> /Contents 4 0 R >>"
    )


def cid_font(gids: str) -> list[str | bytes]:
    """Return objects 5 to 7: a CIDFont of squares by the CIDToGIDMap `gids`."""
    ttf = truetype()
    return [
        (
            "<< /Type /Font /Subtype /CIDFontType2 /BaseFont /SLTest /CIDSystemInfo "
            f"{JAPAN1} /FontDescriptor 6 0 R /DW 1000 /CIDToGIDMap {gids} >>"
        ),
        (
            "<< /Type /FontDescriptor /FontName /SLTest /Flags 4 /FontBBox [0 0 1000 "
            "1000] /ItalicAngle 0 /Ascent 800 /Descent 0 /CapHeight 800 /StemV 80 "
            "/FontFile2 7 0 R >>"
        ),
        stream(f"<< /Length1 {len(ttf)} ", ttf),
    ]


def not_embedded(
    encoding: str, cid: str, system: str, widths: str, codes: str
) -> list[str | bytes]:
    """Return objects 3 on: `codes` in a Type 0 font not embedded, then a73 (D.6)."""
    return [
        page("100 100", "/F 5 0 R /Z 8 0 R"),
        stream(
            "<< ",
            f"0 0 1 rg BT /F 20 Tf 10 50 Td <{codes}> Tj /Z 20 Tf (n) Tj ET".encode(),
        ),
        (
            f"<< /Type /Font /Subtype /Type0 /BaseFont /SLTest /Encoding /{encoding} "
            "/DescendantFonts [6 0 R] >>"
        ),
        (
            f"<< /Type /Font /Subtype /{cid} /BaseFont /SLTest /CIDSystemInfo {system} "
            f"/FontDescriptor 7 0 R /DW 1000 /W [{widths}] >>"
        ),
        (
            "<< /Type /FontDescriptor /FontName /SLTest /Flags 4 /FontBBox [0 0 1000 "
            "1000] /ItalicAngle 0 /Ascent 800 /Descent 0 /CapHeight 800 /StemV 80 >>"
        ),
        "<< /Type /Font /Subtype /Type1 /BaseFont /ZapfDingbats >>",
    ]


def twice(name: str) -> list[str | bytes]:
    """Return objects 3 on: `name` twice at 80 points, not embedded, of Widths 1000."""
    return [
        page("150 100", "/F 5 0 R"),
        stream("<< ", b"0 0 1 rg BT /F 80 Tf 10 25 Td (AA) Tj ET"),
        (
            "<< /Type /Font /Subtype /Type1 /BaseFont /SLSans /FirstChar 65 /LastChar "
            f"65 /Widths [1000] /Encoding << /Differences [65 /{name}] >> "
            "/FontDescriptor 6 0 R >>"
        ),
        (
            "<< /Type /FontDescriptor /FontName /SLSans /Flags 32 /FontBBox [0 -250 "
            "1000 1000] /ItalicAngle 0 /Ascent 750 /Descent -250 /CapHeight 700 "
            "/StemV 80 >>"
        ),
    ]


def line(shown: str, *fonts: str | bytes, named: str = "/F 5 0 R") -> list[str | bytes]:
    """Return objects 3 on: a page showing `shown` at 20 points from 10, 50 in F."""
    return [
        page("100 100", named),
        stream("<< ", f"0 0 1 rg BT /F 20 Tf 10 50 Td {shown} Tj ET".encode()),
        *fonts,
    ]


def serif(
    shown: str, *fonts: str | bytes, file: str = "", flags: int = 6
) -> list[str | bytes]:
    """Return line()'s of `fonts` and the descriptor of `flags`, serif, object 6."""
    font, *rest = fonts
    return line(
        shown,
        font,
        (
            f"<< /Type /FontDescriptor /FontName /SLSerif /Flags {flags} /FontBBox [0 "
            "0 1000 1000] /ItalicAngle 0 /Ascent 800 /Descent 0 /CapHeight 800 /StemV "
            f"80 {file}>>"
        ),
        *rest,
    )


def composite(
    shown: str, *pairs: str, program: bytes = b"", flags: int = 6
) -> list[str | bytes]:
    """Return serif()'s in a Type 0 font, `pairs` its ToUnicode, of any `program`.

    CIDs 1 to 3 are 300, 400 and 700 wide, others 1000.
    """
    return serif(
        shown,
        (
            "<< /Type /Font /Subtype /Type0 /BaseFont /SLSerif /Encoding /Identity-H "
            "/ToUnicode 8 0 R /DescendantFonts [7 0 R] >>"
        ),
        (
            "<< /Type /Font /Subtype /CIDFontType2 /BaseFont /SLSerif /CIDSystemInfo "
            "<< /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> "
            "/FontDescriptor 6 0 R /DW 1000 /W [1 [300 400 700]] >>"
        ),
        stream("<< ", to_unicode(*pairs)),
        *([stream(f"<< /Length1 {len(program)} ", program)] if program else []),
        file="/FontFile2 9 0 R " if program else "",
        flags=flags,
    )


def nine(codes: list[str]) -> str:
    """Return operands of `codes`, four, four 30 above and one 30 below the first."""
    first, second, last = codes[:4], codes[4:8], codes[8:]
    return (
        f"<{''.join(first)}> Tj 0 30 Td <{''.join(second)}> Tj 0 -60 Td "
        f"<{''.join(last)}>"
    )


def twofold(code: str) -> str:
    """Return operands of `code` twice, then, F selected again, once below."""
    return f"<{code * 2}> Tj /F 20 Tf 0 -30 Td <{code}>"


def absent(name: str) -> list[str | bytes]:
    """Return AB in TrueType `name`, not embedded, of no Widths and descriptor."""
    return line(
        "(AB)",
        (
            f"<< /Type /Font /Subtype /TrueType /BaseFont /{name} /Encoding "
            "/WinAnsiEncoding >>"
        ),
    )


def own(rest: str = "", descriptor: int = 6) -> str:
    """Return the embedded Type 1 font SLTest, codes 1 to 65 1000 wide."""
    return (
        "<< /Type /Font /Subtype /Type1 /BaseFont /SLTest /FirstChar 1 /LastChar 65 "
        f"/Widths [{' '.join(['1000'] * 65)}] {rest}/FontDescriptor {descriptor} 0 R >>"
    )


# Of a Type 1 program: code 1 is A and 65, StandardEncoding's A, eacute.
OWN = (
    b"256 array 0 1 255 {1 index exch /.notdef put} for\n"
    b"dup 1 /A put\ndup 65 /eacute put\nreadonly"
)
THOUSAND = b"\xfa\x7c"
# The glyphs only the fixed-pitch bundled faces hold, by the character each shows.
FIXED = {
    0x15E: "Scedilla",
    0x15F: "scedilla",
    0x130: "Idot",
    0x1E6: "Gcaron",
    0x1E7: "gcaron",
    0x132: "IJ",
    0x133: "ij",
    0x20A4: "lira",
    0x211E: "prescription",
}
# FixedPitch and ForceBold (9.8.2).
FIXED_BOLD = 0x40001


def mapped(
    shown: str, flags: int, *cmaps: tuple[int, int, list[int]], differing: bool = False
) -> list[str | bytes]:
    """Return line()'s in an embedded TrueType font of `cmaps` without Encoding.

    G is the same font, `differing` in that its Differences name code 65 B. Without
    `cmaps` its program cannot be used.
    """
    ttf = truetype(cmaps=cmaps) if cmaps else b"no font program"
    widths = " ".join(["1000"] * 142)
    font = (
        "<< /Type /Font /Subtype /TrueType /BaseFont /SLTest /FirstChar 1 /LastChar "
        f"142 /Widths [{widths}] /FontDescriptor 6 0 R"
    )
    return line(
        shown,
        f"{font} >>",
        (
            f"<< /Type /FontDescriptor /FontName /SLTest /Flags {flags} /FontBBox [0 0 "
            "1000 1000] /ItalicAngle 0 /Ascent 800 /Descent 0 /CapHeight 800 /StemV "
            "80 /FontFile2 7 0 R >>"
        ),
        stream(f"<< /Length1 {len(ttf)} ", ttf),
        *([f"{font} /Encoding << /Differences [65 /B] >> >>"] if differing else []),
        named=f"/F 5 0 R{' /G 8 0 R' if differing else ''}",
    )


FILES: dict[str, list[str | bytes]] = {
    # A symbolic font whose only cmap is (3,1), mapping 0xF041, not 0x41, to the square.
    "render/text-truetype-symbol-unicode.pdf": [
        page("100 100", "/F 5 0 R"),
        stream("<< ", b"1 0 0 rg BT /F 50 Tf 25 30 Td (A) Tj ET"),
        (
            "<< /Type /Font /Subtype /TrueType /BaseFont /SLTest /FirstChar 65 "
            "/LastChar 65 /Widths [1000] /FontDescriptor 6 0 R >>"
        ),
        (
            "<< /Type /FontDescriptor /FontName /SLTest /Flags 4 /FontBBox [0 0 1000 "
            "1000] /ItalicAngle 0 /Ascent 800 /Descent 0 /CapHeight 800 /StemV 80 "
            "/FontFile2 7 0 R >>"
        ),
        stream(f"<< /Length1 {len(truetype(0xF041))} ", truetype(0xF041)),
    ],
    "render/bundled-faces.pdf": [
        page(
            "980 530",
            " ".join(f"/F{i} {5 + i} 0 R" for i in range(len(LATIN))),
        ),
        stream("<< ", f"0 0 1 rg BT {FACES} ET".encode()),
        *(f"<< /Type /Font /Subtype /Type1 /BaseFont /{name} >>" for name in LATIN),
    ],
    "render/bundled-styles.pdf": styles(),
    "render/bundled-notdef.pdf": [
        page("100 100", "/F 8 0 R"),
        stream("<< ", b"1 0 0 rg BT /F 20 Tf 50 70 Td <0101> Tj ET"),
        # CID 231 alone is the square.
        *cid_font("9 0 R"),
        (
            "<< /Type /Font /Subtype /Type0 /BaseFont /SLTest /Encoding 10 0 R "
            "/DescendantFonts [5 0 R] >>"
        ),
        stream("<< ", b"\0\0" * 231 + b"\0\1"),
        stream(
            f"<< /Type /CMap /CMapName /SLNotdef /CIDSystemInfo {JAPAN1} ",
            b"/CIDInit /ProcSet findresource begin 12 dict begin begincmap\n"
            b"/CMapName /SLNotdef def /CMapType 1 def /WMode 1 def\n"
            b"/90ms-RKSJ-H usecmap\n"
            b"endcmap CMapName currentdict /CMap defineresource pop end end",
        ),
    ],
    "render/bundled-symbolic.pdf": [
        page("100 100", "/F 5 0 R"),
        stream("<< ", b"0 0 1 rg BT /F 40 Tf 10 30 Td (A) Tj ET"),
        (
            "<< /Type /Font /Subtype /TrueType /BaseFont /SLSymbol /FirstChar 65 "
            "/LastChar 65 /Widths [500] /FontDescriptor 6 0 R >>"
        ),
        (
            "<< /Type /FontDescriptor /FontName /SLSymbol /Flags 4 /FontBBox [0 0 "
            "1000 1000] /ItalicAngle 0 /Ascent 800 /Descent 0 /CapHeight 800 "
            "/StemV 80 >>"
        ),
    ],
    # Helvetica-Bold's at and I, then Courier's I twice, without Widths.
    "render/standard-face-widths.pdf": [
        page("100 100", "/F1 5 0 R /F2 6 0 R"),
        stream(
            "<< ",
            b"0 0 1 rg BT /F1 40 Tf 5 60 Td (@I) Tj /F2 50 Tf 0 -50 Td (II) Tj ET",
        ),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold >>",
        "<< /Type /Font /Subtype /Type1 /BaseFont /Courier >>",
    ],
    # Helvetica's I, its font a direct dictionary.
    "render/standard-direct.pdf": [
        page("100 100", "/F << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>"),
        stream("<< ", b"0 0 1 rg BT /F 100 Tf 10 10 Td (I) Tj ET"),
    ],
    # Symbol's code 0xA8.
    "render/standard-symbol.pdf": [
        page("100 100", "/F 5 0 R"),
        stream("<< ", b"0 0 1 rg BT /F 60 Tf 10 20 Td <A8> Tj ET"),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Symbol >>",
    ],
    # alpha, which only the bundled Symbol face holds, in Helvetica without Widths.
    "render/standard-borrowed-glyph.pdf": [
        page("100 100", "/F 5 0 R"),
        stream("<< ", b"BT /F 40 Tf 10 30 Td (A) Tj ET"),
        (
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding "
            "<< /Differences [65 /alpha] >> >>"
        ),
    ],
    # Ccaron alone, invisible, in Helvetica without Widths.
    "render/standard-missing-glyph-mode-3.pdf": [
        page("100 100", "/F 5 0 R"),
        stream("<< ", b"BT /F 40 Tf 3 Tr 10 30 Td (A) Tj ET"),
        (
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding "
            "<< /Differences [65 /Ccaron] >> >>"
        ),
    ],
    # The same in a font not standard, whose Widths give Ccaron none, then a fill.
    "render/fallback-missing-glyph-mode-3.pdf": [
        page("100 100", "/F 5 0 R"),
        stream(
            "<< ",
            b"BT /F 40 Tf 3 Tr 10 30 Td (A) Tj ET 1 0 0 rg 80 80 20 20 re f",
        ),
        (
            "<< /Type /Font /Subtype /Type1 /BaseFont /SLTest /FirstChar 65 "
            "/Widths [null] /Encoding << /Differences [65 /Ccaron] >> >>"
        ),
    ],
    # A clip of text in an embedded Type 0 font of 90ms-RKSJ-H, then a fill.
    "render/predefined-cmap-clip.pdf": [
        page("100 100", "/F 5 0 R"),
        stream(
            "<< ",
            b"BT /F 40 Tf 7 Tr 30 30 Td <41> Tj ET 0 0 1 rg 0 0 100 100 re f",
        ),
        *type0("90ms-RKSJ-H", embedded=True),
    ],
    # The same font by a CIDToGIDMap of glyph 0 alone: glyph 1, the square, is
    # shown by no code.
    "optimize/subset-predefined-cmap.pdf": [
        page("100 100", "/F 8 0 R"),
        stream("<< ", b"BT /F 20 Tf 20 50 Td <41> Tj ET"),
        *cid_font("9 0 R"),
        (
            "<< /Type /Font /Subtype /Type0 /BaseFont /SLTest /Encoding /90ms-RKSJ-H "
            "/DescendantFonts [5 0 R] >>"
        ),
        stream("<< ", b"\0\0" * 792),
    ],
    # Greek, Cyrillic and Central European names the Latin faces lack, then I.
    "render/fallback-missing-scripts.pdf": [
        page("100 100", "/F 5 0 R"),
        stream("<< ", b"0 0 1 rg BT /F 40 Tf 10 30 Td (ABCI) Tj ET"),
        (
            "<< /Type /Font /Subtype /Type1 /BaseFont /SLScripts /FirstChar 65 "
            "/LastChar 73 /Widths [250 400 800 0 0 0 0 0 278] /Encoding << "
            "/Differences [65 /alpha /afii10017 /Ccaron] >> /FontDescriptor 6 0 R >>"
        ),
        (
            "<< /Type /FontDescriptor /FontName /SLScripts /Flags 32 /FontBBox [-200 "
            "-250 1100 1000] /ItalicAngle 0 /Ascent 750 /Descent -250 /CapHeight 700 "
            "/StemV 80 >>"
        ),
    ],
    # Glyphs only another bundled face holds: Symbol's alpha, the fixed-pitch Gcaron.
    "render/fallback-symbol-glyph.pdf": twice("alpha"),
    "render/fallback-fixed-glyph.pdf": twice("Gcaron"),
    # Embedded Helvetica without Widths: its program's Gcaron, 1500 wide by sbw, then I.
    "render/standard-program-widths.pdf": [
        page("100 100", "/F 5 0 R"),
        stream("<< ", b"0 0 1 rg BT /F 20 Tf 10 50 Td (AI) Tj ET"),
        (
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding << "
            "/Differences [65 /Gcaron] >> /FontDescriptor 6 0 R >>"
        ),
        described("Helvetica", 7),
        program(
            glyphs=(("Gcaron", b"\xff\0\0\x05\xdc"), ("I", b"\xf8\xec")),
            sbw={"Gcaron"},
        ),
    ],
    # As a TrueType Arial: its program's A, 1000 wide by its one advance, twice.
    "render/standard-program-widths-truetype.pdf": [
        page("100 100", "/F 5 0 R"),
        stream("<< ", b"0 0 1 rg BT /F 20 Tf 10 50 Td (AA) Tj ET"),
        "<< /Type /Font /Subtype /TrueType /BaseFont /Arial /FontDescriptor 6 0 R >>",
        (
            "<< /Type /FontDescriptor /FontName /Arial /Flags 32 /FontBBox [0 0 1000 "
            "1000] /ItalicAngle 0 /Ascent 800 /Descent 0 /CapHeight 800 /StemV 80 "
            "/FontFile2 7 0 R >>"
        ),
        stream(f"<< /Length1 {len(truetype(metrics=1))} ", truetype(metrics=1)),
    ],
    # Invisible text of no Widths, then Helvetica's I.
    "render/fallback-unknown-advance.pdf": [
        page("100 100", "/F 5 0 R /H 7 0 R"),
        stream("<< ", b"BT /F 40 Tf 3 Tr 10 30 Td (A) Tj /H 40 Tf 0 Tr (I) Tj ET"),
        "<< /Type /Font /Subtype /Type1 /BaseFont /SLText /FontDescriptor 6 0 R >>",
        (
            "<< /Type /FontDescriptor /FontName /SLText /Flags 32 /FontBBox [0 0 1000 "
            "1000] /ItalicAngle 0 /Ascent 800 /Descent 0 /CapHeight 800 /StemV 80 >>"
        ),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
    ],
    "render/composite-not-embedded-widths.pdf": not_embedded(
        "Identity-H",
        "CIDFontType2",
        "<< /Registry (Adobe) /Ordering (Identity) /Supplement 0 >>",
        "65 [500]",
        "00410042",
    ),
    # 90ms-RKSJ-H maps <41> to CID 264 and <8260> to 790.
    "render/composite-not-embedded-cmap.pdf": not_embedded(
        "90ms-RKSJ-H", "CIDFontType0", JAPAN1, "790 [500]", "418260"
    ),
    "render/widths-standard-tab.pdf": line(
        "(A\\tB)",
        (
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding "
            "/WinAnsiEncoding >>"
        ),
    ),
    "render/widths-absent-calibri.pdf": absent("Calibri"),
    "render/widths-absent-arialmt.pdf": absent("ArialMT"),
    # Without Widths: alpha, which only the bundled Symbol holds, Ccaron, which none
    # does, and I.
    "render/widths-absent-lent.pdf": line(
        "(ABC)",
        (
            "<< /Type /Font /Subtype /Type1 /BaseFont /SLText /Encoding "
            "<< /Differences [65 /alpha /Ccaron /I] >> >>"
        ),
    ),
    # A, 600 wide, ! by .notdef, 1000 wide, and B, 600 wide, by the program alone.
    "render/widths-absent-embedded.pdf": line(
        "(A!B)",
        (
            "<< /Type /Font /Subtype /Type1 /BaseFont /SLTest /Encoding "
            "/WinAnsiEncoding /FontDescriptor 6 0 R >>"
        ),
        described("SLTest", 7),
        program(glyphs=(("A", b"\xf8\xec"), ("B", b"\xf8\xec"))),
    ),
    "render/composite-to-unicode.pdf": composite(twofold("0003"), "<0003> <0041>"),
    # The same characters in a simple font of the same descriptor and width.
    "render/composite-to-unicode-simple.pdf": serif(
        twofold("41"),
        (
            "<< /Type /Font /Subtype /Type1 /BaseFont /SLSerif /FirstChar 65 /LastChar "
            "65 /Widths [700] /Encoding /WinAnsiEncoding /FontDescriptor 6 0 R >>"
        ),
    ),
    "render/composite-to-unicode-unusable.pdf": composite(
        twofold("0003"), "<0003> <0041>", program=b"no font program"
    ),
    # A code ToUnicode lacks, one of AA, one of U+0414, then A.
    "render/composite-to-unicode-undrawn.pdf": composite(
        "<0001000200040003>",
        "<0002> <00410041>",
        "<0003> <0041>",
        "<0004> <0414>",
    ),
    "render/composite-to-unicode-fixed.pdf": composite(
        nine([f"{cid:04X}" for cid in range(4, 13)]),
        *(f"<{cid:04X}> <{character:04X}>" for cid, character in enumerate(FIXED, 4)),
        flags=FIXED_BOLD,
    ),
    "render/composite-to-unicode-fixed-simple.pdf": serif(
        nine([f"{code:02X}" for code in range(65, 74)]),
        (
            "<< /Type /Font /Subtype /Type1 /BaseFont /SLSerif /FirstChar 65 /LastChar "
            f"73 /Widths [{' '.join(['1000'] * 9)}] /Encoding << /Differences [65 "
            f"/{' /'.join(FIXED.values())}] >> /FontDescriptor 6 0 R >>"
        ),
        flags=FIXED_BOLD,
    ),
    # Squares, G's, on three lines, the first also with one of 90ms-RKSJ-H before it.
    "render/predefined-cmap-lost.pdf": [
        page("100 100", "/F 5 0 R /G 10 0 R"),
        stream(
            "<< ",
            b"0 0 1 rg BT /G 20 Tf 10 70 Td (A) Tj /F 20 Tf <41> Tj /G 20 Tf (A) Tj "
            b"0 -30 Td (A) Tj ET 1 0 0 rg 80 80 20 20 re f "
            b"0 0 1 rg BT 10 10 Td (A) Tj ET",
        ),
        *type0("90ms-RKSJ-H", embedded=True),
        str(SLTEST[0]).replace("6 0 R", "11 0 R"),
        described("SLTest", 12),
        program(),
    ],
    # F has no ToUnicode, G one of code 1 alone; H's program is of StandardEncoding.
    "render/text-own-encoding-type1.pdf": line(
        "<014102> Tj /G 20 Tf 0 -30 Td <0141> Tj /H 20 Tf <27>",
        own(),
        described("SLTest", 7),
        program(encoding=OWN, glyphs=(("A", THOUSAND), ("eacute", THOUSAND))),
        own("/ToUnicode 9 0 R "),
        stream("<< ", to_unicode("<01> <0058>", last="FF")),
        own(descriptor=11),
        described("SLTest", 12),
        program(glyphs=(("quoteright", THOUSAND),)),
        named="/F 5 0 R /G 8 0 R /H 10 0 R",
    ),
    "render/text-own-encoding-differences.pdf": line(
        "<0141>",
        own("/Encoding << /Differences [1 /B] >> "),
        described("SLTest", 7),
        program(encoding=OWN, glyphs=(("B", THOUSAND), ("eacute", THOUSAND))),
    ),
    # Glyph 1 is code 65 by (1,0) and (3,0), U+00E9 and U+0416 by (3,1).
    "render/text-truetype-symbolic-unicode.pdf": mapped(
        "(AB)", 4, (1, 0, [0x41]), (3, 0, [0xF041]), (3, 1, [0xE9, 0x416])
    ),
    # Glyph 1 is code 8E by both, eacute in Mac OS Roman.
    "render/text-truetype-symbolic-roman.pdf": mapped(
        "<8E41>", 4, (1, 0, [0x8E]), (3, 0, [0xF08E])
    ),
    "render/text-truetype-symbolic-only.pdf": mapped(
        "(AB)", 4, (3, 0, [0xF041, 0xF042])
    ),
    "render/text-truetype-nonsymbolic.pdf": mapped(
        "(A') Tj /G 20 Tf (A')",
        32,
        (3, 1, [0x41, 0x42, 0x2019]),
        differing=True,
    ),
    "render/text-truetype-nonsymbolic-unusable.pdf": mapped("(A')", 32),
}


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    return {
        name: document(
            [
                "<< /Type /Catalog /Pages 2 0 R >>",
                "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
                *bodies,
            ],
            header=b"%PDF-2.0\n" + BINARY,
            eol=b" \n",
            trailer=f"<< /Size {{size}} /Root 1 0 R /ID [{ID} {ID}] >>",
        )
        for name, bodies in FILES.items()
    }
