"""Corpus files of tests/corpus/edit: the content around edited text.

Text is in 10 points of FOX, F, on 200 by 200 pages.
"""

from blocks import CATALOG, TREE
from edit import BOX, FOX, page, simple
from pdf import stream, write

FONT = "/Font << /F 5 0 R >>"


def shown(x: float, y: float, rest: str = "(fox) Tj") -> bytes:
    """Return a text object at `x`, `y` of `rest`."""
    return f"BT /F 10 Tf {x:g} {y:g} Td {rest} ET ".encode()


def form(entries: str, resources: str, data: bytes) -> bytes:
    """Return a form 100 by 20 of `data` with `entries` and `resources`."""
    return stream(
        f"<< /Type /XObject /Subtype /Form /BBox [0 0 100 20] {entries}"
        f"/Resources << {resources} >> ",
        data,
    )


def sole(entries: str, resources: str, contents: str = "4 0 R") -> str:
    """Return a page under object 2 with `entries`, `resources` and `contents`."""
    return (
        f"<< /Type /Page /Parent 2 0 R {BOX} {entries}"
        f"/Resources << {resources} >> /Contents {contents} >>"
    )


def element(kind: str, parent: int, name: str, kids: str) -> str:
    """Return a structure element whose ActualText, E and Alt begin A, E and L."""
    return (
        f"<< /Type /StructElem /S /{kind} /P {parent} 0 R /Pg 3 0 R /K {kids} "
        f"/ActualText (A{name}) /E (E{name}) /Alt (L{name}) >>"
    )


def painted() -> bytes:
    """Return text under a shape, clipped, in a hidden layer, invisible and a clip."""
    return write(
        [
            (
                "<< /Type /Catalog /Pages 2 0 R /OCProperties << /OCGs [8 0 R] "
                "/D << /OFF [8 0 R] >> >> >>"
            ),
            TREE,
            sole("", f"{FONT} /Properties << /L 8 0 R >>"),
            stream(
                "<< ",
                b"1 1 0 rg 20 162 60 15 re f 0 0 1 rg "
                + shown(20, 165)
                + b"1 0 0 rg 40 162 40 15 re f q 20 112 20 15 re W n 0 0 1 rg "
                + shown(20, 115)
                + b"Q /OC /L BDC "
                + shown(20, 65)
                + b"EMC q 3 Tr "
                + shown(20, 15)
                + b"Q q 7 Tr "
                + shown(110, 165, "(fox) Tj 0 -20 Td (The) Tj")
                + b"0 0 1 rg 100 130 90 60 re f Q",
            ),
            *simple(FOX, 5),
            "<< /Type /OCG /Name (L) >>",
        ]
    )


def structure() -> bytes:
    """Return two sections of two elements, the last one's text in a form."""
    return write(
        [
            (
                "<< /Type /Catalog /Pages 2 0 R /MarkInfo << /Marked true >> "
                "/StructTreeRoot 10 0 R >>"
            ),
            TREE,
            sole(
                "/StructParents 0 ",
                f"{FONT} /Properties << /M 9 0 R >> /XObject << /Fm 8 0 R >>",
            ),
            stream(
                "<< ",
                b"/P << /MCID 0 /ActualText (a) /E (b) >> BDC "
                + shown(20, 165)
                + b"EMC /P /M BDC "
                + shown(20, 115, "(box) Tj")
                + b"EMC /P << /MCID 2 >> BDC "
                + shown(20, 65, "(The) Tj")
                + b"EMC q 1 0 0 1 20 10 cm /Fm Do Q",
            ),
            *simple(FOX, 5),
            form(
                "/StructParents 1 ",
                FONT,
                b"/P << /MCID 0 >> BDC " + shown(0, 5, "(quick) Tj") + b"EMC",
            ),
            "<< /MCID 1 /ActualText (c) /E (d) >>",
            (
                "<< /Type /StructTreeRoot /K [12 0 R 13 0 R] /ParentTree 11 0 R "
                "/ParentTreeNextKey 2 >>"
            ),
            "<< /Nums [0 [14 0 R 15 0 R 16 0 R] 1 [17 0 R]] >>",
            element("Sect", 10, "1", "[14 0 R 15 0 R]"),
            element("Sect", 10, "2", "[16 0 R 17 0 R]"),
            element("P", 12, "11", "0"),
            element("P", 12, "12", "1"),
            element("P", 13, "21", "2"),
            element("P", 13, "22", "<< /Type /MCR /Pg 3 0 R /Stm 8 0 R /MCID 0 >>"),
        ]
    )


def properties() -> bytes:
    """Return sequences: two of one named list, nested ones, two on one line."""
    return write(
        [
            CATALOG,
            TREE,
            sole("", f"{FONT} /Properties << /N 8 0 R >>"),
            stream(
                "<< ",
                b"/Span /N BDC "
                + shown(20, 165)
                + b"EMC /Span /N BDC "
                + shown(110, 165, "(box) Tj")
                + b"EMC "
                + shown(
                    20,
                    115,
                    "/Span << /ActualText (c) >> BDC /Span << /E (d) >> BDC (The ) Tj "
                    "EMC /Span << /E (e) >> BDC (fox) Tj EMC EMC",
                )
                + shown(
                    20,
                    65,
                    "/Span << /ActualText (f) >> BDC (fox ) Tj EMC "
                    "/Span << /ActualText (g) >> BDC (box) Tj EMC",
                ),
            ),
            *simple(FOX, 5),
            "<< /ActualText (a) /E (b) >>",
        ]
    )


def forms() -> bytes:
    """Return two pages drawing one form, the first also in a form drawn twice."""
    return write(
        [
            CATALOG,
            "<< /Type /Pages /Kids [3 0 R 10 0 R] /Count 2 >>",
            sole("", "/XObject << /Fm 8 0 R /Out 9 0 R >>"),
            stream(
                "<< ",
                b"q 1 0 0 1 20 160 cm /Fm Do Q q 1 0 0 1 20 110 cm /Fm Do Q "
                b"q 1 0 0 1 20 60 cm /Out Do Q q 2 0 0 2 20 10 cm /Out Do Q",
            ),
            *simple(FOX, 5),
            form("", FONT, shown(0, 5)),
            form("", "/XObject << /Fm 8 0 R >>", b"/Fm Do 1 0 0 1 60 0 cm /Fm Do"),
            sole("", "/XObject << /Fm 8 0 R >>", "11 0 R"),
            stream("<< ", b"1 0 0 1 20 160 cm /Fm Do"),
        ]
    )


def shared() -> bytes:
    """Return two pages sharing a content stream, the second showing it twice."""
    return write(
        [
            CATALOG,
            "<< /Type /Pages /Kids [3 0 R 8 0 R] /Count 2 >>",
            sole("", FONT),
            stream("<< ", shown(20, 165)),
            *simple(FOX, 5),
            sole("", FONT, "[4 0 R 9 0 R 4 0 R]"),
            stream("<< ", b"1 0 0 1 0 -50 cm"),
        ]
    )


def streams() -> bytes:
    """Return a paragraph, a line and a show operator over four content streams."""
    return write(
        [
            CATALOG,
            TREE,
            sole("", FONT, "[4 0 R 8 0 R 9 0 R 10 0 R]"),
            stream("<< ", b"BT /F 10 Tf 12 TL 20 165 Td (The quick brown) Tj"),
            *simple(FOX, 5),
            stream("<< ", b"T* (fox jumps) Tj ET BT /F 10 Tf 20 105 Td (fox) Tj"),
            stream("<< ", b"( jumps) Tj ET BT /F 10 Tf 20 65 Td (fox)"),
            stream("<< ", b"Tj ET 1 0 0 rg 100 10 20 20 re f"),
        ]
    )


def inherited() -> bytes:
    """Return a page drawing a form twice in a Separation only the page names.

    Its tint 1, which the page sets, is red; the form sets no color.
    """
    return write(
        [
            CATALOG,
            TREE,
            sole(
                "",
                "/XObject << /Fm 8 0 R >> /ColorSpace << /S [/Separation /Spot "
                "/DeviceRGB << /FunctionType 2 /Domain [0 1] /C0 [1 1 1] /C1 [1 0 0] "
                "/N 1 >>] >>",
            ),
            stream(
                "<< ",
                b"/S cs 1 scn q 1 0 0 1 20 160 cm /Fm Do Q 1 0 0 1 20 110 cm /Fm Do",
            ),
            *simple(FOX, 5),
            form("", FONT, shown(0, 5, "(The fox) Tj")),
        ]
    )


def tile(entries: str) -> bytes:
    """Return a tiling pattern with `entries`: bars 5 wide, red then green."""
    return stream(
        f"<< /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 10 10] "
        f"/XStep 10 /YStep 10 {entries} ",
        b"1 0 0 rg 0 0 5 10 re f 0 1 0 rg 5 0 5 10 re f",
    )


def tiled() -> bytes:
    """Return a page drawing a form in each of two tiling patterns only it names.

    The second pattern has no Resources; the form sets no color.
    """
    return write(
        [
            CATALOG,
            TREE,
            sole("", "/XObject << /Fm 8 0 R >> /Pattern << /P 9 0 R /Q 10 0 R >>"),
            stream(
                "<< ",
                b"/Pattern cs /P scn q 1 0 0 1 23 160 cm /Fm Do Q "
                b"/Q scn 1 0 0 1 23 110 cm /Fm Do",
            ),
            *simple(FOX, 5),
            form("", FONT, shown(0, 5, "(The fox) Tj")),
            tile("/Resources << >>"),
            tile(""),
        ]
    )


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    return {
        # Text after fox in its text object: by TJ, by Tj after a TJ, by T*.
        "edit/content-after.pdf": page(
            shown(
                20,
                165,
                "40 TL [(fox) -6000 (The)] TJ [-6000] TJ (box) Tj T* (quick) Tj",
            )
        ),
        "edit/content-forms.pdf": forms(),
        "edit/content-inherited.pdf": inherited(),
        "edit/content-painted.pdf": painted(),
        "edit/content-properties.pdf": properties(),
        "edit/content-shared.pdf": shared(),
        "edit/content-streams.pdf": streams(),
        "edit/content-structure.pdf": structure(),
        "edit/content-tiled.pdf": tiled(),
    }
