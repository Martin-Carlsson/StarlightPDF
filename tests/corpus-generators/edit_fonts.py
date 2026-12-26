"""Corpus files of tests/corpus/edit: the fonts of edited text.

Each page shows A, fi of one code, and B in 10 points from 20, 100, unless noted. Its
font has the glyphs of `CODES` in order, numbers 0 to 7: two codes before B's read as B
but have no glyph, and one after it, the one shown, is of a smaller glyph.
"""

from blocks import single, to_unicode
from edit import BOX, simple
from fonts import Font
from pdf import stream, write
from redact import content, pair, shown

# Glyph 0 is .notdef, E empty and U+FB01 the one of fi. Every advance differs from the
# PDF's widths.
CODES = Font(
    postscript="SLCodes-Regular",
    glyphs=[
        ("E", 0, 0, 1000),
        ("\ufb01", 700, 700, 1000),
        ("A", 400, 700, 1000),
        ("B", 500, 700, 1000),
        ("b", 300, 500, 1000),
        ("f", 200, 700, 1000),
        ("i", 100, 700, 1000),
    ],
)
# Each glyph's code in a simple font, its name, its width in 1/100 em and its text.
SIMPLE = (
    (33, "zzzz", 90, "B"),
    (34, "E", 70, "B"),
    (35, "fi", 80, "fi"),
    (65, "A", 50, "A"),
    (66, "B", 60, "B"),
    (98, "b", 40, "B"),
    (102, "f", 30, "f"),
    (105, "i", 20, "i"),
)
SHOWN = b"A#b"
NAME = f"/ABCDEF+{CODES.postscript}"
INFO = "/CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >>"


def encoded(scale: int) -> str:
    """Return the widths, `scale` times 1/100 em, and names of `SIMPLE`, for a font."""
    given = {code: width * scale for code, _, width, _ in SIMPLE}
    first, last = min(given), max(given)
    widths = " ".join(str(given.get(code, 0)) for code in range(first, last + 1))
    names = " ".join(f"{code} /{name}" for code, name, _, _ in SIMPLE)
    return (
        f"/FirstChar {first} /LastChar {last} /Widths [{widths}] "
        f"/Encoding << /BaseEncoding /WinAnsiEncoding /Differences [{names}] >>"
    )


def texts() -> bytes:
    """Return the ToUnicode CMap, a stream object, of `SIMPLE`."""
    pairs = (
        f"<{code:02X}> <{text.encode('utf-16-be').hex()}>"
        for code, _, _, text in SIMPLE
    )
    return content(to_unicode(*pairs, last="FF"))


def names() -> bytes:
    """Return a page of a font with ToUnicode, then one showing AB in one without.

    The second's code 67, shown, and 66 are both B, by one glyph; 67 is listed first.
    """
    start = f"<< /Type /Font /Subtype /TrueType /BaseFont {NAME} /FontDescriptor 9 0 R"
    return write(
        [
            *pair(
                "/Font << /F 7 0 R /G 8 0 R >>", shown(SHOWN), shown(b"AC", font=b"G")
            ),
            f"{start} {encoded(10)} /ToUnicode 11 0 R >>",
            (
                f"{start} /FirstChar 65 /LastChar 67 /Widths [500 600 800] "
                "/Encoding << /BaseEncoding /WinAnsiEncoding "
                "/Differences [67 /B 65 /A /B] >> >>"
            ),
            *simple(CODES, 8)[1:],
            texts(),
        ]
    )


def cmap(name: str, kind: int, *sections: str) -> bytes:
    """Return the CMap `name` of CMapType `kind` and `sections`.

    Each section is an operator's name, then its lines.
    """
    body = ""
    for section in sections:
        operator, *rows = section.split("\n")
        body += f"{len(rows)} begin{operator}\n{chr(10).join(rows)}\nend{operator}\n"
    return (
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n"
        f"/CIDSystemInfo 3 dict dup begin /Registry (Adobe) def /Ordering (Identity) "
        f"def /Supplement 0 def end def\n/CMapName /{name} def\n/CMapType {kind} def\n"
        f"{body}"
        "endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n"
    ).encode()


def composite() -> bytes:
    """Return a page of Identity-H, then one of a CMap of codes of one and two bytes.

    The second reads as B two codes: 0005, shown, and 84, of B's glyph.
    """
    start = f"<< /Type /Font /Subtype /Type0 /BaseFont {NAME} /DescendantFonts [9 0 R]"
    widths = [str(10 * width) for _, _, width, _ in SIMPLE]
    mixed = "codespacerange\n<80> <FF>\n<0000> <7FFF>"
    return write(
        [
            *pair(
                "/Font << /F 7 0 R /G 8 0 R >>",
                b"BT /F 10 Tf 20 100 Td <000300020005> Tj ET",
                b"BT /G 10 Tf 20 100 Td <000300020005> Tj ET",
            ),
            f"{start} /Encoding /Identity-H /ToUnicode 12 0 R >>",
            f"{start} /Encoding 13 0 R /ToUnicode 14 0 R >>",
            # Glyph 7's width is DW.
            (
                f"<< /Type /Font /Subtype /CIDFontType2 /BaseFont {NAME} {INFO} "
                "/FontDescriptor 10 0 R /CIDToGIDMap /Identity /DW 200 "
                f"/W [0 [{' '.join(widths[:-1])}]] >>"
            ),
            *simple(CODES, 9)[1:],
            content(
                cmap(
                    "SL-UCS2",
                    2,
                    "codespacerange\n<0000> <FFFF>",
                    "bfchar\n<0000> <0042>\n<0001> <0042>\n<0002> <00660069>\n"
                    "<0005> <0042>",
                    "bfrange\n<0003> <0004> <0041>\n<0006> <0007> [<0066> <0069>]",
                )
            ),
            stream(
                f"<< /Type /CMap /CMapName /SL-Mixed {INFO} ",
                cmap("SL-Mixed", 1, mixed, "cidrange\n<0002> <0005> 2\n<84> <87> 4"),
            ),
            content(
                cmap(
                    "SL-Mixed-UCS2",
                    2,
                    mixed,
                    "bfchar\n<84> <0042>\n<86> <0066>\n<87> <0069>\n<0002> <00660069>\n"
                    "<0003> <0041>\n<0005> <0042>",
                )
            ),
        ]
    )


def drawn() -> bytes:
    """Return a page of a Type 3 font of FontMatrix 0.01, without E's glyph too."""
    glyphs = [
        (f"/{name}", width, glyph)
        for (_, name, width, _), glyph in zip(SIMPLE, CODES.boxes(), strict=True)
        if name not in {"zzzz", "E"}
    ]
    procs = " ".join(f"{name} {at} 0 R" for at, (name, _, _) in enumerate(glyphs, 7))
    return single(
        f"{BOX} /Resources << /Font << /F 5 0 R >> >>",
        shown(SHOWN),
        (
            "<< /Type /Font /Subtype /Type3 /FontBBox [0 -20 100 80] /FontMatrix "
            f"[0.01 0 0 0.01 0 0] {encoded(1)} /CharProcs << {procs} >> "
            "/Resources << >> /ToUnicode 6 0 R >>"
        ),
        texts(),
        *(
            content(
                f"{width} 0 0 0 {wide // 10} {high // 10} d1 "
                f"0 0 {wide // 10} {high // 10} re f".encode()
            )
            for _, width, (wide, high) in glyphs
        ),
    )


def turned() -> bytes:
    """Return a page of AB, A and, 30 below, B in a Type 3 font its FontMatrix turns.

    A, B and C are 50 units wide and turned by the angle of cosine 0.96 and sine 0.28.
    """
    return single(
        f"{BOX} /Resources << /Font << /F 5 0 R >> >>",
        b"BT /F 10 Tf 20 100 Td (AB) Tj (A) Tj 0 -30 Td (B) Tj ET",
        (
            "<< /Type /Font /Subtype /Type3 /FontBBox [0 -20 100 80] /FontMatrix "
            "[0.0096 0.0028 -0.0028 0.0096 0 0] /FirstChar 65 /LastChar 67 "
            "/Widths [50 50 50] /Encoding << /Differences [65 /A /B /C] >> "
            "/CharProcs << /A 6 0 R /B 6 0 R /C 6 0 R >> /Resources << >> >>"
        ),
        content(b"50 0 0 0 40 70 d1 0 0 40 70 re f"),
    )


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    return {
        "edit/fonts-simple.pdf": names(),
        "edit/fonts-turned.pdf": turned(),
        "edit/fonts-type0.pdf": composite(),
        "edit/fonts-type3.pdf": drawn(),
    }
