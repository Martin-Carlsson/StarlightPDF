"""Corpus files whose pages are inserted into others.

ISO 32000-2:2020, 7.7.3.4, 12.3.2.2 and 12.3.2.4.
"""

from pdf import document, stream

TRAILER = "<< /Size {size} /Root 1 0 R >>"
CATALOG = "<< /Type /Catalog /Pages 2 0 R >>"
FORM = "<< /Type /XObject /Subtype /Form /BBox [0 0 10 10] "


def write(bodies: list[str | bytes]) -> bytes:
    """Return a PDF 2.0 file of objects 1 on, each a body."""
    return document(bodies, header=b"%PDF-2.0\n", eol=b" \n", trailer=TRAILER)


def xobject(number: int) -> str:
    """Return resources naming the form `number` /X."""
    return f"<< /XObject << /X {number} 0 R >> >>"


def target() -> bytes:
    """Return two pages under a root giving every inheritable attribute (7.7.3.4).

    Both are 100 by 50 cropped and rotated 270; the first paints the root's /X,
    0.9 g, after nothing, the second its own, 0.8 g, after 3 w.
    """
    return write(
        [
            CATALOG,
            (
                "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 100 100]"
                f" /CropBox [0 0 100 50] /Rotate 270 /Resources {xobject(5)} >>"
            ),
            "<< /Type /Page /Parent 2 0 R /Contents 6 0 R >>",
            f"<< /Type /Page /Parent 2 0 R /Contents 7 0 R /Resources {xobject(8)} >>",
            stream(FORM, b"0.9 g"),
            stream("<< ", b"/X Do"),
            stream("<< ", b"3 w /X Do"),
            stream(FORM, b"0.8 g"),
        ]
    )


def inherited() -> bytes:
    """Return three pages inheriting from the root and a node (7.7.3.4).

    The first inherits the root's 200 by 300 MediaBox and /X, 0.1 g, and no
    rotation; the second the node's Rotate 90, CropBox 10 20 190 280 and /X,
    0.2 g, behind a reference; the third the node's CropBox, its own MediaBox
    400 by 500, Rotate 180 and /X, 0.3 g. Each paints /X, the last two after
    1 w and 2 w.
    """
    return write(
        [
            CATALOG,
            (
                "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 3 /MediaBox [0 0 200 300]"
                f" /Resources {xobject(10)} >>"
            ),
            "<< /Type /Page /Parent 2 0 R /Contents 7 0 R >>",
            (
                "<< /Type /Pages /Parent 2 0 R /Kids [5 0 R 6 0 R] /Count 2 /Rotate 90"
                " /CropBox [10 20 190 280] /Resources 13 0 R >>"
            ),
            "<< /Type /Page /Parent 4 0 R /Contents 8 0 R >>",
            (
                "<< /Type /Page /Parent 4 0 R /Contents 9 0 R /MediaBox [0 0 400 500]"
                f" /Rotate 180 /Resources {xobject(12)} >>"
            ),
            stream("<< ", b"/X Do"),
            stream("<< ", b"1 w /X Do"),
            stream("<< ", b"2 w /X Do"),
            stream(FORM, b"0.1 g"),
            stream(FORM, b"0.2 g"),
            stream(FORM, b"0.3 g"),
            xobject(11),
        ]
    )


def links() -> bytes:
    """Return three 100 by 100 pages linking each other (12.3.2.2, 12.3.2.4).

    The first, 0.4 g, links the second by an explicit Dest; the second, 0.5 g,
    the first by the string (zero) of the Dests name tree, whose value is a
    dictionary, and the third by a GoTo action to the name /last of the
    catalog's Dests; the third, 0.6 g, the first by a GoTo action.
    """
    link = "<< /Type /Annot /Subtype /Link /Rect [10 10 50 50] /Border [0 0 0]"
    return write(
        [
            (
                "<< /Type /Catalog /Pages 2 0 R /Dests 13 0 R"
                " /Names << /Dests 14 0 R >> >>"
            ),
            (
                "<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R] /Count 3"
                " /MediaBox [0 0 100 100] /Resources << >> >>"
            ),
            "<< /Type /Page /Parent 2 0 R /Contents 6 0 R /Annots [9 0 R] >>",
            "<< /Type /Page /Parent 2 0 R /Contents 7 0 R /Annots [10 0 R 11 0 R] >>",
            "<< /Type /Page /Parent 2 0 R /Contents 8 0 R /Annots [12 0 R] >>",
            stream("<< ", b"0.4 g"),
            stream("<< ", b"0.5 g"),
            stream("<< ", b"0.6 g"),
            f"{link} /Dest [4 0 R /Fit] >>",
            f"{link} /Dest (zero) >>",
            f"{link} /A << /S /GoTo /D /last >> >>",
            f"{link} /A << /S /GoTo /D [3 0 R /XYZ 0 100 0] >> >>",
            "<< /last [5 0 R /Fit] >>",
            "<< /Names [(zero) 15 0 R] >>",
            "<< /D [3 0 R /Fit] >>",
        ]
    )


def dangling() -> bytes:
    """Return a 100 by 100 page, 0.7 g, linking destinations it lacks (12.3.2.4).

    The first by the name /last of a Dests it has not, the second by the
    string (zero) of a GoTo action, with no name tree: links.pdf defines both.
    """
    link = "<< /Type /Annot /Subtype /Link /Rect [10 10 50 50] /Border [0 0 0]"
    return write(
        [
            CATALOG,
            (
                "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 100 100]"
                " /Resources << >> >>"
            ),
            "<< /Type /Page /Parent 2 0 R /Contents 4 0 R /Annots [5 0 R 6 0 R] >>",
            stream("<< ", b"0.7 g"),
            f"{link} /Dest /last >>",
            f"{link} /A << /S /GoTo /D (zero) >> >>",
        ]
    )


def nested() -> bytes:
    """Return two 100 by 100 pages, cropped to 100 by 50 by the root (7.7.3.4).

    The first, 0.1 g, is under a node whose CropBox is null, which gives none;
    the second, 0.2 g, is a kid of the root.
    """
    return write(
        [
            CATALOG,
            (
                "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 100 100]"
                " /CropBox [0 0 100 50] /Resources << >> >>"
            ),
            "<< /Type /Pages /Parent 2 0 R /Kids [5 0 R] /Count 1 /CropBox null >>",
            "<< /Type /Page /Parent 2 0 R /Contents 7 0 R >>",
            "<< /Type /Page /Parent 3 0 R /Contents 6 0 R >>",
            stream("<< ", b"0.1 g"),
            stream("<< ", b"0.2 g"),
        ]
    )


def untyped() -> bytes:
    """Return two 100 by 100 pages without Type under a node without one (7.7.3.2).

    The first, 0.4 g, links the second, 0.5 g, by an explicit Dest (12.3.2.2).
    """
    link = "<< /Type /Annot /Subtype /Link /Rect [10 10 50 50] /Border [0 0 0]"
    return write(
        [
            CATALOG,
            (
                "<< /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 100 100]"
                " /Resources << >> >>"
            ),
            "<< /Parent 2 0 R /Contents 5 0 R /Annots [7 0 R] >>",
            "<< /Parent 2 0 R /Contents 6 0 R >>",
            stream("<< ", b"0.4 g"),
            stream("<< ", b"0.5 g"),
            f"{link} /Dest [4 0 R /Fit] >>",
        ]
    )


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    return {
        "insert/dangling.pdf": dangling(),
        "insert/inherited.pdf": inherited(),
        "insert/links.pdf": links(),
        "insert/nested.pdf": nested(),
        "insert/target.pdf": target(),
        "insert/untyped.pdf": untyped(),
    }
