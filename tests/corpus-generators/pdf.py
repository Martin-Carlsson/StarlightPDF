"""Writes PDF files: numbered objects, a cross-reference table and a trailer."""

import zlib
from collections.abc import Iterable, Sequence

BINARY = b"%\xe2\xe3\xcf\xd3\n"
V17 = b"%PDF-1.7\n"
V20 = b"%PDF-2.0\n" + BINARY
TRAILER = "<< /Size {size} /Root 1 0 R >>"


def stream(start: str, data: bytes) -> bytes:
    """Return a stream object: its dictionary as `start`, up to /Length, then `data`."""
    return f"{start}/Length {len(data)} >>\nstream\n".encode() + data + b"\nendstream"


def flate(start: str, data: bytes) -> bytes:
    """Return a stream object of `data` compressed as zlib's best."""
    return stream(start, zlib.compress(data, 9))


def packed(
    members: Sequence[tuple[int, str]], separator: str = "", level: int | None = None
) -> bytes:
    """Return an object stream of `members`, each followed by `separator` (7.5.7).

    Flate at `level`, if any.
    """
    pairs, body = "", ""
    for number, text in members:
        pairs += f"{number} {len(body)} "
        body += text + separator
    keys = f"<< /Type /ObjStm /N {len(members)} /First {len(pairs)} "
    data = (pairs + body).encode()
    if level is None:
        return stream(keys, data)
    return stream(keys + "/Filter /FlateDecode ", zlib.compress(data, level))


def numbered(out: bytearray, bodies: Iterable[tuple[int, str | bytes]]) -> list[int]:
    """Append each object, a number and its body, to `out`; return their offsets."""
    offsets = []
    for number, body in bodies:
        offsets.append(len(out))
        text = body.encode() if isinstance(body, str) else body
        out += f"{number} 0 obj\n".encode() + text + b"\nendobj\n"
    return offsets


def objects(out: bytearray, bodies: Sequence[str | bytes]) -> list[int]:
    """Append objects 1 on, each a body, to `out`; return their offsets."""
    return numbered(out, enumerate(bodies, 1))


def table(out: bytearray, offsets: Sequence[int], *, eol: bytes, trailer: str) -> bytes:
    """Return `out`, a table of objects 1 on at `offsets` and `trailer`."""
    start = len(out)
    out += f"xref\n0 {len(offsets) + 1}\n0000000000 65535 f".encode() + eol
    for offset in offsets:
        out += f"{offset:010d} 00000 n".encode() + eol
    out += f"trailer\n{trailer.format(size=len(offsets) + 1)}\nstartxref\n".encode()
    out += f"{start}\n%%EOF\n".encode()
    return bytes(out)


def document(
    bodies: Sequence[str | bytes],
    *,
    header: bytes,
    eol: bytes,
    trailer: str,
) -> bytes:
    """Return a PDF file of objects 1 on, each a body; `trailer` formats with `size`."""
    out = bytearray(header)
    return table(out, objects(out, bodies), eol=eol, trailer=trailer)


def write(bodies: Sequence[str | bytes], trailer: str = TRAILER) -> bytes:
    """Return a PDF 2.0 file of objects 1 on, each a body, with `trailer`."""
    return document(bodies, header=V20, eol=b" \n", trailer=trailer)
