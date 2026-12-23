"""Corpus file of pages to draw on: draw/states.pdf (ISO 32000-2:2020, 8.4.2)."""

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


def files() -> dict[str, bytes]:
    """Return this family's files by path under tests/corpus."""
    return {"draw/states.pdf": states()}
