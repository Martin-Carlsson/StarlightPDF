"""Corpus files of a late header (7.5.2) or a lost trailer (7.5.5) under repair/."""

from flate import then_reserved
from pdf import BINARY, document, flate, numbered, objects, stream
from security import encrypted
from xref import TREE

PAGE = "<< /Type /Page /Parent {} 0 R /MediaBox [0 0 612 792] /Resources << >> >>"
# A PDF of no endstream: its own objects 4 and 2, and object 9 only it defines.
EMBEDDED = (
    b"%PDF-1.7\n4 0 obj\n(embedded)\nendobj\n"
    b"2 0 obj\n<< /Type /Pages /Kids [] /Count 0 >>\nendobj\n"
    b"9 0 obj\n(inner)\nendobj\n"
)
# EMBEDDED and its catalog 7, a table, a trailer, object stream 8 of object 9 and
# cross-reference stream 10; object 10's data ends where its holder's does.
EMBEDDED_TRAILER = (
    EMBEDDED[: EMBEDDED.index(b"9 0 obj")]
    + b"7 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n"
    + b"xref\n0 1\n0000000000 65535 f \ntrailer\n<< /Size 11 /Root 7 0 R >>\n"
    + b"8 0 obj\n<< /Type /ObjStm /N 1 /First 4 /Length 11 >>\nstream\n9 0 (inner)\n"
    + b"10 0 obj\n<< /Type /XRef /Size 11 /W [1 1 1] /Root 7 0 R /Length 0 >>\nstream\n"
)
# EMBEDDED's objects after a stream 11 of its own, of 300 bytes.
NESTED = (
    b"%PDF-1.7\n11 0 obj\n<< /Length 300 >>\nstream\n"
    + b" " * 300
    + b"\nendstream\nendobj\n"
    + EMBEDDED.removeprefix(b"%PDF-1.7\n")
)
REAL = "(real)"
# The right Length of EMBEDDED.
RIGHT = f"/Length {len(EMBEDDED)}"
# Each object stream's decoded size; three exceed 2000, none alone does.
SPACES = 1000
# Object 4 is the catalog.
CUT = [
    "<< /Type /Pages /Kids [2 0 R 3 0 R] /Count 2 >>",
    PAGE.format(1),
    PAGE.format(1),
    "<< /Type /Catalog /Pages 1 0 R >>",
]
LEAD = 4000
# Page tree nodes chained in node_chain's object stream.
CHAIN = 120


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

    After them, a stream and a non-dictionary, each of type Catalog (7.7.2).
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


def holder(keys: str, data: bytes) -> str:
    """Return stream object 5's body: dictionary `keys`, then `data` and endstream."""
    keys = " ".join(["<<", *keys.split(), ">>"])
    return f"{keys}\nstream\n{data.decode()}\nendstream"


def holds_pdf(length: str, *, trailer: bool = True, data: bytes = EMBEDDED) -> bytes:
    """Return a file of no xref: TREE, object 4, then stream 5 of `data` (7.3.8).

    `length` is stream 5's Length key, if any; its value 6 0 R is object 6 after it.
    """
    out = bytearray(b"%PDF-1.7\n" + BINARY)
    bodies = [*enumerate(TREE, 1), (4, REAL), (5, holder(length, data))]
    if length.endswith("6 0 R"):
        bodies.append((6, str(len(data))))
    numbered(out, bodies)
    if trailer:
        out += b"trailer\n<< /Root 1 0 R >>\n"
    return bytes(out)


def redefined() -> bytes:
    """Return a file of no xref: object 4 twice, then stream 5 of EMBEDDED (7.5.6)."""
    out = bytearray(b"%PDF-1.7\n" + BINARY)
    bodies = [*enumerate(TREE, 1), (4, "(first)"), (4, "(second)")]
    numbered(out, [*bodies, (5, holder(RIGHT, EMBEDDED))])
    out += b"trailer\n<< /Root 1 0 R >>\n"
    return bytes(out)


def unended() -> bytes:
    """Return a file of no xref: stream 5 of EMBEDDED, then stream 6, unended.

    Page 3 and the trailer follow stream 6's data (7.3.8.1).
    """
    out = bytearray(b"%PDF-1.7\n" + BINARY)
    catalog, tree, page = TREE
    bodies = [(1, catalog), (2, tree), (4, REAL)]
    numbered(out, [*bodies, (5, holder(RIGHT, EMBEDDED))])
    out += b"6 0 obj\n<< /Length 12 >>\nstream\nunended data\n"
    numbered(out, [(3, page)])
    out += b"trailer\n<< /Root 1 0 R >>\n"
    return bytes(out)


def packed(number: int) -> bytes:
    """Return an object stream of object `number` after SPACES spaces (7.5.7)."""
    pairs = " " * SPACES + f"{number} 0 "
    keys = f"<< /Type /ObjStm /N 1 /First {len(pairs)} /Filter /FlateDecode "
    return flate(keys, (pairs + "(x)").encode())


def past_limit() -> bytes:
    """Return a file of no xref: TREE, then object streams 4 to 6, and a trailer."""
    out = bytearray(b"%PDF-1.7\n" + BINARY)
    objects(out, [*TREE, *(packed(number) for number in (7, 8, 9))])
    out += b"trailer\n<< /Root 1 0 R >>\n"
    return bytes(out)


def after_open() -> bytes:
    """Return TREE, object 4 and object streams 5 to 7 under a table (7.5.4).

    The table's entry of object 4 gives object 3's offset.
    """
    bodies: list[str | bytes] = [*TREE, REAL, *(packed(n) for n in (8, 9, 10))]
    out = document(
        bodies,
        header=b"%PDF-1.7\n" + BINARY,
        eol=b" \n",
        trailer="<< /Size {size} /Root 1 0 R >>",
    )
    page = out.index(b"3 0 obj")
    entries = out.index(b"\nxref\n") + len(b"\nxref\n0 8\n")
    wrong = entries + 4 * 20
    return out[:wrong] + f"{page:010d}".encode() + out[wrong + 10 :]


def node_chain() -> bytes:
    """Return a file of no xref whose object stream ends in a reserved block (7.5.7).

    Its members, objects 3 on, are a chain of CHAIN page tree nodes (7.7.3.2).
    """
    page = CHAIN + 3
    pairs, body = "", ""
    for number in range(3, page):
        pairs += f"{number} {len(body)} "
        body += f"<< /Type /Pages /Kids [{number + 1} 0 R] >>\n"
    keys = f"<< /Type /ObjStm /N {CHAIN} /First {len(pairs)} /Filter /FlateDecode "
    catalog, tree, _ = TREE
    out = bytearray(b"%PDF-1.7\n" + BINARY)
    numbered(
        out,
        [
            (1, catalog),
            (2, tree),
            (page, PAGE.format(page - 1)),
            (page + 1, stream(keys, then_reserved((pairs + body).encode()))),
        ],
    )
    out += b"trailer\n<< /Root 1 0 R >>\n"
    return bytes(out)


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    return {
        "repair/stream-holds-pdf.pdf": holds_pdf(f"/Length {len(NESTED)}", data=NESTED),
        "repair/stream-holds-pdf-length-indirect.pdf": holds_pdf(
            "/Length 6 0 R", data=NESTED
        ),
        "repair/stream-holds-pdf-length-wrong.pdf": holds_pdf("/Length 10"),
        "repair/stream-holds-pdf-length-missing.pdf": holds_pdf(""),
        "repair/stream-holds-pdf-no-trailer.pdf": holds_pdf(
            f"/Length {len(EMBEDDED_TRAILER)}", trailer=False, data=EMBEDDED_TRAILER
        ),
        "repair/object-redefined-around-stream.pdf": redefined(),
        "repair/stream-unended.pdf": unended(),
        "repair/object-streams-past-decoded-limit.pdf": past_limit(),
        "repair/object-streams-past-decoded-limit-after-open.pdf": after_open(),
        "repair/late-header.pdf": late(),
        "repair/cut-before-xref.pdf": before_xref(whole()),
        "repair/cut-in-xref.pdf": in_xref(),
        "repair/lost-xref-stream.pdf": lost_stream(),
        "repair/two-catalogs.pdf": two_catalogs(),
        # Its Encrypt dictionary, object 4, is indirect (7.6.1).
        "repair/encrypted-no-trailer.pdf": before_xref(encrypted(3, "", TREE)),
        "repair/no-trailer-no-catalog.pdf": no_catalog(),
        "repair/object-stream-damaged-after-node-chain.pdf": node_chain(),
    }
