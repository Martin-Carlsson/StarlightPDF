"""Corpus files whose object 4 is malformed (7.3.7, 7.3.10), and one past 2^32 - 1."""

from pdf import TRAILER, V20, document, numbered, objects, packed
from xref import FREE, TREE, ending, member, used

BODY = "<< 42 0 /Answer >>"
HTTP = b"Content-Type: application/pdf\r\n\r\n"


def contained() -> bytes:
    """Return a file whose object 4 is the member of object stream 5 (7.5.7)."""
    out = bytearray(V20)
    offsets = objects(out, TREE)
    (container,) = numbered(out, [(5, packed([(4, BODY)]))])
    rows = FREE + b"".join(map(used, offsets)) + member(5, 0) + used(container)
    return ending(out, rows)


def rebuilt() -> bytes:
    """Return a file with offsets counted from its header, after other bytes (7.5.2)."""
    bodies = [*TREE, BODY]
    body = document(bodies, header=b"%PDF-1.7\n", eol=b" \n", trailer=TRAILER)
    return HTTP + body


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
        "objects/object-stream-member-malformed.pdf": contained(),
        "page-count/xref-subsection-past-u32.pdf": huge(),
        "repair/rebuilt-malformed.pdf": rebuilt(),
    }
