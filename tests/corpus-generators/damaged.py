"""Corpus files of a late header (7.5.2) or a lost trailer (7.5.5) under repair/."""

from collections.abc import Sequence

from pdf import BINARY, document, flate, objects
from security import encrypted
from xref import TREE

PAGE = "<< /Type /Page /Parent {} 0 R /MediaBox [0 0 612 792] /Resources << >> >>"
# Object 4 is the catalog.
CUT = [
    "<< /Type /Pages /Kids [2 0 R 3 0 R] /Count 2 >>",
    PAGE.format(1),
    PAGE.format(1),
    "<< /Type /Catalog /Pages 1 0 R >>",
]
LEAD = 4000


def numbered(out: bytearray, bodies: Sequence[tuple[int, str]]) -> None:
    """Append each object, a number and its body, to `out` in order."""
    for number, body in bodies:
        out += f"{number} 0 obj\n{body}\nendobj\n".encode()


def late() -> bytes:
    """Return a file after LEAD bytes, its offsets counted from the first byte."""
    lead = (b"x" * 79 + b"\n") * (LEAD // 80)
    out = document(
        TREE,
        header=lead + b"%PDF-1.7\n" + BINARY,
        eol=b" \n",
        trailer="<< /Size {size} /Root 1 0 R >>",
    )
    if out.index(b"%PDF-") != LEAD:
        raise ValueError(LEAD)
    return out


def whole() -> bytes:
    """Return the file of CUT, before it is cut."""
    trailer = "<< /Size {size} /Root 4 0 R >>"
    return document(CUT, header=b"%PDF-1.7\n" + BINARY, eol=b" \n", trailer=trailer)


def before_xref(data: bytes) -> bytes:
    """Return `data` cut before its `xref` keyword."""
    return data[: data.index(b"\nxref\n") + 1]


def in_xref() -> bytes:
    """Return the file of CUT cut within its third cross-reference entry."""
    data = whole()
    return data[: data.index(b"\nxref\n") + len(b"\nxref\n0 5\n") + 50]


def lost_stream() -> bytes:
    """Return a file of no cross-reference stream nor startxref.

    Its catalog 4 and page tree 3 are in object stream 2 (7.5.7).
    """
    members = [
        "<< /Type /Pages /Kids [1 0 R] /Count 1 >>",
        "<< /Type /Catalog /Pages 3 0 R >>",
    ]
    pairs = f"3 0 4 {len(members[0]) + 1} "
    keys = f"<< /Type /ObjStm /N 2 /First {len(pairs)} /Filter /FlateDecode "
    out = bytearray(b"%PDF-2.0\n" + BINARY)
    objects(out, [PAGE.format(3), flate(keys, (pairs + "\n".join(members)).encode())])
    return bytes(out)


def two_catalogs() -> bytes:
    """Return a file of no trailer: catalog 5 of 1 page, then catalog 1 of 2 pages.

    After them, a stream and an object not a dictionary, each read as of type Catalog (7.7.2).
    """
    out = bytearray(b"%PDF-1.7\n" + BINARY)
    numbered(
        out,
        [
            (5, "<< /Type /Catalog /Pages 6 0 R >>"),
            (6, "<< /Type /Pages /Kids [7 0 R] /Count 1 >>"),
            (7, PAGE.format(6)),
            (2, "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>"),
            (3, PAGE.format(2)),
            (4, PAGE.format(2)),
            (1, "<< /Type /Catalog /Pages 2 0 R >>"),
            (8, "<< /Type /Catalog /Length 0 >>\nstream\n\nendstream"),
            (9, "0 /Type /Catalog >>"),
        ],
    )
    return bytes(out)


def no_catalog() -> bytes:
    """Return a file of a page tree, with no catalog and no trailer."""
    out = bytearray(b"%PDF-1.7\n" + BINARY)
    objects(out, ["<< /Type /Pages /Kids [2 0 R] /Count 1 >>", PAGE.format(1)])
    return bytes(out)


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    return {
        "repair/late-header.pdf": late(),
        "repair/cut-before-xref.pdf": before_xref(whole()),
        "repair/cut-in-xref.pdf": in_xref(),
        "repair/lost-xref-stream.pdf": lost_stream(),
        "repair/two-catalogs.pdf": two_catalogs(),
        # Its Encrypt dictionary, object 4, is indirect (7.6.1).
        "repair/encrypted-no-trailer.pdf": before_xref(encrypted(3, "", TREE)),
        "repair/no-trailer-no-catalog.pdf": no_catalog(),
    }
