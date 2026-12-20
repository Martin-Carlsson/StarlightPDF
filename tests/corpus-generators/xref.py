"""Cross-reference streams, hybrid files and xref-stream-index-overlap.pdf."""

from collections.abc import Sequence

from pdf import TRAILER, V20, numbered, objects, packed, stream, table

TREE = [
    "<< /Type /Catalog /Pages 2 0 R >>",
    "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << >> >>",
]
FREE = b"\0\0\0\0\0\xff\xff"


def used(offset: int) -> bytes:
    """Return a /W [1 4 2] row of an in-use object at `offset`."""
    return b"\1" + offset.to_bytes(4, "big") + b"\0\0"


def member(holder: int, index: int) -> bytes:
    """Return a /W [1 4 2] row of the object at `index` in object stream `holder`."""
    return b"\2" + holder.to_bytes(4, "big") + index.to_bytes(2, "big")


def ending(out: bytearray, before: bytes, after: bytes = b"") -> bytes:
    """Return `out`, then a cross-reference stream and startxref (7.5.8).

    Its rows, of /W [1 4 2], are `before`, its own, then `after`.
    """
    start = len(out)
    number = len(before) // len(FREE)
    size = number + 1 + len(after) // len(FREE)
    keys = f"<< /Type /XRef /Size {size} /W [1 4 2] /Root 1 0 R "
    numbered(out, [(number, stream(keys, before + used(start) + after))])
    out += f"startxref\n{start}\n%%EOF\n".encode()
    return bytes(out)


def overlap() -> bytes:
    """Return a file whose /Index gives object 1 twice, the later rightly (7.5.8.2)."""
    out = bytearray(b"%PDF-2.0\n")
    catalog, tree, page = objects(out, TREE)
    start = len(out)
    rows = FREE + used(tree) + used(catalog) + FREE + used(tree) + used(page)
    keys = "<< /Type /XRef /Size 5 /W [1 4 2] /Index [0 2 1 1 0 1 2 3] /Root 1 0 R "
    out += b"4 0 obj\n" + stream(keys, rows + used(start)) + b"\nendobj\n"
    out += f"startxref\n{start}\n%%EOF\n".encode()
    return bytes(out)


def hybrid(
    out: bytearray,
    subsections: Sequence[tuple[int, Sequence[int | None]]],
    trailer: str,
) -> bytes:
    """Return `out`, a table of subsections, first number and offsets, then `trailer`.

    None marks an object free, as a hybrid file's table does one compressed (7.5.8.4).
    """
    start = len(out)
    out += b"xref\n"
    for first, offsets in subsections:
        out += f"{first} {len(offsets)}\n".encode()
        for number, offset in enumerate(offsets, first):
            if number == 0:
                out += b"0000000000 65535 f\r\n"
            elif offset is None:
                out += b"0000000000 00001 f\r\n"
            else:
                out += f"{offset:010d} 00000 n\r\n".encode()
    out += f"trailer\n{trailer}\nstartxref\n{start}\n%%EOF\n".encode()
    return bytes(out)


def free_in_table(*, split: bool) -> bytes:
    """Return a file whose table marks page 3 free, its XRefStm in object stream 5.

    Split, the table's subsections are 0 1 and 1 6.
    """
    out = bytearray(V20)
    catalog, tree = objects(out, TREE[:2])
    keys = "<< /Type /XRef /Size 7 /W [1 4 2] /Index [3 1] "
    holder, start = numbered(
        out, [(5, packed([(3, TREE[2])])), (6, stream(keys, member(5, 0)))]
    )
    offsets = [None, catalog, tree, None, None, holder, start]
    subsections = [(0, offsets[:1]), (1, offsets[1:])] if split else [(0, offsets)]
    return hybrid(out, subsections, f"<< /Size 7 /Root 1 0 R /XRefStm {start} >>")


def unreadable_stream() -> bytes:
    """Return a file whose table frees object 4 and leaves out 5.

    Its XRefStm, object 6, has an unknown filter.
    """
    out = bytearray(V20)
    offsets: list[int | None] = [None, *objects(out, TREE), None]
    keys = "<< /Type /XRef /Size 7 /W [1 4 2] /Index [4 2] /Filter /Unknown "
    (start,) = numbered(out, [(6, stream(keys, used(0) * 2))])
    trailer = f"<< /Size 7 /Root 1 0 R /XRefStm {start} >>"
    return hybrid(out, [(0, offsets), (6, [start])], trailer)


def in_use_in_table() -> bytes:
    """Return a file whose table gives object 4 as (table), its XRefStm as (stream)."""
    out = bytearray(V20)
    offsets: list[int | None] = [None, *objects(out, [*TREE, "(table)"])]
    keys = "<< /Type /XRef /Size 7 /W [1 4 2] /Index [4 1] "
    offsets += numbered(
        out, [(5, packed([(4, "(stream)")])), (6, stream(keys, member(5, 0)))]
    )
    trailer = f"<< /Size 7 /Root 1 0 R /XRefStm {offsets[6]} >>"
    return hybrid(out, [(0, offsets)], trailer)


def free_in_later_section() -> bytes:
    """Return a file whose update's table frees object 4, its XRefStm giving 6 only."""
    out = bytearray(V20)
    offsets = objects(out, [*TREE, "(old)"])
    first = len(out)
    table(out, offsets, eol=b"\r\n", trailer=TRAILER)
    keys = "<< /Type /XRef /Size 8 /W [1 4 2] /Index [6 1] "
    holder, start = numbered(
        out, [(5, packed([(6, "(new)")])), (7, stream(keys, member(5, 0)))]
    )
    trailer = f"<< /Size 8 /Root 1 0 R /Prev {first} /XRefStm {start} >>"
    return hybrid(out, [(0, [None]), (4, [None, holder, None, start])], trailer)


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    return {
        "page-count/xref-stream-index-overlap.pdf": overlap(),
        "page-count/hybrid-free-in-table.pdf": free_in_table(split=False),
        "page-count/hybrid-free-in-second-subsection.pdf": free_in_table(split=True),
        "page-count/hybrid-unreadable-stream.pdf": unreadable_stream(),
        "page-count/hybrid-in-use-in-table.pdf": in_use_in_table(),
        "page-count/hybrid-free-in-later-section.pdf": free_in_later_section(),
    }
