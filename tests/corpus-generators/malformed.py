"""Corpus files whose object 4 is malformed (7.3.7, 7.3.10), and one past 2^32 - 1."""

from pdf import BINARY, document, objects, stream
from xref import FREE, TREE, used

BODY = "<< 42 0 /Answer >>"
TRAILER = "<< /Size {size} /Root 1 0 R >>"


def member() -> bytes:
    """Return a file whose object 4 is the member of object stream 5 (7.5.7)."""
    pairs = "4 0 "
    out = bytearray(b"%PDF-2.0\n" + BINARY)
    offsets = objects(out, TREE)
    container = len(out)
    keys = f"<< /Type /ObjStm /N 1 /First {len(pairs)} "
    out += b"5 0 obj\n" + stream(keys, (pairs + BODY).encode()) + b"\nendobj\n"
    start = len(out)
    rows = FREE + b"".join(map(used, offsets)) + b"\2\0\0\0\5\0\0"
    rows += used(container) + used(start)
    keys = "<< /Type /XRef /Size 7 /W [1 4 2] /Root 1 0 R "
    out += b"6 0 obj\n" + stream(keys, rows) + b"\nendobj\n"
    out += f"startxref\n{start}\n%%EOF\n".encode()
    return bytes(out)


def rebuilt() -> bytes:
    """Return a file with offsets counted from its header, after other bytes (7.5.2)."""
    bodies = [*TREE, BODY]
    body = document(bodies, header=b"%PDF-1.7\n", eol=b" \n", trailer=TRAILER)
    return b"Content-Type: application/pdf\r\n\r\n" + body


def header() -> bytes:
    """Return a file whose object 4 has a stray `)` for its generation (7.3.10)."""
    bodies = [*TREE, "<< /Answer 42 >>"]
    body = document(bodies, header=b"%PDF-1.7\n", eol=b" \n", trailer=TRAILER)
    return body.replace(b"\n4 0 obj", b"\n4 ) obj", 1)


def huge() -> bytes:
    """Return a file with a one-entry subsection numbered past 2^32 - 1 (7.5.4)."""
    body = document(TREE, header=b"%PDF-1.7\n", eol=b" \n", trailer=TRAILER)
    extra = b"4294967296 1\n0000000000 00000 f \ntrailer\n"
    return body.replace(b"trailer\n", extra, 1)


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    return {
        "objects/header-malformed.pdf": header(),
        "objects/object-stream-member-malformed.pdf": member(),
        "page-count/xref-subsection-past-u32.pdf": huge(),
        "repair/rebuilt-malformed.pdf": rebuilt(),
    }
