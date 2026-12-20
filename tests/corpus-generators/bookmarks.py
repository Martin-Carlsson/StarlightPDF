"""Corpus files whose bookmarks are read or added to.

ISO 32000-2:2020, 7.9.2.2, 12.3.2, 12.3.3 and 12.6.4.
"""

from pdf import V20, document, flate, numbered, objects, packed
from xref import FREE, member, used

TRAILER = "<< /Size {size} /Root 1 0 R >>"
CATALOG = "<< /Type /Catalog /Pages 2 0 R /Outlines 4 0 R >>"
ONE_PAGE = "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 200 200] >>"
PAGE = "<< /Type /Page /Parent 2 0 R >>"
# Bytes of each item of `backward()`, padded with spaces.
ITEM = 110


def write(bodies: list[str]) -> bytes:
    """Return a PDF 2.0 file of objects 1 on, each a body."""
    return document(bodies, header=b"%PDF-2.0\n", eol=b" \n", trailer=TRAILER)


def pages() -> bytes:
    """Return four 200 by 200 pages, the last cropped to 10 20 110 170, no outline."""
    return write(
        [
            "<< /Type /Catalog /Pages 2 0 R >>",
            (
                "<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R 6 0 R] /Count 4"
                " /MediaBox [0 0 200 200] >>"
            ),
            PAGE,
            PAGE,
            PAGE,
            "<< /Type /Page /Parent 2 0 R /CropBox [10 20 110 170] >>",
        ]
    )


def last() -> bytes:
    """Return one page and no outline, object numbers declared to 2^32 - 3 (7.5.4)."""
    body = write(["<< /Type /Catalog /Pages 2 0 R >>", ONE_PAGE, PAGE])
    extra = b"4294967293 1\n0000000000 00000 f \ntrailer\n"
    return body.replace(b"trailer\n", extra, 1)


def read() -> bytes:
    """Return four pages and an outline of every kind of title and target.

    Top level: `Part — Løn`, PDFDocEncoding (7.9.2.2, D.2), open, an explicit
    Dest to page 2, Fit; `GoTo`, closed, a GoTo action to page 4, XYZ 20 180
    zoom 2 (12.6.4.2); `Web`, bold and italic, a URI action (12.6.4.8), Next
    null (7.3.9).
    Under `Part — Løn`: `Ωmega 𝄞`, UTF-16BE, colour 0.2 0.4 1, Dest the name
    /intro of the catalog's Dests; `Café ✓`, UTF-8, Dest the string (chapter)
    of the Dests name tree; `Named GoTo`, a GoTo action to /intro (12.3.2.4).
    Under `GoTo`: `Inner`, Dest page 1, XYZ null null null, C of one number.
    """
    return write(
        [
            (
                "<< /Type /Catalog /Pages 2 0 R /Outlines 7 0 R /Dests 15 0 R"
                " /Names << /Dests 16 0 R >> >>"
            ),
            (
                "<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R 6 0 R] /Count 4"
                " /MediaBox [0 0 200 200] >>"
            ),
            PAGE,
            PAGE,
            PAGE,
            PAGE,
            "<< /Type /Outlines /First 8 0 R /Last 13 0 R /Count 6 >>",
            (
                "<< /Title (Part \\204 L\\370n) /Parent 7 0 R /Next 12 0 R"
                " /First 9 0 R /Last 11 0 R /Count 3 /Dest [4 0 R /Fit] >>"
            ),
            (
                "<< /Title <FEFF03A9006D0065006700610020D834DD1E> /Parent 8 0 R"
                " /Next 10 0 R /Dest /intro /C [0.2 0.4 1] >>"
            ),
            (
                "<< /Title <EFBBBF436166C3A920E29C93> /Parent 8 0 R /Prev 9 0 R"
                " /Next 11 0 R /Dest (chapter) >>"
            ),
            (
                "<< /Title (Named GoTo) /Parent 8 0 R /Prev 10 0 R"
                " /A << /S /GoTo /D /intro >> >>"
            ),
            (
                "<< /Title (GoTo) /Parent 7 0 R /Prev 8 0 R /Next 13 0 R /First 14 0 R"
                " /Last 14 0 R /Count -1 /A << /S /GoTo /D [6 0 R /XYZ 20 180 2] >> >>"
            ),
            (
                "<< /Title (Web) /Parent 7 0 R /Prev 12 0 R /Next null /F 3"
                " /A << /S /URI /URI (https://example.com/a) >> >>"
            ),
            (
                "<< /Title (Inner) /Parent 12 0 R /Dest [3 0 R /XYZ null null null]"
                " /C [1] >>"
            ),
            "<< /intro [5 0 R /FitH 150] >>",
            "<< /Names [(chapter) [6 0 R /Fit]] >>",
        ]
    )


def outline(items: list[str], first: int, last: int, count: str = "") -> bytes:
    """Return one page and an outline of `items`, objects 5 on (12.3.3)."""
    root = f"<< /Type /Outlines /First {first} 0 R /Last {last} 0 R{count} >>"
    return write([CATALOG, ONE_PAGE, PAGE, root, *items])


def leaf() -> bytes:
    """Return P, open with no children, under a root without Count (12.3.3)."""
    return outline(["<< /Title (P) /Parent 4 0 R /Count 0 >>"], 5, 5)


def unboxed(view: str = "/Fit") -> bytes:
    """Return item A, Dest page 1, `view`, the page's MediaBox three numbers (7.9.5)."""
    pages = ONE_PAGE.replace("[0 0 200 200]", "[0 0 200]")
    root = "<< /Type /Outlines /First 5 0 R /Last 5 0 R >>"
    item = f"<< /Title (A) /Parent 4 0 R /Dest [3 0 R {view}] >>"
    return write([CATALOG, pages, PAGE, root, item])


def unboxed_position() -> bytes:
    """Return `unboxed()` at XYZ 10 150 0 (7.7.3.3)."""
    return unboxed("/XYZ 10 150 0")


def cycle() -> bytes:
    """Return top-level items A and B, B's Next A: no item is last (12.3.3)."""
    return outline(
        [
            "<< /Title (A) /Parent 4 0 R /Next 6 0 R >>",
            "<< /Title (B) /Parent 4 0 R /Prev 5 0 R /Next 5 0 R >>",
        ],
        5,
        6,
    )


def count() -> bytes:
    """Return A, open, Count 4 over its one child A1, then B (12.3.3)."""
    return outline(
        [
            (
                "<< /Title (A) /Parent 4 0 R /Next 7 0 R /First 6 0 R /Last 6 0 R"
                " /Count 4 >>"
            ),
            "<< /Title (A1) /Parent 5 0 R >>",
            "<< /Title (B) /Parent 4 0 R /Prev 5 0 R >>",
        ],
        5,
        7,
        " /Count 3",
    )


def untitled() -> bytes:
    """Return one item without its required Title, Dest page 1, Fit (12.3.3)."""
    return outline(["<< /Parent 4 0 R /Dest [3 0 R /Fit] >>"], 5, 5)


def orphan() -> bytes:
    """Return item A, Dest a page object outside the page tree (12.3.2.2)."""
    return outline(
        ["<< /Title (A) /Parent 4 0 R /Dest [6 0 R /Fit] >>", PAGE],
        5,
        5,
    )


def broken() -> bytes:
    """Return A, its Next direct, its First and the root's Last 42 (12.3.3)."""
    return outline(
        [
            (
                "<< /Title (A) /Parent 4 0 R /Next << /Title (D) /Parent 4 0 R >>"
                " /First 6 0 R /Last 6 0 R >>"
            ),
            "42",
        ],
        5,
        6,
    )


def direct() -> bytes:
    """Return item A under an outline root direct in the catalog (7.7.2)."""
    catalog = (
        "<< /Type /Catalog /Pages 2 0 R"
        " /Outlines << /Type /Outlines /First 4 0 R /Last 4 0 R >> >>"
    )
    return write([catalog, ONE_PAGE, PAGE, "<< /Title (A) >>"])


def deep() -> bytes:
    """Return L0 to L7, each open and the parent of the next (12.3.3)."""
    levels = 8
    items: list[str] = []
    for level in range(levels):
        number = 5 + level
        kids = (
            f" /First {number + 1} 0 R /Last {number + 1} 0 R"
            f" /Count {levels - 1 - level}"
            if level < levels - 1
            else ""
        )
        items.append(f"<< /Title (L{level}) /Parent {number - 1} 0 R{kids} >>")
    return outline(items, 5, 5, f" /Count {levels}")


def backward(count: int) -> bytes:
    """Return `count` top-level items, objects 5 on, in Flate object stream 5 + `count`.

    Each item's Next is the member before it, so the walk runs toward the stream's
    start (7.5.7, 12.3.3); a Flate cross-reference stream follows (7.5.8).
    """
    holder = 5 + count
    items = []
    for index in range(count):
        number = 5 + index
        prev = f" /Prev {number + 1} 0 R" if index < count - 1 else ""
        after = f" /Next {number - 1} 0 R" if index > 0 else ""
        item = f"<< /Title ({index}) /Parent 4 0 R{prev}{after} >>"
        items.append((number, item.ljust(ITEM)))
    root = f"<< /Type /Outlines /First {holder - 1} 0 R /Last 5 0 R /Count {count} >>"
    out = bytearray(V20)
    rows = FREE + b"".join(
        used(offset) for offset in objects(out, [CATALOG, ONE_PAGE, PAGE, root])
    )
    rows += b"".join(member(holder, index) for index in range(count))
    (stream,) = numbered(out, [(holder, packed(items, "\n", 9))])
    start = len(out)
    keys = f"<< /Type /XRef /Size {holder + 2} /W [1 4 2] /Root 1 0 R "
    keys += "/Filter /FlateDecode "
    numbered(out, [(holder + 1, flate(keys, rows + used(stream) + used(start)))])
    out += f"startxref\n{start}\n%%EOF\n".encode()
    return bytes(out)


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    return {
        "bookmarks/object-stream-backward-670.pdf": backward(670),
        "bookmarks/object-stream-backward-2000.pdf": backward(2000),
        "bookmarks/broken.pdf": broken(),
        "bookmarks/count.pdf": count(),
        "bookmarks/cycle.pdf": cycle(),
        "bookmarks/deep.pdf": deep(),
        "bookmarks/direct.pdf": direct(),
        "bookmarks/last.pdf": last(),
        "bookmarks/leaf.pdf": leaf(),
        "bookmarks/orphan.pdf": orphan(),
        "bookmarks/pages.pdf": pages(),
        "bookmarks/read.pdf": read(),
        "bookmarks/unboxed.pdf": unboxed(),
        "bookmarks/unboxed-position.pdf": unboxed_position(),
        "bookmarks/untitled.pdf": untitled(),
    }
