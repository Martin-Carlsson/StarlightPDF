"""Corpus files of syntax a reader accepts (ISO 32000-2:2020, 7.3, 7.5)."""

from pdf import BINARY, document, objects
from xref import FREE, TREE, used

DATA = b"0 0 m 100 100 l S"
END = b"\nendstream\nendobj\n"


def packed(member: int, index: int) -> bytes:
    """Return a /W [1 4 2] row of object stream `member`'s member at `index`."""
    return b"\2" + member.to_bytes(4, "big") + index.to_bytes(2, "big")


def length_packed() -> bytes:
    """Return a file whose stream 4's Length is in object stream 6 (7.5.7)."""
    out = bytearray(b"%PDF-2.0\n" + BINARY)
    offsets = objects(out, TREE)
    stream = len(out)
    out += b"4 0 obj\n<< /Length 5 0 R >>\nstream\n" + DATA + b"\nendstream\nendobj\n"
    pairs = "5 0 "
    container = len(out)
    member = f"{pairs}{len(DATA)}".encode()
    keys = f"<< /Type /ObjStm /N 1 /First {len(pairs)} /Length {len(member)} >>"
    out += b"6 0 obj\n" + keys.encode() + b"\nstream\n" + member + END
    start = len(out)
    rows = FREE + b"".join(map(used, offsets)) + used(stream) + packed(6, 0)
    rows += used(container) + used(start)
    keys = f"<< /Type /XRef /Size 8 /W [1 4 2] /Root 1 0 R /Length {len(rows)} >>"
    out += b"7 0 obj\n" + keys.encode() + b"\nstream\n" + rows + END
    out += f"startxref\n{start}\n%%EOF\n".encode()
    return bytes(out)


def header(start: bytes) -> bytes:
    """Return a one-page file whose header is `start` (7.5.2)."""
    trailer = "<< /Size {size} /Root 1 0 R >>"
    return document(TREE, header=start, eol=b" \n", trailer=trailer)


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    return {
        "header/space-before-eol.pdf": header(b"%PDF-1.4 \n"),
        "header/tab-before-eol.pdf": header(b"%PDF-1.7\t\r\n"),
        "streams/length-in-object-stream.pdf": length_packed(),
    }
