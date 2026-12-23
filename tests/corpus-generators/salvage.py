"""Corpus files under repair/ whose undamaged part reads (7.3.8.2, 7.5.4, 7.5.5, 7.7).

Each page is 200 x 100 and draws SQUARE, black from 20,20 to 70,70.
"""

import zlib
from collections.abc import Sequence

from pdf import V20, document, numbered, objects, stream, write
from repair import tableless
from security import encrypted
from xref import TREE, hybrid

SQUARE = b"0 g 20 20 50 50 re f"
CATALOG = "<< /Type /Catalog /Pages 2 0 R >>"
# The square, then 20 lines each drawing one from 100,20 to 150,70.
LINES = SQUARE + b"\n" + b"0 g 100 20 50 50 re f\n" * 20
# The trailer of `trailer-damaged.pdf`, its first ID string unreadable (7.3.4.3).
DAMAGED = "<< /Size 5 /Root 1 0 R /ID [<9z ) >>"
INFO = "<< /Producer (u) >>"


def page(contents: int, parent: int = 2, keys: str = "") -> str:
    """Return a page of page tree `parent` drawing stream `contents`, and `keys`."""
    return (
        f"<< /Type /Page /Parent {parent} 0 R /MediaBox [0 0 200 100] /Resources << >> "
        f"/Contents {contents} 0 R{keys} >>"
    )


def root(kids: str, count: int) -> str:
    """Return a page tree root of `kids` and `count`."""
    return f"<< /Type /Pages /Kids [{kids}] /Count {count} >>"


# Catalog 1, root 2 of kids 3, 9 and 4, pages 3 and 4 of contents 5.
ABSENT: list[str | bytes] = [
    CATALOG,
    root("3 0 R 9 0 R 4 0 R", 3),
    page(5),
    page(5),
    stream("<< ", SQUARE),
]
# Catalog 1, root 2 of kids 4 to 6, contents 3 (7.7.3.2).
THREE: list[str | bytes] = [
    CATALOG,
    root("4 0 R 5 0 R 6 0 R", 3),
    stream("<< ", SQUARE),
    page(3),
    page(3),
    page(3),
]
# Catalog 1, root 2, page 3 and its contents 4.
ONE: list[str | bytes] = [CATALOG, root("3 0 R", 1), page(4), stream("<< ", SQUARE)]


def kid_free() -> bytes:
    """Return ABSENT whose table gives object 9 as free (7.5.4)."""
    out = bytearray(V20)
    offsets: list[int | None] = [None, *objects(out, ABSENT)]
    return hybrid(out, [(0, offsets), (9, [None])], "<< /Size 10 /Root 1 0 R >>")


def kid_unparsable() -> bytes:
    """Return THREE whose second kid, page 5, is no dictionary (7.3.7)."""
    bodies = list(THREE)
    bodies[4] = page(3).removesuffix(" >>") + " ) >>"
    return write(bodies)


def cut_in_page(pages: int = 3) -> bytes:
    """Return THREE of `pages` kids, objects in order, cut 30 bytes into object 6."""
    kids = " ".join(f"{number} 0 R" for number in range(4, 4 + pages))
    data = write([*THREE[:1], root(kids, pages), THREE[2], *[page(3)] * pages])
    return data[: data.index(b"\n6 0 obj\n") + 1 + 30]


def cut_stream(data: bytes, cut: int, keys: str = "") -> bytes:
    """Return ONE whose last object, contents 4 of `data`, the file's end cuts at `cut`.

    Its Length is that of all `data` (7.3.8.2).
    """
    out = bytearray(V20)
    objects(out, ONE[:3])
    numbered(out, [(4, stream(f"<< {keys}", data)[: -len(b"\nendstream")])])
    end = len(out) - len(b"\nendobj\n") - len(data) + cut
    return bytes(out[:end])


def stream_cut() -> bytes:
    """Return contents LINES cut within its third line, after `0 g 100`."""
    third = LINES.index(b"\n", LINES.index(b"\n") + 1) + 1
    return cut_stream(LINES, third + len(b"0 g 100"))


def stream_cut_flate() -> bytes:
    """Return contents LINES under FlateDecode, its data cut halfway (7.4.4).

    Huffman codes only, so the data before the cut inflates to the square's line at
    least.
    """
    deflate = zlib.compressobj(9, zlib.DEFLATED, 15, 9, zlib.Z_HUFFMAN_ONLY)
    data = deflate.compress(LINES) + deflate.flush()
    half = len(data) // 2
    inflated = zlib.decompressobj().decompress(data[:half])
    if not inflated.startswith(SQUARE + b"\n"):
        raise ValueError(inflated)
    return cut_stream(data, half, "/Filter /FlateDecode ")


def trailer_damaged(trailer: str = DAMAGED) -> bytes:
    """Return ONE under a table and `trailer`."""
    return write(ONE, trailer)


def updated(
    bodies: Sequence[tuple[int, str]], trailer: str, *, head: bool = False
) -> bytes:
    """Return ONE and an update of objects `bodies`, object 0's entry first if `head` (7.5.6).

    `trailer` formats with `prev`, the offset of ONE's table.
    """
    out = bytearray(write(ONE))
    prev = int(out[out.rindex(b"startxref\n") :].split()[1])
    offsets = numbered(out, bodies)
    start = len(out)
    out += b"xref\n0 1\n0000000000 65535 f \n" if head else b"xref\n"
    for (number, _), offset in zip(bodies, offsets, strict=True):
        out += f"{number} 1\n{offset:010d} 00000 n \n".encode()
    out += f"trailer\n{trailer.format(prev=prev)}\nstartxref\n{start}\n%%EOF\n".encode()
    return bytes(out)


def encrypt_damaged(*, encrypt_unreadable: bool) -> bytes:
    """Return a file whose trailer holds Encrypt 4 before the damage (7.6.1).

    Either Encrypt 4 is no dictionary, or the first ID string cannot be read.
    """
    data = encrypted(3, "", TREE)
    start = data.rindex(b"/ID [")
    end = data.index(b"]", start) + 1
    if not encrypt_unreadable:
        return data[:start] + b"/ID [<9z )" + data[end:]
    data = data[:end] + b" )" + data[end:]
    # Same length, so the table's offsets hold.
    return data.replace(b"/Filter /Standard", b"/Filter )Standard", 1)


def table_from_one() -> bytes:
    """Return a page of contents 1 whose table's first subsection is `1 5` (7.5.4).

    Its entries, the first `0000000000 65535 f`, are of objects 0 to 4.
    """
    bodies: list[str | bytes] = [
        stream("<< ", SQUARE),
        "<< /Type /Catalog /Pages 3 0 R >>",
        root("4 0 R", 1),
        page(1, parent=3),
    ]
    data = document(
        bodies, header=V20, eol=b" \n", trailer="<< /Size {size} /Root 2 0 R >>"
    )
    return data.replace(b"\nxref\n0 5\n", b"\nxref\n1 5\n", 1)


def update_frees_one() -> bytes:
    """Return a page whose update's table, `1 1`, frees object 1 (7.5.4, 7.5.6).

    Its entry reads as object 0's, yet the file has object 0's entry.
    """
    bodies: list[str | bytes] = [
        INFO,
        "<< /Type /Catalog /Pages 3 0 R >>",
        root("4 0 R", 1),
        page(5, parent=3),
        stream("<< ", SQUARE),
    ]
    data = write(bodies, "<< /Size {size} /Root 2 0 R >>")
    prev = int(data[data.rindex(b"startxref\n") :].split()[1])
    trailer = f"<< /Size 6 /Root 2 0 R /Prev {prev} >>"
    tail = f"xref\n1 1\n0000000000 65535 f \ntrailer\n{trailer}\nstartxref\n"
    return data + f"{tail}{len(data)}\n%%EOF\n".encode()


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    return {
        "repair/kid-absent.pdf": write(ABSENT),
        "repair/kid-free.pdf": kid_free(),
        "repair/kid-unparsable.pdf": kid_unparsable(),
        "repair/cut-in-page.pdf": cut_in_page(),
        # More kids than the objects before the cut.
        "repair/cut-in-page-ten-kids.pdf": cut_in_page(10),
        # Catalog 1's Pages is page 3 of root 2 (7.7.2).
        "repair/pages-names-page.pdf": write(
            [
                "<< /Type /Catalog /Pages 3 0 R >>",
                root("3 0 R 4 0 R", 2),
                page(5),
                page(5),
                stream("<< ", SQUARE),
            ]
        ),
        # Page 3 holds X, object 5, no dictionary (7.3.7, 7.3.10).
        "repair/object-unparsable.pdf": write(
            [*ONE[:2], page(4, keys=" /X 5 0 R"), ONE[3], "<< /A ) >>"]
        ),
        "repair/stream-cut.pdf": stream_cut(),
        "repair/stream-cut-flate.pdf": stream_cut_flate(),
        "repair/trailer-damaged.pdf": trailer_damaged(),
        # Its startxref gives the trailer.
        "repair/trailer-damaged-no-table.pdf": tableless(trailer_damaged()),
        # Root only after the damage.
        "repair/trailer-damaged-before-root.pdf": trailer_damaged(
            "<< /Size 5 /ID [<9z ) /Root 1 0 R >>"
        ),
        "repair/trailer-damaged-encrypt-unreadable.pdf": encrypt_damaged(
            encrypt_unreadable=True
        ),
        "repair/trailer-damaged-encrypt-id-unreadable.pdf": encrypt_damaged(
            encrypt_unreadable=False
        ),
        "repair/table-from-one.pdf": table_from_one(),
        # Its update's Prev, before the damage, leads to no section.
        "repair/trailer-damaged-prev-nowhere.pdf": updated(
            [(5, INFO)], "<< /Size 6 /Root 1 0 R /Prev 9 /ID [<9z ) >>"
        ),
        # Its update's Prev only after the damage, the update holding object 0's entry.
        "repair/trailer-damaged-prev-after.pdf": updated(
            [(5, INFO)],
            "<< /Size 6 /Root 1 0 R /Info 5 0 R /ID [<9z ) /Prev {prev} >>",
            head=True,
        ),
        # Its update's Prev only after the damage, the update adding page 5 to page 3.
        "repair/trailer-damaged-prev-after-page.pdf": updated(
            [(1, CATALOG), (2, root("3 0 R 5 0 R", 2)), (5, page(4))],
            "<< /Size 6 /Root 1 0 R /ID [<9z ) /Prev {prev} >>",
        ),
        # Encrypt before the damage, its dictionary damaged (7.6.1).
        "repair/trailer-damaged-encrypt-inline.pdf": trailer_damaged(
            "<< /Size 5 /Root 1 0 R /Encrypt << /Filter /Standard /V 1 /R 2 /O ) >> >>"
        ),
        "repair/update-frees-one.pdf": update_frees_one(),
    }
