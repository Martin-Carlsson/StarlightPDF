"""Corpus files of object and cross-reference syntax a reader accepts (ISO 32000-2:2020, 7.3, 7.5)."""

from pdf import BINARY, objects
from xref import FREE, TREE, used

DATA = b"0 0 m 100 100 l S"


def packed(member: int, index: int) -> bytes:
    """Return a /W [1 4 2] row of object stream `member`'s member at `index`."""
    return b"\2" + member.to_bytes(4, "big") + index.to_bytes(2, "big")


def length_packed() -> bytes:
    """Return a file whose stream 4's Length is object 5, a member of object stream 6 (7.5.7)."""
    out = bytearray(b"%PDF-2.0\n" + BINARY)
    offsets = objects(out, TREE)
    stream = len(out)
    out += b"4 0 obj\n<< /Length 5 0 R >>\nstream\n" + DATA + b"\nendstream\nendobj\n"
    pairs = "5 0 "
    container = len(out)
    member = f"{pairs}{len(DATA)}".encode()
    keys = f"<< /Type /ObjStm /N 1 /First {len(pairs)} /Length {len(member)} >>"
    out += b"6 0 obj\n" + keys.encode() + b"\nstream\n" + member + b"\nendstream\nendobj\n"
    start = len(out)
    rows = FREE + b"".join(map(used, offsets)) + used(stream) + packed(6, 0)
    rows += used(container) + used(start)
    keys = f"<< /Type /XRef /Size 8 /W [1 4 2] /Root 1 0 R /Length {len(rows)} >>"
    out += b"7 0 obj\n" + keys.encode() + b"\nstream\n" + rows + b"\nendstream\nendobj\n"
    out += f"startxref\n{start}\n%%EOF\n".encode()
    return bytes(out)


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    return {"streams/length-in-object-stream.pdf": length_packed()}
