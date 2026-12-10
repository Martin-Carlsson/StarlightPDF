"""Writes PDF files: numbered objects, a cross-reference table and a trailer."""

import zlib
from collections.abc import Sequence

BINARY = b"%\xe2\xe3\xcf\xd3\n"


def stream(start: str, data: bytes) -> bytes:
    """Return a stream object: its dictionary as `start`, up to /Length, then `data`."""
    return f"{start}/Length {len(data)} >>\nstream\n".encode() + data + b"\nendstream"


def flate(start: str, data: bytes) -> bytes:
    """Return a stream object of `data` compressed as zlib's best."""
    return stream(start, zlib.compress(data, 9))


def objects(out: bytearray, bodies: Sequence[str | bytes]) -> list[int]:
    """Append objects 1 on, each a body, to `out`; return their offsets."""
    offsets = []
    for number, body in enumerate(bodies, 1):
        offsets.append(len(out))
        text = body.encode() if isinstance(body, str) else body
        out += f"{number} 0 obj\n".encode() + text + b"\nendobj\n"
    return offsets


def document(
    bodies: Sequence[str | bytes],
    *,
    header: bytes,
    eol: bytes,
    trailer: str,
) -> bytes:
    """Return a PDF file of objects 1 on, each a body; `trailer` formats with `size`."""
    out = bytearray(header)
    offsets = objects(out, bodies)
    start = len(out)
    out += f"xref\n0 {len(bodies) + 1}\n0000000000 65535 f".encode() + eol
    for offset in offsets:
        out += f"{offset:010d} 00000 n".encode() + eol
    out += f"trailer\n{trailer.format(size=len(bodies) + 1)}\nstartxref\n".encode()
    out += f"{start}\n%%EOF\n".encode()
    return bytes(out)
