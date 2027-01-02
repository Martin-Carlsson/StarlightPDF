"""Corpus files of JPEG images: images/*.jpg (ITU-T T.81)."""

import struct
from itertools import chain

import jpegscans
from content import segment
from jpegscans import Scan, Table
from metadata import GREY_PROFILE, RGB_PROFILE, exif

SOI, EOI = b"\xff\xd8", b"\xff\xd9"


def jfif(unit: int, x: int, y: int) -> bytes:
    """Return version 1.01, density `x` by `y` a `unit`, no thumbnail (JFIF 1.02)."""
    return segment(0xE0, b"JFIF\0" + struct.pack(">BBBHHBB", 1, 1, unit, x, y, 0, 0))


# Aspect ratio 1:1.
JFIF = jfif(0, 1, 1)
# Version 100, no flags, no colour transform: CMYK as is.
ADOBE = segment(0xEE, b"Adobe" + struct.pack(">HHHB", 100, 0, 0, 0))

# Quantisation tables in rows (K.1, Tables K.1 and K.2).
LUMA = (
    *(16, 11, 10, 16, 24, 40, 51, 61),
    *(12, 12, 14, 19, 26, 58, 60, 55),
    *(14, 13, 16, 24, 40, 57, 69, 56),
    *(14, 17, 22, 29, 51, 87, 80, 62),
    *(18, 22, 37, 56, 68, 109, 103, 77),
    *(24, 35, 55, 64, 81, 104, 113, 92),
    *(49, 64, 78, 87, 103, 121, 120, 101),
    *(72, 92, 95, 98, 112, 100, 103, 99),
)
CHROMA = (
    *(17, 18, 24, 47, 99, 99, 99, 99),
    *(18, 21, 26, 66, 99, 99, 99, 99),
    *(24, 26, 56, 99, 99, 99, 99, 99),
    *(47, 66, 99, 99, 99, 99, 99, 99),
    *(99,) * 32,
)


def zigzag(index: int) -> tuple[int, int]:
    """Return the sort key of row-major `index` in zig-zag order (A.3.6, Figure A.6)."""
    row, column = divmod(index, 8)
    return row + column, row if (row + column) % 2 else column


def quantisation(destination: int, table: tuple[int, ...]) -> bytes:
    """Return a DQT segment of 8-bit `table` (B.2.4.1)."""
    ordered = bytes(table[i] for i in sorted(range(64), key=zigzag))
    return segment(0xDB, bytes([destination]) + ordered)


def quality90(table: tuple[int, ...]) -> tuple[int, ...]:
    """Return `table` scaled to 20%, as libjpeg does for quality 90."""
    return tuple((v * 20 + 50) // 100 for v in table)


# Run/size symbols of AC codes: end of band, 16 zeros, and runs 0-15 of sizes 1-10.
AC = sorted(
    {0x00, 0xF0} | {run << 4 | size for run in range(16) for size in range(1, 11)}
)


def standard(kind: int, counts: tuple[int, ...], symbols: str) -> Table:
    """Return AC table `kind`: `symbols` up to 15 bits, any other of 16 (K.3.2)."""
    short = bytes.fromhex(symbols)
    rest = [s for s in AC if s not in short]
    return kind, (*counts, len(rest)), f"{symbols} {bytes(rest).hex(' ')}"


# Huffman tables (K.3, Tables K.3 to K.6).
DC_LUMA: Table = (0x00, (0, 1, 5, 1, 1, 1, 1, 1, 1), bytes(range(12)).hex(" "))
DC_CHROMA: Table = (0x01, (0, 3, 1, 1, 1, 1, 1, 1, 1, 1, 1), bytes(range(12)).hex(" "))
AC_LUMA = standard(
    0x10,
    (0, 2, 1, 3, 3, 2, 4, 3, 5, 5, 4, 4, 0, 0, 1),
    "01 02 03 00 04 11 05 12 21 31 41 06 13 51 61 07 22 71 14 32 81 91 a1 "
    "08 23 42 b1 c1 15 52 d1 f0 24 33 62 72 82",
)
AC_CHROMA = standard(
    0x11,
    (0, 2, 1, 2, 4, 4, 3, 4, 7, 5, 4, 4, 0, 1, 2),
    "00 01 02 03 11 04 05 21 31 06 12 41 51 07 61 71 13 22 32 81 08 14 42 91 "
    "a1 b1 c1 09 23 33 52 f0 15 62 72 d1 0a 16 24 34 e1 25 f1",
)

# Components: identifier, sampling factors, quantisation table (B.2.2).
GREY = ((1, 0x11, 0),)
YCBCR = ((1, 0x22, 0), (2, 0x11, 1), (3, 0x11, 1))
CMYK = tuple((c, 0x11, 0) for c in range(1, 5))


def frame(
    components: tuple[tuple[int, int, int], ...],
    *,
    marker: int = 0xC0,
    precision: int = 8,
    height: int = 9,
    width: int = 13,
) -> bytes:
    """Return a frame header (B.2.2)."""
    fields = struct.pack(">BHHB", precision, height, width, len(components))
    return segment(marker, fields + bytes(chain(*components)))


def huffman(table: Table) -> bytes:
    """Return a DHT segment of one table (B.2.4.2)."""
    kind, counts, symbols = table
    return segment(
        0xC4, bytes([kind, *counts]).ljust(17, b"\0") + bytes.fromhex(symbols)
    )


def coded(scans: tuple[Scan, ...]) -> bytes:
    """Return each scan after its code tables (B.2.3)."""
    return b"".join(
        b"".join(huffman(t) for t in s.tables)
        + segment(
            0xDA,
            bytes([len(s.components), *chain(*s.components)])
            + bytes([s.start, s.end, s.approximation]),
        )
        + s.data
        for s in scans
    )


def image(app: bytes, tables: tuple[bytes, ...], header: bytes, scans: bytes) -> bytes:
    """Return SOI, segments `app`, DQT `tables`, frame `header`, `scans`, EOI."""
    return SOI + app + b"".join(tables) + header + scans + EOI


Q_LUMA = quantisation(0, quality90(LUMA))
Q_CHROMA = quantisation(1, quality90(CHROMA))
# The CMYK files' one table.
Q_HALF = quantisation(0, tuple(v // 2 for v in LUMA))


def grey(app: bytes, data: bytes) -> bytes:
    """Return a 13 by 9 grey baseline image of `app` segments and scan `data`."""
    scan = Scan((DC_LUMA, AC_LUMA), ((1, 0x00),), 0, 63, 0, data)
    return image(app, (Q_LUMA,), frame(GREY), coded((scan,)))


def colour(app: bytes, data: bytes, *, height: int = 9, width: int = 13) -> bytes:
    """Return a YCbCr baseline image of `app` segments and scan `data`."""
    tables = (DC_LUMA, AC_LUMA, DC_CHROMA, AC_CHROMA)
    scan = Scan(tables, ((1, 0x00), (2, 0x11), (3, 0x11)), 0, 63, 0, data)
    header = frame(YCBCR, height=height, width=width)
    return image(app, (Q_LUMA, Q_CHROMA), header, coded((scan,)))


def icc(sequence: int, count: int, data: bytes) -> bytes:
    """Return an APP2 segment of ICC profile part `sequence` of `count` (ICC.1, B.4)."""
    return segment(0xE2, b"ICC_PROFILE\0" + bytes([sequence, count]) + data)


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    baseline = grey(JFIF, jpegscans.BASELINE_GREY)
    rgb = colour(JFIF, jpegscans.BASELINE_RGB)
    sof0 = frame(GREY)
    split = len(RGB_PROFILE) // 2
    head, tail = RGB_PROFILE[:split], RGB_PROFILE[split:]
    large = struct.pack(">I", 6000) + RGB_PROFILE[4:] + bytes(6000 - len(RGB_PROFILE))
    out = {
        "baseline-grey": baseline,
        "baseline-rgb": rgb,
        "baseline-cmyk": image(
            ADOBE,
            (Q_HALF,),
            frame(CMYK),
            coded(jpegscans.BASELINE_CMYK),
        ),
        "progressive-grey": image(
            JFIF, (Q_LUMA,), frame(GREY, marker=0xC2), coded(jpegscans.PROGRESSIVE_GREY)
        ),
        "progressive-rgb": image(
            JFIF,
            (Q_LUMA, Q_CHROMA),
            frame(YCBCR, marker=0xC2),
            coded(jpegscans.PROGRESSIVE_RGB),
        ),
        "progressive-cmyk": image(
            ADOBE,
            (Q_HALF,),
            frame(CMYK, marker=0xC2),
            coded(jpegscans.PROGRESSIVE_CMYK),
        ),
        # Unsupported: arithmetic coding, 12-bit samples.
        "arithmetic": baseline.replace(sof0, frame(GREY, marker=0xC9)),
        "precision-12": baseline.replace(sof0, frame(GREY, marker=0xC1, precision=12)),
        # Malformed.
        "not-soi": b"\xff\x00" + baseline[2:],
        "soi-twice": SOI + baseline,
        # Their 00 02 and 12 as found.
        "eoi-before-frame": SOI + EOI + b"\x00\x02" + baseline[2:],
        "junk-between-segments": baseline.replace(JFIF, JFIF + b"\x12"),
        "two-frames": baseline.replace(sof0, sof0 * 2),
        # Nf 1, then a second component's fields.
        "frame-length": baseline.replace(
            sof0, segment(0xC0, sof0[4:] + b"\x02\x11\x00")
        ),
        "width-zero": baseline.replace(sof0, frame(GREY, width=0)),
        # The scan header, cut in its length; 01 as found.
        "cut-in-length": baseline[: baseline.index(b"\xff\xda") + 2] + b"\x01",
        # Cut in the frame header.
        "damaged": rgb[:165],
        # Valid: a fill byte, TEM and a 6000-byte APP15 before a marker.
        "fill-bytes": baseline.replace(JFIF, JFIF + b"\xff"),
        "tem": baseline.replace(JFIF, b"\xff\x01" + JFIF),
        "large-segment": baseline.replace(JFIF, JFIF + segment(0xEF, bytes(6000))),
        "icc-rgb": colour(JFIF + icc(1, 1, RGB_PROFILE), jpegscans.ICC_RGB),
        "icc-grey": grey(JFIF + icc(1, 1, GREY_PROFILE), jpegscans.ICC_GREY),
        "icc-large": colour(JFIF + icc(1, 1, large), jpegscans.BASELINE_RGB),
        "icc-two-segments": colour(
            JFIF + icc(1, 2, head) + icc(2, 2, tail), jpegscans.ICC_RGB
        ),
        "icc-count-mismatch": colour(
            JFIF + icc(1, 2, head) + icc(2, 3, tail), jpegscans.ICC_RGB
        ),
        "icc-segment-missing": colour(JFIF + icc(1, 2, head), jpegscans.ICC_RGB),
        "icc-duplicate": colour(JFIF + icc(1, 1, RGB_PROFILE) * 2, jpegscans.ICC_RGB),
        # An RGB profile on a grey image; a profile shorter than its header.
        "icc-mismatch": grey(JFIF + icc(1, 1, RGB_PROFILE), jpegscans.BASELINE_GREY),
        "icc-short": grey(JFIF + icc(1, 1, RGB_PROFILE[:50]), jpegscans.BASELINE_GREY),
        # 300 by 150 an inch; 100 by 50 a centimetre, turned by Exif; 0 an inch.
        "jfif-inch": grey(jfif(1, 300, 150), jpegscans.BASELINE_GREY),
        "jfif-centimetre": colour(
            jfif(2, 100, 50) + segment(0xE1, b"Exif\0\0" + exif(6)),
            jpegscans.ORIENTATION,
            height=4,
            width=6,
        ),
        "jfif-zero": grey(jfif(1, 0, 0), jpegscans.BASELINE_GREY),
        # TIFF's 42 as 43.
        "exif-magic": colour(
            JFIF + segment(0xE1, b"Exif\0\0" + exif(6, magic=43)),
            jpegscans.ORIENTATION,
            height=4,
            width=6,
        ),
    }
    # 3, 5 and 7 little-endian.
    for n in range(2, 10):
        app = JFIF + segment(
            0xE1, b"Exif\0\0" + exif(n, b"II" if n in {3, 5, 7} else b"MM")
        )
        out[f"orientation-{n}"] = colour(app, jpegscans.ORIENTATION, height=4, width=6)
    return {f"images/{name}.jpg": data for name, data in out.items()}
