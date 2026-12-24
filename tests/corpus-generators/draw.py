"""Corpus file of pages to draw on, and seeds of fuzz target draw.

draw/states.pdf (ISO 32000-2:2020, 8.4.2) and draw/*.txt.
"""

from pdf import stream, write

# A blue area 40 x 30 whose top left corner is displayed at 100, 60.
BLUE = b"0 0 1 rg 100 10 40 30 re f"


def states() -> bytes:
    """Return 200 x 100 pages of content that leaves, or seems to, a graphics state.

    0: an unclosed q, then colours, line and text state, a scaling cm and a clip.
    1: an unclosed q and in it an open BT, with a text matrix and state.
    2: a stray Q between a colour and the area it paints, then a clip.
    3: q, Q and BT in a comment, a string and an inline image's data, all balanced.
    4: a q in one stream, its Q in the next.
    5: names a writer may pick, GS0, GS1, F0 and F1, taken, and an opacity of 0.5 left.
    """
    left = b" 0 1 0 rg 0 1 0 RG 8 w [3] 0 d 5 Tc 50 Tz 9 Ts 3 Tr"
    inline = b"BI /W 3 /H 1 /CS /G /BPC 8 /L 3 ID q q\nEI"
    contents = (
        BLUE + b" q" + left + b" 2 0 0 2 10 10 cm 0 0 5 5 re W n",
        BLUE + b" q BT 1 0 0 1 5 5 Tm 5 Tc 3 Tr",
        BLUE.replace(b" rg ", b" rg Q ") + b" 0 0 5 5 re W n",
        b"% q BT\n/Span << /Lang (q BT) >> BDC "
        + BLUE
        + b" EMC q 30 0 0 10 150 10 cm "
        + inline
        + b" Q",
        b"q 0 0 1 rg",
        b"100 10 40 30 re f Q",
        b"/GS1 gs " + BLUE + b" BT /F1 10 Tf 20 20 Td (A) Tj ET",
    )
    # Objects 3 to 8 are the pages, 9 to 15 their contents, 16 and 17 resources.
    streams = ("9 0 R", "10 0 R", "11 0 R", "12 0 R", "13 0 R 14 0 R", "15 0 R")
    names = (
        "/ExtGState << /GS0 16 0 R /GS1 16 0 R >> /Font << /F0 17 0 R /F1 17 0 R >> "
    )
    kids = " ".join(f"{number} 0 R" for number in range(3, 9))
    return write(
        [
            "<< /Type /Catalog /Pages 2 0 R >>",
            f"<< /Type /Pages /Kids [{kids}] /Count 6 /MediaBox [0 0 200 100] >>",
            *(
                f"<< /Type /Page /Parent 2 0 R /Contents [{refs}] "
                f"/Resources << {names if refs == streams[-1] else ''}>> >>"
                for refs in streams
            ),
            *(stream("<< ", data) for data in contents),
            "<< /Type /ExtGState /ca 0.5 /CA 0.5 >>",
            (
                "<< /Type /Font /Subtype /Type1 /BaseFont /Courier "
                "/Encoding /WinAnsiEncoding >>"
            ),
        ]
    )


def seeds() -> dict[str, str]:
    """Return seeds of fuzz target draw: path|clip|fill|stroke|options.

    Options are EvenOdd or none, opacity, stroke width and dash lengths. Path data is
    SVG 2, 9.3, colours CSS Color Module Level 5, 5.2 and 15.2.
    """
    line = "M1 2H9"
    # Large arcs that sweep nearly a full ellipse, each back where the last began.
    near = "a{0} {0} 0 111 0 {0} {0} 0 11-1 0"
    return {
        "absolute": "M10 10L20 10 30 20H40V50C40 60 50 60 50 50S60 40 60 50"
        "Q70 60 80 50T90 50A9 5 30 0 1 90 80Z|M0 0H99V99H0Z|#f80|#1e90ff|1 4",
        "relative": "m10 10 9 0l10 0 10 10h10v30c0 10 10 10 10 0s10-10 10 0"
        "q10 10 20 0t10 0a9 5 30 1 0 0 30z m5 5h9v9z|m0 0h99v99h-99z|#ABCDEF|#000"
        "|EvenOdd 0.5 2 3 1",
        # After a command of another kind S and T mirror nothing.
        "smooth": "M1 1S2 2 3 3T4 4s1 1 2 2t1 1ZS5 5 6 6ZT7 7||#fff",
        # Flags run together; radii zero, negative and too small; an arc to its start.
        "arcs": "M9 9a5 5 0 1140 0 5 5 0 0010.5.5A0 5 0 0 1 9 9-5-5 720 01 20 9"
        "a1e-9 1e-9-45 1 1 50 0 5 5 0 1 1 0 0||#000",
        "arcs-huge": "M0 0A1e12 1e12 0 1 1 1 1a1e30 1e-9 45 1 0 1 1||#000",
        "arcs-large": "M0 0" + near.format("1e6") + "a1e6 1 1e6 0 1 9 9||#000",
        "arcs-many": "M0 0" + "a50 50 0 1150 0 50 50 0 10-50 0" * 1000 + "||#000",
        "arcs-many-large": "M0 0" + near.format("1e4") * 1000 + "||#000",
        "numbers": "M1e1+20-.5.5.25-1E+1,5e-1 ,6\tL\r\n1.5\f-0H007||#000",
        "numbers-huge": "M99999999 -99999999H1e38V-1e300L1e999 " + "9" * 400 + "||#000",
        "numbers-tiny": "M1e-300-1e-999L0." + "0" * 400 + "1 1e-99999999999||#000",
        "relative-far": "M0 0" + "h1e9" * 1000 + "||#000",
        "subpaths-many": "M0 0" + "zm1 1" * 2000 + "||#000",
        "dash-many": line + "|||#000|1 1" + " 1" * 65,
        "cmyk": line + "||device-cmyk(0 .5 1 1e-1)|device-cmyk(0%, 50%,100% ,\t200%)",
        "cmyk-bad-count": line + "||device-cmyk(1 0 0)",
        "cmyk-bad-number": line + "||device-cmyk(1 0 0 -1e999%)",
        "cmyk-many": line + "||device-cmyk(" + "1 " * 4000 + ")",
        "cmyk-unclosed": line + "|||device-cmyk(1 0 0 0",
        "hex-bad-digit": line + "||#00000g",
        "hex-bad-length": line + "||#12345",
        "hex-not-ascii": line + "||#\u00e9\u20ac0",
        "gradient": line + "||linear-gradient(#f00, #00f)",
        "bad-clip": line + "|M0 0H|#000",
        "bad-command": "M1 2X3 4||#000",
        "bad-comma": "M1,2,L3,,4||#000",
        "bad-flag": "M1 2A5 5 0 2 0 9 9||#000",
        "bad-number": "M1 2L1e .||#000",
        "bad-start": "L1 2||#000",
        "bad-end": "M1 2C1 2 3 4 5||#000",
        "empty": "||#000",
    }


def files() -> dict[str, bytes]:
    """Return this family's files by path under tests/corpus."""
    texts = {f"draw/{name}.txt": text.encode() for name, text in seeds().items()}
    return {"draw/states.pdf": states(), **texts}
