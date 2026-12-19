"""ICC profiles (ICC.1:2001-04) and Exif data of corpus images."""

import struct
from collections.abc import Sequence

D50 = (0.9642, 1.0, 0.8249)


def fixed(*values: float) -> bytes:
    """Return `values` as s15Fixed16Number (5.3.5)."""
    return struct.pack(f">{len(values)}i", *(round(v * 65536) for v in values))


def xyz(*values: float) -> bytes:
    """Return an XYZType tag (6.5.26)."""
    return b"XYZ \0\0\0\0" + fixed(*values)


def curve(gamma: float) -> bytes:
    """Return a curveType tag of one gamma, padded to 16 bytes (6.5.3)."""
    return struct.pack(">4s4xIH2x", b"curv", 1, round(gamma * 256))


def profile(space: bytes, tags: Sequence[tuple[bytes, bytes]], date: bytes) -> bytes:
    """Return a v2.1 display profile of colour `space`, `tags` and 12-byte `date`.

    Each tag starts on a multiple of 4 bytes (6.1, 6.4).
    """
    start = 128 + 4 + 12 * len(tags)
    table, data = b"", b""
    for signature, tag in tags:
        table += struct.pack(">4sII", signature, start + len(data), len(tag))
        data += tag + bytes(-len(tag) % 4)
    # Size, version, class, colour space, connection space, date, D50.
    header = struct.pack(
        ">I4xI4s4s4s12s4s24x4x",
        start + len(data),
        0x02100000,
        b"mntr",
        space,
        b"XYZ ",
        date,
        b"acsp",
    )
    header += fixed(*D50) + bytes(48)
    return header + struct.pack(">I", len(tags)) + table + data


def described(space: bytes, name: str, *tags: tuple[bytes, bytes]) -> bytes:
    """Return a profile of 2026-01-01: description `name`, copyright, D50, `tags`."""
    # textDescriptionType (6.5.17) with no Unicode or ScriptCode description.
    desc = struct.pack(">4s4xI", b"desc", len(name) + 1) + name.encode() + bytes(79)
    text = b"text\0\0\0\0No copyright, made for StarlightPDF tests\0"
    every = ((b"desc", desc), (b"cprt", text), (b"wtpt", xyz(*D50)), *tags)
    return profile(space, every, struct.pack(">6H", 2026, 1, 1, 0, 0, 0))


# sRGB primaries adapted to D50, gamma 2.2.
RGB_PROFILE = described(
    b"RGB ",
    "StarlightPDF test RGB",
    (b"rXYZ", xyz(0.4361, 0.2225, 0.0139)),
    (b"gXYZ", xyz(0.3851, 0.7169, 0.0971)),
    (b"bXYZ", xyz(0.1431, 0.0606, 0.7139)),
    (b"rTRC", curve(2.2)),
    (b"gTRC", curve(2.2)),
    (b"bTRC", curve(2.2)),
)
GREY_PROFILE = described(b"GRAY", "StarlightPDF test grey", (b"kTRC", curve(1.8)))


def exif(orientation: int, order: bytes = b"MM", magic: int = 42) -> bytes:
    """Return Exif data in TIFF byte `order` (Exif 2.32, 4.5.2; TIFF 6.0, 2).

    Its one IFD holds Make "Test", `orientation` and XResolution 72.
    """
    o = ">" if order == b"MM" else "<"
    ifd = (
        struct.pack(o + "H", 3)
        + struct.pack(o + "HHII", 0x010F, 2, 5, 50)
        + struct.pack(o + "HHIH2x", 0x0112, 3, 1, orientation)
        + struct.pack(o + "HHII", 0x011A, 5, 1, 56)
        + struct.pack(o + "I", 0)
    )
    values = struct.pack(o + "6sII", b"Test", 72, 1)
    return order + struct.pack(o + "HI", magic, 8) + ifd + values
