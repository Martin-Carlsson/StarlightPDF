"""Page trees naming a kid more than once (7.7.3.2)."""

from pdf import V20, flate, numbered, objects, packed, write
from xref import FREE, hybrid, member, used

CATALOG = "<< /Type /Catalog /Pages 2 0 R >>"


def refs(number: int, times: int) -> str:
    """Return `times` references to object `number`."""
    return " ".join([f"{number} 0 R"] * times)


def shared_nodes() -> bytes:
    """Return a root naming node 3 100 times, 3 naming 4 so, 4 naming page 5 so.

    A free entry names object 100000 (7.5.4), so the file declares 100,001 objects.
    """
    out = bytearray(V20)
    offsets = objects(
        out,
        [
            CATALOG,
            f"<< /Type /Pages /Kids [{refs(3, 100)}] /Count 1 >>",
            *[
                f"<< /Type /Pages /Parent {n - 1} 0 R /Kids [{refs(n + 1, 100)}] "
                "/Count 1 >>"
                for n in (3, 4)
            ],
            "<< /Type /Page /Parent 4 0 R /MediaBox [0 0 200 200] /Resources << >> >>",
        ],
    )
    trailer = "<< /Size 100001 /Root 1 0 R >>"
    return hybrid(out, [(0, [None, *offsets]), (100000, [None])], trailer)


def repeated(times: int) -> bytes:
    """Return a root whose Kids, array 5 in object stream 4, names page 3 `times` times.

    Its cross-reference stream frees object `times` + 6 (7.5.8.2).
    """
    out = bytearray(V20)
    catalog, root, page = objects(
        out,
        [
            CATALOG,
            f"<< /Type /Pages /Kids 5 0 R /Count {times} >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] >>",
        ],
    )
    (holder,) = numbered(out, [(4, packed([(5, f"[{refs(3, times)}]")], level=9))])
    start = len(out)
    rows = FREE + used(catalog) + used(root) + used(page) + used(holder)
    rows += member(4, 0) + used(start) + FREE
    high = times + 6
    keys = f"<< /Type /XRef /Size {high + 1} /Index [0 7 {high} 1] /W [1 4 2] "
    numbered(out, [(6, flate(keys + "/Root 1 0 R /Filter /FlateDecode ", rows))])
    out += f"startxref\n{start}\n%%EOF\n".encode()
    return bytes(out)


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    return {
        "page-count/shared-nodes-free-high.pdf": shared_nodes(),
        "page-count/kid-repeated-4000-packed.pdf": repeated(4_000),
        "page-count/kid-repeated-1000000-packed.pdf": repeated(1_000_000),
        "page-count/page-twice.pdf": write(
            [
                CATALOG,
                "<< /Type /Pages /Kids [3 0 R 3 0 R] /Count 2 >>",
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] >>",
            ]
        ),
    }
