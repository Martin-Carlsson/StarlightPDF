"""Cross-reference streams, and page-count/xref-stream-index-overlap.pdf."""

from pdf import numbered, objects, stream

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


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    return {"page-count/xref-stream-index-overlap.pdf": overlap()}
