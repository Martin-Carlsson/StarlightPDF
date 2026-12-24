"""Corpus files of tests/corpus/annotate: annotations to read, edit and mark up.

Each page is 200 by 200, unrotated, so a point (x, y) shows at (x, 200 - y).
ISO 32000-2:2020, 12.5.
"""

from pdf import V20, objects, stream, write
from xref import FREE, ending, used

CATALOG = "<< /Type /Catalog /Pages 2 0 R >>"
TREE = "<< /Type /Pages /Kids [3 0 R] /Count 1 >>"


def page(annots: str) -> str:
    """Return a 200 by 200 page under object 2, content object 4, `annots` listed."""
    return (
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources << >> "
        f"/Contents 4 0 R /Annots [{annots}] >>"
    )


def form(width: int, height: int, data: bytes) -> bytes:
    """Return a form XObject `width` by `height` painting `data` (8.10)."""
    return stream(
        "<< /Type /XObject /Subtype /Form /BBox [0 0 "
        f"{width} {height}] /Resources << >> ",
        data,
    )


def markup() -> bytes:
    """Return markup annotations with T, M, Name, L, Vertices, InkList and LE.

    A note by Zoë in UTF-16BE (7.9.2.2), Key icon, dated with an offset (7.9.4);
    a line by Ada, ending in LE's second name, ClosedArrow; a polyline ending
    OpenArrow; a polygon; ink of two runs; a line ending Square, no ending the
    API names, its M no date (12.5.2, 12.5.6.4, 12.5.6.7, 12.5.6.9, 12.5.6.13).
    """
    return write(
        [
            CATALOG,
            TREE,
            page("5 0 R 6 0 R 7 0 R 8 0 R 9 0 R 10 0 R"),
            stream("<< ", b""),
            (
                "<< /Type /Annot /Subtype /Text /Rect [20 160 40 180] /T "
                "<FEFF005A006F00EB> /M (D:20261224120000+01'00') /Name /Key /P 3 0 R >>"
            ),
            (
                "<< /Type /Annot /Subtype /Line /Rect [15 125 125 185] /L [20 180 "
                "120 130] /LE [/OpenArrow /ClosedArrow] /T (Ada) /M "
                "(D:20260102030405Z) /P 3 0 R >>"
            ),
            (
                "<< /Type /Annot /Subtype /PolyLine /Rect [15 55 105 105] /Vertices "
                "[20 100 60 60 100 100] /LE [/None /OpenArrow] /P 3 0 R >>"
            ),
            (
                "<< /Type /Annot /Subtype /Polygon /Rect [115 55 185 105] /Vertices "
                "[120 100 180 100 150 60] /P 3 0 R >>"
            ),
            (
                "<< /Type /Annot /Subtype /Ink /Rect [15 15 85 45] /InkList [[20 40 "
                "40 20] [60 40 80 40 80 20]] /P 3 0 R >>"
            ),
            (
                "<< /Type /Annot /Subtype /Line /Rect [115 15 185 45] /L [120 40 180 "
                "20] /LE [/Square /Square] /M (yesterday) /P 3 0 R >>"
            ),
        ]
    )


def existing() -> bytes:
    """Return annotations the API cannot add, and of a kind it can, to edit.

    A FreeText with an appearance (a blue box), a Stamp without one, a Square with
    an appearance (a green box), and a Square without one written directly in
    Annots (12.5.2, 12.5.5, 12.5.6.6, 12.5.6.8, 12.5.6.12).
    """
    return write(
        [
            CATALOG,
            TREE,
            page(
                "5 0 R 6 0 R 7 0 R << /Type /Annot /Subtype /Square /Rect [120 20 "
                "180 60] /P 3 0 R >>"
            ),
            stream("<< ", b""),
            (
                "<< /Type /Annot /Subtype /FreeText /Rect [20 140 100 180] /DA (0 g) "
                "/AP << /N 8 0 R >> /P 3 0 R >>"
            ),
            (
                "<< /Type /Annot /Subtype /Stamp /Rect [120 140 180 180] /Name "
                "/Approved /P 3 0 R >>"
            ),
            (
                "<< /Type /Annot /Subtype /Square /Rect [20 20 100 80] /C [1 0 0] "
                "/AP << /N 9 0 R >> /P 3 0 R >>"
            ),
            form(80, 40, b"0 0 1 rg 0 0 80 40 re f"),
            form(80, 60, b"0 1 0 rg 0 0 80 60 re f"),
        ]
    )


def foreign() -> bytes:
    """Return annotations as another writer may leave them.

    A line whose L is object 7, a reference to itself (7.3.10, 12.5.6.7), and a
    link with a border 2 wide (12.5.2, 12.5.6.5).
    """
    return write(
        [
            CATALOG,
            TREE,
            page("5 0 R 6 0 R"),
            stream("<< ", b""),
            (
                "<< /Type /Annot /Subtype /Line /Rect [15 125 125 185] /L 7 0 R "
                "/P 3 0 R >>"
            ),
            (
                "<< /Type /Annot /Subtype /Link /Rect [20 20 80 40] /Border [0 0 2] "
                "/A << /S /URI /URI (https://example.invalid/) >> /P 3 0 R >>"
            ),
            "7 0 R",
        ]
    )


NOTE = "<< /Type /Annot /Subtype /Text /Rect [20 160 40 180] /P 3 0 R"
RICH = '/RC (<body xmlns="http://www.w3.org/1999/xhtml"><p>Asked</p></body>)'


def threads() -> dict[str, bytes]:
    """Return notes by file, what belongs to the first easily missed.

    Object 5 says Asked, object 6 Answered. Its reply (IRT, 12.5.6.2) is a stream in
    `stream`, refers to it through object 7 in `chain` (7.3.10), is on another page in
    `page`, comes after the empty name (7.3.5) in `name`, has the key twice (7.3.7) in
    `repeated`. In `hide` a link hides it (12.6.4.11). In `rich` it has rich text, after
    the empty name. In `string` it says what it is to by a string. Only the file's
    information (14.3.3) keeps the note in `info`, and is a reply in `info-reply`. In
    `text` and `look` the two are no thread, but have their text, or appearance, in
    object 7.
    """
    asked = f"{NOTE} /Contents (Asked)"
    reply = f"{NOTE} /Contents (Answered)"
    hide = "/A << /S /Hide /T 5 0 R >>"
    bodies: dict[str, list[str | bytes]] = {
        "stream": [
            f"{asked} >>",
            stream(f"{reply} /IRT 5 0 R ", b""),
        ],
        "name": [f"{asked} >>", f"{reply} / 0 /IRT 5 0 R >>"],
        "hide": [
            f"{asked} >>",
            f"<< /Type /Annot /Subtype /Link /Rect [20 20 80 40] /P 3 0 R {hide} >>",
        ],
        "rich": [f"{asked} / 0 {RICH} >>", f"{reply} >>"],
        "text": [f"{NOTE} /Contents 7 0 R >>", f"{NOTE} /Contents 7 0 R >>", "(Asked)"],
        "look": [
            f"{asked} /AP << /N 7 0 R >> >>",
            f"{reply} /AP << /N 7 0 R >> >>",
            stream("<< /Type /XObject /Subtype /Form /BBox [0 0 20 20] ", b""),
        ],
        "string": [f"{asked} >>", f"{reply} /IRT (5) >>"],
        "repeated": [f"{asked} >>", f"{reply} /IRT 5 0 R /IRT null >>"],
    }
    head: list[str | bytes] = [
        CATALOG,
        TREE,
        page("5 0 R 6 0 R"),
        stream("<< ", b""),
    ]
    found = {kind: write([*head, *its]) for kind, its in bodies.items()}
    # Without a table: its trailer is the dictionary of a stream (7.5.8).
    out = bytearray(V20)
    # What the appearance shares with the page is no text.
    fonts = "/Resources << /Font << /F 9 0 R >> >> "
    chain: list[str | bytes] = [
        CATALOG,
        TREE,
        page("5 0 R 6 0 R").replace("/Resources << >> ", fonts),
        stream("<< ", b""),
        f"{asked} /AP << /N 8 0 R >> >>",
        f"{reply} /IRT 7 0 R >>",
        "5 0 R",
        stream(f"<< /Type /XObject /Subtype /Form /BBox [0 0 20 20] {fonts}", b""),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
    ]
    found["chain"] = ending(
        out, FREE + b"".join(used(offset) for offset in objects(out, chain))
    )
    informed = "<< /Size {size} /Root 1 0 R /Info 7 0 R >>"
    found["info"] = write(
        [
            CATALOG,
            TREE,
            page("5 0 R 6 0 R"),
            stream("<< ", b""),
            f"{asked} >>",
            f"{reply} /IRT 5 0 R >>",
            "<< /Note 5 0 R >>",
        ],
        informed,
    )
    found["info-reply"] = write(
        [
            CATALOG,
            TREE,
            page("5 0 R"),
            stream("<< ", b""),
            f"{asked} >>",
            "null",
            "<< /Contents (Answered) /IRT 5 0 R >>",
        ],
        informed,
    )
    two = page("6 0 R")
    found["page"] = write(
        [
            CATALOG,
            "<< /Type /Pages /Kids [3 0 R 7 0 R] /Count 2 >>",
            page("5 0 R"),
            stream("<< ", b""),
            f"{asked} >>",
            f"{reply} /IRT 5 0 R >>".replace("/P 3", "/P 7"),
            two,
        ]
    )
    return found


def blocks() -> bytes:
    """Return a page of solid blocks to mark up, as displayed.

    Top left cyan, top right white (unpainted), bottom left magenta, bottom right
    black, each 100 by 100: every component 0 or 1, so a blend gives exact ones.
    """
    return write(
        [
            CATALOG,
            TREE,
            page(""),
            stream(
                "<< ",
                b"0 1 1 rg 0 100 100 100 re f 1 0 1 rg 0 0 100 100 re f "
                b"0 0 0 rg 100 0 100 100 re f",
            ),
        ]
    )


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    return {
        "annotate/blocks.pdf": blocks(),
        "annotate/existing.pdf": existing(),
        "annotate/foreign.pdf": foreign(),
        "annotate/markup.pdf": markup(),
        **{f"annotate/thread-{kind}.pdf": data for kind, data in threads().items()},
    }
