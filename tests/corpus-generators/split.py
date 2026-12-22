"""Corpus files split into pages: what a page carries along, and what it leaves.

ISO 32000-2:2020, 7.7, 7.9.6, 7.9.7, 12.3, 12.4, 12.5, 12.6, 12.7 and 14.
"""

from metadata import profile
from pdf import V20, flate, numbered, packed, stream, write
from xref import FREE, ending, member, used

# A content stream of one stroke.
LINE = stream("<< ", b"0 0 m 100 100 l S")
# A form's appearance: a blue frame of 100 by 40 (8.10, 12.5.5).
FRAME = stream(
    "<< /Type /XObject /Subtype /Form /BBox [0 0 100 40] ",
    b"0 0 1 RG 0 0 100 40 re S",
)
FIT = "/Dest [4 0 R /Fit]"
GO = "<< /S /GoTo /D [4 0 R /Fit] >>"
ALERT = r"<< /S /JavaScript /JS (app.alert\(1\)) >>"
# Pages of a Pages object in an object stream (7.5.7).
PACKED = 20000


def tree(catalog: str, *pages: str) -> list[str | bytes]:
    """Return a catalog of `catalog`'s entries, a root and pages 3 on (7.7.2, 7.7.3).

    Each page has its entry of `pages` and is 200 points square.
    """
    kids = " ".join(f"{number} 0 R" for number in range(3, len(pages) + 3))
    box = "/MediaBox [0 0 200 200]"
    return [
        f"<< /Type /Catalog /Pages 2 0 R{catalog} >>",
        f"<< /Type /Pages /Kids [{kids}] /Count {len(pages)} {box} >>",
        *(f"<< /Type /Page /Parent 2 0 R{page} >>" for page in pages),
    ]


def behind(first: int, *values: str) -> list[str]:
    """Return objects `first` on: each of `values` after a reference to it (7.3.10)."""
    bodies = []
    for index, value in enumerate(values):
        bodies += [f"{first + 2 * index + 1} 0 R", value]
    return bodies


def drawn(catalog: str, *pages: str) -> list[str | bytes]:
    """Return `tree` of two pages that draw LINE, object 5, then `pages`' entries."""
    return [*tree(catalog, *(f" /Contents 5 0 R{page}" for page in pages)), LINE]


def pages() -> bytes:
    """Return five pages, one under a node, inheriting box, rotation and font (7.7.3.4).

    Their content draws a Type 3 font's square glyph (9.6.4) and a 2 by 2 image.
    """
    rgb = b"\xff\0\0\0\xff\0\0\0\xff\xff\xff\xff"
    image = (
        "<< /Type /XObject /Subtype /Image /Width 2 /Height 2"
        " /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode "
    )
    font = (
        "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1000 1000]"
        " /FontMatrix [0.001 0 0 0.001 0 0] /CharProcs << /square 17 0 R >>"
        " /Encoding << /Type /Encoding /Differences [97 /square] >>"
        " /FirstChar 97 /LastChar 97 /Widths [1000] /Resources << >> >>"
    )
    zipped = "<< /Filter /FlateDecode "
    root = "/MediaBox [0 0 612 792] /Rotate 90 /Resources << /Font << /F1 9 0 R >> >>"
    node = "/Kids [5 0 R 6 0 R] /Count 2 /CropBox [10 10 600 780] /Rotate 180"
    leaf = "<< /Type /Page /Parent {} 0 R /{} >>".format
    return write(
        [
            "<< /Type /Catalog /Pages 2 0 R >>",
            f"<< /Type /Pages /Kids [3 0 R 4 0 R 7 0 R 8 0 R] /Count 5 {root} >>",
            leaf(2, "Contents 10 0 R"),
            f"<< /Type /Pages /Parent 2 0 R {node} >>",
            leaf(4, "Contents 11 0 R /Resources << /XObject << /Im1 14 0 R >> >>"),
            leaf(4, "CropBox [20 20 300 400] /Rotate 270 /Contents 12 0 R"),
            leaf(2, "MediaBox [0 0 420 595] /Rotate 0 /Contents [13 0 R 15 0 R]"),
            leaf(2, "CropBox [50 50 500 700] /Contents 16 0 R"),
            font,
            flate(zipped, b"BT /F1 24 Tf 72 700 Td (a) Tj ET"),
            stream("<< ", b"q 100 0 0 100 50 50 cm /Im1 Do Q"),
            stream("<< ", b"BT /F1 12 Tf 30 30 Td (aa) Tj ET"),
            stream("<< ", b"BT /F1 12 Tf 10 10 Td"),
            flate(image, rgb),
            stream("<< ", b"(aaa) Tj ET"),
            flate(zipped, b"BT /F1 12 Tf 60 60 Td (aaaa) Tj ET"),
            stream("<< ", b"1000 0 0 0 1000 1000 d1 0 0 1000 1000 re f"),
        ]
    )


def inherited_behind_null() -> bytes:
    """Return a page whose MediaBox and Rotate refer to null (7.3.9, 7.7.3.4)."""
    root = "/MediaBox [0 0 200 300] /Rotate 90"
    return write(
        [
            "<< /Type /Catalog /Pages 2 0 R >>",
            f"<< /Type /Pages /Kids [3 0 R] /Count 1 {root} >>",
            "<< /Type /Pages /Parent 2 0 R /Kids [4 0 R] /Count 1 /MediaBox 5 0 R >>",
            "<< /Type /Page /Parent 3 0 R /Rotate 5 0 R >>",
            "null",
        ]
    )


def parent_behind_reference() -> bytes:
    """Return a page whose Parent is a reference to the root's reference (7.7.3.4)."""
    root = (
        "/MediaBox [0 0 200 300] /CropBox [10 10 190 290] /Rotate 90"
        " /Resources << /Font << /F1 6 0 R >> >>"
    )
    return write(
        [
            "<< /Type /Catalog /Pages 2 0 R >>",
            f"<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 {root} >>",
            "<< /Type /Page /Parent 5 0 R >>",
            "<< /Type /Page /Parent 2 0 R >>",
            "2 0 R",
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
        ]
    )


def parent_not_dictionary() -> bytes:
    """Return a page whose Parent is an integer (7.7.3.3)."""
    box = "/MediaBox [0 0 200 300]"
    return write(
        [
            "<< /Type /Catalog /Pages 2 0 R >>",
            f"<< /Type /Pages /Kids [3 0 R] /Count 1 {box} >>",
            f"<< /Type /Page /Parent 4 0 R {box} >>",
            "7",
        ]
    )


def packed_kids() -> bytes:
    """Return a root of PACKED kids, all page 3, in an object stream (7.5.7, 7.5.8)."""
    root = f"<< /Type /Pages /Count {PACKED} /Kids [{'3 0 R ' * PACKED}] >>"
    out = bytearray(V20)
    bodies: list[tuple[int, str | bytes]] = [
        (1, "<< /Type /Catalog /Pages 2 0 R >>"),
        (3, "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] >>"),
        (4, packed([(2, root)], level=9)),
    ]
    catalog, leaf, container = numbered(out, bodies)
    return ending(
        out, FREE + used(catalog) + member(4, 0) + used(leaf) + used(container)
    )


def labels_wide() -> bytes:
    """Return a page-label tree of 300 leaves, each of one key (7.9.7, 12.4.2)."""
    leaves = range(300)
    kids = " ".join(f"{number + 6} 0 R" for number in leaves)
    return write(
        [
            *tree(" /PageLabels 5 0 R", "", ""),
            f"<< /Kids [{kids}] >>",
            *(
                f"<< /Limits [{key} {key}] /Nums [{key} << /S /D /St {key + 1} >>] >>"
                for key in leaves
            ),
        ]
    )


def info_intents_layers() -> bytes:
    """Return Info, an output intent (14.11.5) and two layers, one off (8.11)."""
    layers = " /Resources << /Properties << /L1 8 0 R /L2 9 0 R >> >>"
    content = b"/OC /L1 BDC 0 0 m 10 10 l S EMC /OC /L2 BDC 0 0 m 20 20 l S EMC"
    shown = "/Order [8 0 R 9 0 R] /OFF [9 0 R]"
    optional = f"/OCProperties << /OCGs [8 0 R 9 0 R] /D << {shown} >> >>"
    condition = "/OutputConditionIdentifier (Carried condition) /DestOutputProfile"
    return write(
        [
            *tree(
                f" /OutputIntents [6 0 R] {optional}",
                f" /Contents 5 0 R{layers}",
                f" /Contents 5 0 R{layers}",
            ),
            stream("<< ", content),
            f"<< /Type /OutputIntent /S /GTS_PDFA1 {condition} 7 0 R >>",
            stream("<< /N 3 ", profile(b"RGB ", (), bytes(12))),
            "<< /Type /OCG /Name (Shown) >>",
            "<< /Type /OCG /Name (Hidden) >>",
            "<< /Title (Carried title) /Author (Carried author) >>",
        ],
        "<< /Size {size} /Root 1 0 R /Info 10 0 R >>",
    )


def open_action() -> bytes:
    """Return a catalog of an open action, labels and more (7.7.2, 7.12, 12.4.2)."""
    catalog = (
        " /OpenAction [5 0 R /Fit] /PageMode /UseThumbs"
        " /ViewerPreferences << /HideToolbar true >>"
        " /Extensions << /ADBE << /BaseVersion /1.7 /ExtensionLevel 3 >> >>"
        " /PageLabels << /Nums [0 << /S /r >> 2 7 0 R] >>"
    )
    return write([*tree(catalog, "", "", "", ""), "<< /S /D /P (A-) /St 5 >>"])


def links() -> bytes:
    """Return three pages; 2 links to 3, 3 to 2 by GoTo (12.5.6.5, 12.6.4.2)."""
    link = "<< /Type /Annot /Subtype /Link /Rect [10 10 50 50] /Border [0 0 0] "
    return write(
        [
            *tree(
                "",
                " /Contents 6 0 R",
                " /Contents 6 0 R /Annots [7 0 R]",
                " /Contents 6 0 R /Annots [8 0 R]",
            ),
            LINE,
            link + "/Dest [5 0 R /Fit] >>",
            link + "/A << /S /GoTo /D [4 0 R /XYZ 0 200 0] >> >>",
        ]
    )


def outside_actions() -> bytes:
    """Return a square's and a page's additional action to page 2 (12.6.3)."""
    square = (
        "<< /Type /Annot /Subtype /Square /Rect [10 20 110 60]"
        " /AP << /N 8 0 R >> /AA << /E 10 0 R >> >>"
    )
    return write(
        [
            *tree(
                "",
                " /Contents 6 0 R /Annots [7 0 R]",
                " /Contents 6 0 R",
                " /Contents 6 0 R /AA 9 0 R",
            ),
            LINE,
            square,
            FRAME,
            f"<< /O {GO} >>",
            GO,
        ]
    )


def outside_link() -> bytes:
    """Return a framed link to the second page (12.5.6.5)."""
    link = (
        "<< /Type /Annot /Subtype /Link /Rect [10 20 110 60] /Border [0 0 1]"
        f" /C [0 0 1] /AP << /N 7 0 R >> {FIT} >>"
    )
    return write([*drawn("", " /Annots [6 0 R]", ""), link, FRAME])


def link_annotation(rect: str, dest: str) -> str:
    """Return a link annotation at `rect` to `dest` (12.5.6.5)."""
    return f"<< /Type /Annot /Subtype /Link /Rect [{rect}] {dest} >>"


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    near = "0 0 9 9"
    leaf = "<< /Limits [(a) (d)] /Names [(a) [3 0 R /Fit] (c) [3 0 R /Fit]] >>"
    attach = "/Type /Filespec /F ({0}) /UF ({0})"
    return {
        "split/annotations-behind-references.pdf": write(
            [
                *tree("", " /Annots 5 0 R", ""),
                *behind(5, "[7 0 R]", link_annotation(near, FIT)),
            ]
        ),
        "split/associated-files.pdf": write(
            [
                *tree(" /AF [5 0 R]", "", ""),
                (
                    f"<< {attach.format('data.txt')} /AFRelationship /Data"
                    " /EF << /F 6 0 R >> >>"
                ),
                stream("<< /Type /EmbeddedFile ", b"associated data\n"),
            ]
        ),
        "split/attachments.pdf": write(
            [
                *drawn(" /Names << /EmbeddedFiles 6 0 R >>", "", ""),
                "<< /Names [(note.txt) 7 0 R] >>",
                f"<< {attach.format('note.txt')} /EF << /F 8 0 R >> >>",
                stream("<< /Type /EmbeddedFile /Subtype /text#2Fplain ", b"attached"),
            ]
        ),
        "split/bookmarks-behind-references.pdf": write(
            [
                *tree(" /Outlines 5 0 R", "", ""),
                *behind(5, "<< /Type /Outlines /First 7 0 R /Last 7 0 R /Count 1 >>"),
                "<< /Title (a) /Parent 6 0 R /Dest [3 0 R /Fit] >>",
            ]
        ),
        "split/bookmarks.pdf": write(
            [
                *drawn(" /Outlines 6 0 R", "", ""),
                "<< /Type /Outlines /First 7 0 R /Last 7 0 R /Count 1 >>",
                f"<< /Title (Second page) /Parent 6 0 R {FIT} >>",
            ]
        ),
        "split/dests-behind-references.pdf": write(
            [
                *tree(" /Dests 6 0 R", " /Annots [5 0 R]", ""),
                link_annotation(near, "/Dest /far"),
                *behind(6, "<< /far [4 0 R /Fit] >>"),
            ]
        ),
        "split/document-parts.pdf": write(
            [
                *drawn(" /DPartRoot 6 0 R", " /DPart 7 0 R", " /DPart 7 0 R"),
                "<< /Type /DPartRoot /DPartRootNode 7 0 R >>",
                "<< /Type /DPart /Start 3 0 R /End 4 0 R >>",
            ]
        ),
        "split/form-fields.pdf": write(
            [
                *drawn(" /AcroForm << /Fields [6 0 R] >>", " /Annots [6 0 R]", ""),
                (
                    "<< /FT /Tx /T (Name) /V (Ada) /Type /Annot /Subtype /Widget"
                    " /Rect [10 10 100 30] /P 3 0 R >>"
                ),
            ]
        ),
        "split/info-intents-layers.pdf": info_intents_layers(),
        "split/inherited-behind-null.pdf": inherited_behind_null(),
        "split/labels-behind-references.pdf": write(
            [
                *tree(" /PageLabels 6 0 R", "", "", ""),
                *behind(
                    6,
                    "<< /Kids [8 0 R] >>",
                    "<< /Nums 10 0 R >>",
                    "[12 0 R 14 0 R 16 0 R << /S /D /St 18 0 R >>]",
                    "0",
                    "<< /S /r >>",
                    "1",
                    "7",
                ),
            ]
        ),
        "split/labels-shared-leaf.pdf": write(
            [
                *tree(" /PageLabels 6 0 R", "", "", ""),
                "<< /Kids [7 0 R 8 0 R] >>",
                "9 0 R",
                "9 0 R",
                "<< /Nums [0 << /S /D >> 2 << /S /r >>] >>",
            ]
        ),
        "split/labels-wide.pdf": labels_wide(),
        "split/link-behind-references.pdf": write(
            [
                *tree("", " /Annots [5 0 R]", ""),
                link_annotation(near, "/A 6 0 R"),
                *behind(6, "<< /S 8 0 R /D [4 0 R /Fit] >>", "/GoTo"),
            ]
        ),
        "split/links.pdf": links(),
        "split/name-tree-behind-references.pdf": write(
            [
                *tree(" /Names 6 0 R", " /Annots [5 0 R]", ""),
                link_annotation(near, "/Dest (far)"),
                *behind(
                    6,
                    "<< /Dests 8 0 R >>",
                    "<< /Kids 10 0 R >>",
                    "[12 0 R]",
                    "<< /Limits 14 0 R /Names 16 0 R >>",
                    "[(far) (far)]",
                    "[18 0 R [4 0 R /Fit]]",
                    "(far)",
                ),
            ]
        ),
        "split/name-tree-shared-leaf.pdf": write(
            [
                *tree(" /Names << /Dests 6 0 R >>", " /Annots [4 0 R 5 0 R]"),
                link_annotation("0 0 10 10", "/Dest (a)"),
                link_annotation("0 0 10 10", "/Dest (c)"),
                "<< /Kids [7 0 R 8 0 R] >>",
                "<< /Limits [(a) (b)] /Kids [9 0 R] >>",
                "<< /Limits [(c) (d)] /Kids [10 0 R] >>",
                "11 0 R",
                "11 0 R",
                leaf,
            ]
        ),
        "split/open-action.pdf": open_action(),
        "split/open-script-indirect.pdf": write(
            [*tree(" /OpenAction 5 0 R", "", ""), *behind(5, ALERT)]
        ),
        "split/open-script.pdf": write(tree(f" /OpenAction {ALERT}", "", "")),
        "split/outside-actions.pdf": outside_actions(),
        "split/outside-link.pdf": outside_link(),
        "split/packed-kids.pdf": packed_kids(),
        "split/pages.pdf": pages(),
        "split/parent-behind-reference.pdf": parent_behind_reference(),
        "split/parent-not-dictionary.pdf": parent_not_dictionary(),
        "split/scripts.pdf": write(
            [
                *drawn(" /Names << /JavaScript 6 0 R >>", "", ""),
                "<< /Names [(hello) 7 0 R] >>",
                r"<< /S /JavaScript /JS (app.alert\('hello'\);) >>",
            ]
        ),
        "split/structure-tree.pdf": write(
            [
                *drawn(
                    " /MarkInfo << /Marked true >> /StructTreeRoot 6 0 R",
                    " /StructParents 0",
                    "",
                ),
                "<< /Type /StructTreeRoot /K 7 0 R /ParentTree 8 0 R >>",
                "<< /Type /StructElem /S /P /P 6 0 R /Pg 3 0 R /K 0 >>",
                "<< /Nums [0 [7 0 R]] >>",
            ]
        ),
        "split/threads.pdf": write(
            [
                *tree(" /Threads [5 0 R]", " /B [6 0 R]", " /B [7 0 R]"),
                "<< /Type /Thread /F 6 0 R >>",
                *(
                    f"<< /Type /Bead /T 5 0 R /N {other} 0 R /V {other} 0 R"
                    f" /P {page} 0 R /R [0 0 100 100] >>"
                    for other, page in ((7, 3), (6, 4))
                ),
            ]
        ),
    }
