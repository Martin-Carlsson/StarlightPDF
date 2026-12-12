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


def entries(eol: bytes) -> bytes:
    """Return a file of entries ended by `eol`, 5 free but in the body (7.5.4)."""
    trailer = "<< /Size {size} /Root 1 0 R >>"
    out = document(
        [*TREE, "42", "(stale)"], header=b"%PDF-1.7\n", eol=eol, trailer=trailer
    )
    offset = out.index(b"\n5 0 obj") + 1
    return out.replace(f"{offset:010d} 00000 n".encode(), b"0000000000 00001 f", 1)


def overlap() -> bytes:
    """Return a file whose table lists object 5 twice, the first rightly (7.5.4)."""
    out = bytearray(b"%PDF-1.7\n")
    offsets = objects(out, [*TREE, "42", "(first)"])
    second = len(out)
    out += b"5 0 obj\n(second)\nendobj\n"
    start = len(out)
    rows = "".join(f"{offset:010d} 00000 n \n" for offset in offsets)
    out += (
        f"xref\n0 6\n0000000000 65535 f \n{rows}5 1\n{second:010d} 00000 n \n".encode()
    )
    out += f"trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n".encode()
    return bytes(out)


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    return {
        "header/space-before-eol.pdf": header(b"%PDF-1.4 \n"),
        "header/tab-before-eol.pdf": header(b"%PDF-1.7\t\r\n"),
        "objects/xref-entries-19-bytes.pdf": entries(b"\n"),
        "objects/xref-entries-21-bytes.pdf": entries(b" \r\n"),
        "objects/xref-subsections-overlap.pdf": overlap(),
        "streams/length-in-object-stream.pdf": length_packed(),
    }
