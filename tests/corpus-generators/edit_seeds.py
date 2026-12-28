"""Seeds of fuzz target edit-text, tests/corpus/edit-seeds.

A line of the box, x, y, width and height, and options, then one of `=` and the text,
or `-` for none, then a whole file or the content of a 200 by 200 page with fonts F,
Helvetica; G, Type 0; H, Type 3; form X; and layer L, form feeds between its streams.
"""

from blocks import CATALOG, sans
from edit_annotations import annotated, link
from edit_bidi import FORMS, JUSTIFIED, RIGHT, arabic, hebrew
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


def repeated(
    content: bytes, others: list[str | bytes], resources: str = "", page: str = ""
) -> bytes:
    """Return a page of `content`, its `resources` and entries `page`.

    `others` are objects 6 on, 6 the structure tree's root where it has one. Its font F
    shows a 0.5, b -100.5 and c 100 sizes wide.
    """
    return write(
        [
            (
                "<< /Type /Catalog /Pages 2 0 R /MarkInfo << /Marked true >> "
                "/StructTreeRoot 6 0 R >>"
            ),
            TREE[1],
            (
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R "
                f"{page}/Resources << /Font << /F 5 0 R >> {resources}>> >>"
            ),
            stream("<< ", content),
            (
                "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica "
                "/Encoding /WinAnsiEncoding /FirstChar 97 /LastChar 99 "
                "/Widths [500 -100500 100000] >>"
            ),
            *others,
        ]
    )


def copies() -> dict[str, bytes]:
    """Return seeds of much that one edit copies, charges or visits many times."""
    count, nulls = 20, " null" * 100
    root = "<< /Type /StructTreeRoot /ParentTree << /Nums [0 7 0 R] >> /K 8 0 R >>"
    shown = b"BT /F 10 Tf 20 160 Td (a) Tj ET"
    elements = " ".join(f"{number} 0 R" for number in range(9, 9 + count))
    label = "C" * 200
    red = "color=#f00"
    return {
        "drawings": seed(
            f"{ALL} {red}",
            None,
            b"1 0 0 1 20 190 cm "
            + b"".join(b"%d g 1 0 0 1 2 -6 cm /X Do " % gray for gray in range(count)),
        ),
        "lists": seed(
            ALL,
            "",
            repeated(
                b"".join(b"/Span /P%d BDC %s EMC " % (n, shown) for n in range(count)),
                ["<< /Type /StructTreeRoot >>"],
                "/Properties << "
                + "".join(f"/P{n} << /ActualText (a) >> " for n in range(count))
                + ">> ",
            ),
        ),
        # The first of every three in the box, the others off the page.
        "alternating": seed(
            f"20 0 1 200 {red}",
            None,
            repeated(
                f"/{label} cs 0 0 0 sc BT /F 1 Tf 20 160 Td ({'acb' * count}) Tj "
                "ET".encode(),
                ["<< /Type /StructTreeRoot >>"],
                f"/ColorSpace << /{label} /DeviceRGB >> ",
            ),
        ),
        "parent": seed(
            ALL,
            "",
            repeated(
                b"".join(
                    b"/P << /MCID %d >> BDC %s EMC " % (n, shown) for n in range(count)
                ),
                [
                    root,
                    f"[{elements}]",
                    (
                        "<< /Type /StructElem /S /Document /P 6 0 R /ActualText (a) "
                        f"/K [{elements}{nulls}] >>"
                    ),
                    *(
                        f"<< /Type /StructElem /S /Span /P 8 0 R /Pg 3 0 R /K {n} >>"
                        for n in range(count)
                    ),
                ],
                page="/StructParents 0 ",
            ),
        ),
        "parent-tree": seed(
            ALL,
            "",
            repeated(
                b"/X Do " * count,
                [
                    root,
                    f"[8 0 R{nulls}]",
                    (
                        "<< /Type /StructElem /S /P /P 6 0 R /K << /Type /MCR "
                        "/Stm 9 0 R /Pg 3 0 R /MCID 0 >> >>"
                    ),
                    stream(
                        "<< /Type /XObject /Subtype /Form /BBox [0 0 200 200] "
                        "/StructParents 0 ",
                        b"/P << /MCID 0 >> BDC " + shown + b" EMC",
                    ),
                ],
                "/XObject << /X 9 0 R >> ",
            ),
        ),
    }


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
        # Three annotations on brown, which moves.
        "annotations": seed(
            ALL,
            "Then quick brown fox jumps",
            annotated(
                "/Subtype /Highlight /Rect [62 170 87 180] /AP << /N << >> >>",
                link("/QuadPoints [62 180 87 180 62 170 87 170] ", "a"),
                "/Subtype /Redact /Rect [62 170 87 180]",
            ),
        ),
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


def backward() -> dict[str, bytes]:
    """Return seeds of right-to-left paragraphs."""
    return {
        # A number, brackets, an embedding and an isolate (UAX #9), over four lines.
        "right-to-left-wrap": seed(
            ALL,
            "\u05e9\u05dc\u05d5\u05dd (abc 12) \u202b\u05e2\u05d5\u05dc\u05dd\u202c "
            "\u2067\u05d8\u05d5\u05d1 3\u2069 "
            "\u05d9\u05d5\u05dd \u05e9\u05dc\u05d5\u05dd",
            hebrew(RIGHT),
        ),
        "right-to-left-restyle": seed(
            f"{ALL} font_size=14 color=#f00", None, hebrew(JUSTIFIED)
        ),
        # Joined letters after the text, then lam-alef and a word in the added font.
        "right-to-left-forms": seed(
            f"{ALL} fallback=SLFox-Regular",
            "\ufea9\ufe8d\ufead \u0628\u0628\u0628 \u0644\u0627 fox",
            arabic({form: form for form in FORMS}),
        ),
    }


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    seeds = layouts() | contents() | copies() | boxes() | backward()
    return {f"edit-seeds/{name}.bin": data for name, data in seeds.items()}
