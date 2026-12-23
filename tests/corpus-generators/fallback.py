"""Corpus files of how text finds its glyphs."""

import struct
from collections.abc import Sequence

from pdf import BINARY, document, stream
from redact import ID, described, program, truetype, type0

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


def index(items: Sequence[bytes]) -> bytes:
    """Return a CFF INDEX of `items`, its offsets one byte (Adobe TN 5176, 5)."""
    if not items:
        return b"\0\0"
    offsets = [1]
    for item in items:
        offsets.append(offsets[-1] + len(item))
    return struct.pack(">HB", len(items), 1) + bytes(offsets) + b"".join(items)


def integer(value: int) -> bytes:
    """Return `value` as a CFF DICT operand of 5 bytes (Adobe TN 5176, 4)."""
    return b"\x1d" + struct.pack(">i", value)


def cff(
    *, top: bytes = b"", private: bytes = b"", charstrings: bytes | None = None
) -> bytes:
    """Return a bare CFF program (Adobe TN 5176) of SLTest: glyph 1, A, the square.

    `top` starts its Top DICT, `private` ends its Private DICT and `charstrings`, if
    given, is its CharStrings operand. Without them it is render/font-cff.cff.
    """
    # 1000 endchar; 1000 100 0 rmoveto 800 hlineto 800 vlineto -800 hlineto endchar.
    glyphs = index(
        [
            b"\x1c\x03\xe8\x0e",
            b"\x1c\x03\xe8\xef\x8b\x15\x1c\x03\x20\x06\x1c\x03\x20\x07\x1c\xfc\xe0\x06\x0e",
        ]
    )
    # defaultWidthX 1000, nominalWidthX 0.
    dictionary = integer(1000) + b"\x14" + integer(0) + b"\x15" + private

    def topped(charset: int) -> bytes:
        """Return the Top DICT INDEX, the charset at `charset`, the rest after it."""
        where = charstrings or integer(charset + 3)
        return index(
            [
                top
                + integer(charset)
                + b"\x0f"
                + where
                + b"\x11"
                + integer(len(dictionary))
                + integer(charset + 3 + len(glyphs))
                + b"\x12"
            ]
        )

    head = b"\x01\x00\x04\x04" + index([b"SLTest"])
    # Empty String and Global Subr INDEXes; charset format 0 naming glyph 1 A, SID 34.
    charset = len(head) + len(topped(0)) + 4
    return head + topped(charset) + b"\0\0\0\0" + b"\0\0\x22" + glyphs + dictionary


def name(postscript: str) -> bytes:
    """Return a name table of `postscript` as name ID 6 (ISO/IEC 14496-22, 5.2.7)."""
    text = postscript.encode("utf-16-be")
    return struct.pack(">3H6H", 0, 1, 18, 3, 1, 0x409, 6, len(text), 0) + text


def collection(*fonts: bytes) -> bytes:
    """Return a TrueType collection 1.0 of `fonts` (ISO/IEC 14496-22, 5.1)."""
    starts, body = [], b""
    for font in fonts:
        starts.append(12 + 4 * len(fonts) + len(body))
        count = int.from_bytes(font[4:6])
        body += font[:12]
        for at in range(12, 12 + 16 * count, 16):
            moved = int.from_bytes(font[at + 8 : at + 12]) + starts[-1]
            body += (
                font[at : at + 8] + struct.pack(">I", moved) + font[at + 12 : at + 16]
            )
        body += font[12 + 16 * count :]
    head = struct.pack(f">4s2HI{len(fonts)}I", b"ttcf", 1, 0, len(fonts), *starts)
    return head + body


def program_page(
    file: str, program: bytes | None, after: bytes = b""
) -> list[str | bytes]:
    """Return objects 3 on: (A) at 20 points from 50, 40, then `after`, in SLTest.

    Its `program` is the stream `file`, FontFile2 or FontFile3 of Type1C, if any.
    """
    subtype, extra = ("TrueType", "/Length1 {} ")
    if file == "FontFile3":
        subtype, extra = ("Type1", "/Subtype /Type1C ")
    return [
        page("200 100", "/F 5 0 R"),
        stream("<< ", b"1 0 0 rg BT /F 20 Tf 50 40 Td (A) Tj ET" + after),
        (
            f"<< /Type /Font /Subtype /{subtype} /BaseFont /SLTest /FirstChar 65 "
            "/LastChar 65 /Widths [1000] /Encoding /WinAnsiEncoding "
            "/FontDescriptor 6 0 R >>"
        ),
        (
            "<< /Type /FontDescriptor /FontName /SLTest /Flags 32 /FontBBox [0 0 1000 "
            "1000] /ItalicAngle 0 /Ascent 800 /Descent 0 /CapHeight 800 /StemV 80"
            f"{'' if program is None else f' /{file} 7 0 R'} >>"
        ),
        *(
            []
            if program is None
            else [stream("<< " + extra.format(len(program)), program)]
        ),
    ]


# truetype()'s square, and a bar of it 200 high.
SQUARE = struct.pack(
    ">5h2H4B8h", 1, 100, 0, 900, 800, 3, 0, 1, 1, 1, 1, 100, 0, 800, 0, 0, 800, 0, -800
)
BAR = struct.pack(
    ">5h2H4B8h", 1, 100, 0, 900, 200, 3, 0, 1, 1, 1, 1, 100, 0, 800, 0, 0, 200, 0, -200
)
FILES: dict[str, list[str | bytes]] = {
    # ISO/IEC 14496-22, 5.1: one font in a collection; of two, the one named SLTest.
    "render/text-truetype-collection.pdf": program_page(
        "FontFile2", collection(truetype())
    ),
    "render/text-truetype-collection-named.pdf": program_page(
        "FontFile2",
        collection(
            truetype(changed={b"glyf": BAR + b"\0\0", b"name": name("SLTest-Bar")}),
            truetype(changed={b"name": name("SLTest")}),
        ),
    ),
    # Adobe TN 5176, 4: malformed reals in the Top and Private DICTs, a Private DICT
    # cut within an operand, and a malformed CharStrings operand.
    "render/text-cff-real-top.pdf": program_page(
        "FontFile3", cff(top=b"\x1e\xff\x0c\x03")
    ),
    "render/text-cff-real-private.pdf": program_page(
        "FontFile3", cff(private=b"\x1e\xdf\x0a")
    ),
    "render/text-cff-private-cut.pdf": program_page(
        "FontFile3", cff(private=b"\x1c\x03")
    ),
    "render/text-cff-real-charstrings.pdf": program_page(
        "FontFile3", cff(charstrings=b"\x1e\xdf")
    ),
    # ISO/IEC 14496-22, 5.3.3: glyph 1's offset above the next, then past glyf; a
    # blue square after the text.
    "render/text-truetype-loca-descending.pdf": program_page(
        "FontFile2",
        truetype(
            changed={
                b"glyf": bytes(4) + SQUARE + b"\0\0",
                b"loca": struct.pack(">3I", 0, 4, 0),
            }
        ),
    ),
    "render/text-truetype-loca-past.pdf": program_page(
        "FontFile2",
        truetype(changed={b"loca": struct.pack(">3I", 0, 100, len(SQUARE) + 2)}),
        b" 0 0 1 rg 150 70 20 20 re f",
    ),
    # An empty program, and none.
    "render/text-program-empty.pdf": program_page("FontFile2", b""),
    "render/text-program-absent.pdf": program_page("FontFile2", None),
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
