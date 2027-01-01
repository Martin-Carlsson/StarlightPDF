"""Corpus files of images in a coding not read: render/image-{unread,refused}*.pdf.

Each codestream is whole and valid, of one flat colour that is not the page's white.
"""

import struct

from content import page, segment
from images import MQ, box
from jpeg import EOI, GREY, SOI, coded, frame, quantisation
from jpegscans import Scan, Table
from pdf import stream

# A red square top left, the image over the right half, then a blue I bottom left.
PATH = b"1 0 0 rg 0 50 50 50 re f q 50 0 0 100 50 0 cm "
TEXT = b" Q 0 0 1 rg BT /F 60 Tf 10 5 Td (I) Tj ET"
FONT = "/Font << /F << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> "

IMAGE = "<< /Type /XObject /Subtype /Image "
SAMPLES = "/Width 2 /Height 2 /BitsPerComponent 8 "
GREEN = b"\0\xff\0" * 4
# No filter of ISO 32000-2:2020, Table 6.
UNKNOWN = "/Filter /NoSuchDecode "


def drawing(*images: bytes) -> bytes:
    """Return a page of a path, the first of `images`, objects 5 on, and text."""
    resources = f"{FONT}/XObject << /Im 5 0 R >> "
    return page(PATH + b"/Im Do" + TEXT, resources=resources, more=images)


def coding(name: str, more: str, data: bytes) -> bytes:
    """Return the page of an 8 x 8 image of filter `name` and entries `more`."""
    size = "/Width 8 /Height 8 "
    return drawing(stream(f"{IMAGE}{size}{more}/Filter /{name} ", data))


def packed(*codes: str) -> bytes:
    """Return the bits of `codes`, zeros up to a whole byte."""
    bits = "".join(codes).replace(" ", "")
    size = -(-len(bits) // 8)
    return int(bits.ljust(size * 8, "0"), 2).to_bytes(size, "big")


# A black symbol refined from a black one of a pixel: any context is a fresh one
# (ITU-T T.88, 6.3.5).
REFINER = MQ()
REFINER.encode(0, 1, 0)
REFINED = REFINER.flush() + b"\xff\xac"


def part(number: int, kind: int, referred: bytes, data: bytes) -> bytes:
    """Return segment `number` of page 1, type `kind`, `referred` to (T.88, 7.2)."""
    head = struct.pack(">IBB", number, kind, len(referred) << 5 | 1) + referred
    return head + struct.pack(">BI", 1, len(data)) + data


def jbig2(flags: int, *parts: bytes) -> bytes:
    """Return the page of a JBIG2 image: a black page of more `flags`, then `parts`."""
    # Resolution unknown, default pixel 1, no stripes (T.88, 7.4.8).
    information = struct.pack(">IIIIBH", 8, 8, 0, 0, 4 | flags, 0)
    data = part(0, 48, b"", information) + b"".join(parts)
    return coding("JBIG2Decode", "/ColorSpace /DeviceGray /BitsPerComponent 1 ", data)


def region(flags: int) -> bytes:
    """Return the place of a region over the page, with `flags` (T.88, 7.4.1)."""
    return struct.pack(">IIIIB", 8, 8, 0, 0, flags)


def symbols() -> bytes:
    """Return a Huffman-coded dictionary of a black pixel (T.88, 7.4.2, 6.5)."""
    # Height 1 (Table B.4), width 1, OOB (B.2), a bitmap not compressed (B.1); its
    # row; then none kept out, one exported (B.1).
    body = packed("0", "10", "111111", "0 0000") + b"\x80"
    body += packed("0 0000", "0 0001")
    return struct.pack(">HII", 1, 1, 1) + body


def aggregate() -> bytes:
    """Return a dictionary of one symbol refined from another's (T.88, 6.5.8.2)."""
    size = f"{len(REFINED):04b}"
    # Height 1, width 1, one instance: symbol 0, not moved (B.15), its bytes (B.1).
    body = packed("0", "10", "0 0001", "0", "0", "0", f"0 {size}") + REFINED
    # OOB; then the symbol referred to kept out, the new one exported.
    body += packed("111111", "0 0001", "0 0001")
    # SDHUFF, SDREFAGG, SDRTEMPLATE 1.
    return struct.pack(">HII", 0x1003, 1, 1) + body


def instance(*refinement: str, data: bytes = b"", flags: int = 0) -> bytes:
    """Return a Huffman-coded region of symbol 0 top left (T.88, 7.4.3, 6.4.5).

    `refinement` is the instance's, its bitmap `data`; `flags` adds to SBHUFF.
    """
    # REFCORNER TOPLEFT; all tables the standard's first; one instance; the codes of
    # the symbols' code lengths, then that of the one symbol, 1 bit.
    body = region(0) + struct.pack(">HHI", 0x11 | flags, 0, 1)
    body += packed("0000 0001", "0000" * 33, "0")
    # Strip -1, then 1 on (B.11); S 0 (B.6); symbol 0; then OOB (B.8).
    first = ("0", "0", "00 0000000", "0", *refinement)
    if not refinement:
        return body + packed(*first, "01")
    return body + packed(*first) + data + packed("01")


def refinement() -> bytes:
    """Return a region whose instance is refined, its size and place kept (6.4.11)."""
    # R 1, four times 0 (B.14), its bytes (B.1); SBREFINE, SBRTEMPLATE 1.
    size = f"0 {len(REFINED):04b}"
    return instance("1", "0000", size, data=REFINED, flags=0x8002)


def coloured() -> bytes:
    """Return a black generic region, MMR-coded (T.88, 7.4.6), marked coloured."""
    # Horizontal: 0 white, 8 black; then 7 rows alike, V0 twice each (ITU-T T.6).
    rows = packed("001 00110101 000101", "11" * 7)
    # COLEXTFLAG, which REPLACE must go with (7.4.1.5).
    return region(8 | 4) + b"\x01" + rows


# One code, bit 0: no difference, or the end of the band (ITU-T T.81, B.2.4.2).
ZERO: Table = (0x00, (1,), "00")
END: Table = (0x10, (1,), "00")
ONES = quantisation(0, (1,) * 64)


def jpeg(*frames: bytes) -> bytes:
    """Return the page of a JPEG image of `frames`, every sample half (T.81, B.2)."""
    more = "/ColorSpace /DeviceGray /BitsPerComponent 8 "
    return coding("DCTDecode", more, SOI + b"".join(frames) + EOI)


def grey(marker: int, scan: bytes, precision: int = 8) -> bytes:
    """Return an 8 x 8 grey frame of `marker` and `scan` (T.81, B.2.2)."""
    return frame(GREY, marker=marker, precision=precision, height=8, width=8) + scan


def scanned(tables: tuple[Table, ...], start: int, end: int, data: bytes) -> bytes:
    """Return a scan of coefficients `start` to `end` (T.81, B.2.3)."""
    return coded((Scan(tables, ((1, 0x00),), start, end, 0, data),))


def jpx() -> bytes:
    """Return the page of a JPH image, of a CAP marker (ISO/IEC 15444-1, A.5.2).

    One tile, no levels, an empty packet, so every sample half (B.10.3, G.1.2).
    """
    # Rsiz: the capabilities are in CAP; 8 x 8, one tile, a component of 8 bits.
    code = b"\xff\x4f" + segment(
        0x51, struct.pack(">H8IH3B", 0x4000, 8, 8, 0, 0, 8, 8, 0, 0, 1, 7, 1, 1)
    )
    # Part 15, every code-block high-throughput, reversible (ISO/IEC 15444-15, A.3).
    code += segment(0x50, struct.pack(">IH", 1 << 17, 0))
    # One layer, no levels, code-blocks of 64 x 64, high-throughput, 5-3 reversible.
    code += segment(0x52, struct.pack(">BBHBBBBBB", 0, 0, 1, 0, 0, 4, 4, 0x40, 1))
    code += segment(0x5C, bytes([0x20, 8 << 3]))
    code += segment(0x90, struct.pack(">HIBB", 0, 15, 0, 1)) + b"\xff\x93\x00\xff\xd9"
    header = box(b"ihdr", struct.pack(">IIHBBBB", 8, 8, 1, 7, 7, 0, 0))
    header += box(b"colr", struct.pack(">BBBI", 1, 0, 0, 17))
    data = box(b"jP  ", b"\r\n\x87\n") + box(b"ftyp", b"jph \0\0\0\0jph ")
    return coding("JPXDecode", "", data + box(b"jp2h", header) + box(b"jp2c", code))


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    rgb = f"{IMAGE}{SAMPLES}/ColorSpace /DeviceRGB "
    opaque = f"{IMAGE}{SAMPLES}/ColorSpace /DeviceGray {UNKNOWN}"
    # A sample of 0 paints (ISO 32000-2:2020, 8.9.6.2).
    stencil = f"{IMAGE}/Width 2 /Height 2 /ImageMask true {UNKNOWN}"
    inline = b"BI /W 2 /H 2 /BPC 8 /CS /G /F /NoSuchDecode /L 4 ID @@@@ EI"
    sequential = scanned((ZERO, END), 0, 63, b"\x3f")
    out = {
        "image-unread": drawing(stream(rgb + UNKNOWN, GREEN)),
        "image-unread-inline": page(PATH + inline + TEXT, resources=FONT),
        "image-unread-soft-mask": drawing(
            stream(f"{rgb}/SMask 6 0 R ", GREEN), stream(opaque, b"\xff" * 4)
        ),
        "image-unread-stencil-mask": drawing(
            stream(f"{rgb}/Mask 6 0 R ", GREEN), stream(stencil, bytes(2))
        ),
        "image-refused-jbig2-refinement": jbig2(
            0, part(1, 0, b"", symbols()), part(2, 6, b"\x01", refinement())
        ),
        "image-refused-jbig2-aggregate": jbig2(
            0,
            part(1, 0, b"", symbols()),
            part(2, 0, b"\x01", aggregate()),
            part(3, 6, b"\x02", instance()),
        ),
        # Combination operator overridden, coloured segments (T.88, 7.4.8.5).
        "image-refused-jbig2-colour": jbig2(0xC0, part(1, 38, b"", coloured())),
        # The first decisions of bits all 0: no difference, end of block (D.2).
        "image-refused-jpeg-arithmetic": jpeg(
            ONES, grey(0xC9, scanned((), 0, 63, bytes(2)))
        ),
        # Predictor 1, 64 differences of 0 (H.1.2).
        "image-refused-jpeg-lossless": jpeg(
            grey(0xC3, scanned((ZERO,), 1, 0, bytes(8)))
        ),
        "image-refused-jpeg-12-bit": jpeg(ONES, grey(0xC1, sequential, 12)),
        # DHP; a progressive frame of DC alone; a differential one adding 0 (B.3, J).
        "image-refused-jpeg-hierarchical": jpeg(
            grey(0xDE, b""),
            ONES,
            grey(0xC2, scanned((ZERO,), 0, 0, b"\x7f")),
            grey(0xC5, sequential),
        ),
        "image-refused-jpx-cap": jpx(),
    }
    return {f"render/{name}.pdf": data for name, data in out.items()}
