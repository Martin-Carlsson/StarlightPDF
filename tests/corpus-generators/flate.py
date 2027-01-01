"""Corpus files of Flate data cut short, lacking its checksum or damaged (7.4.4)."""

import zlib
from collections.abc import Sequence

from pdf import BINARY, document, objects, stream
from xref import TREE

HEADER = b"x\x01"
# Kids of parent_loop's node: each level of a walk up its Parent loop reads them all.
LOOP_KIDS = 16_000
TEXT = b"FlateDecode data, cut short or not, in a clean one-page file.\n" * 4
# A PNG row: its type byte, then 4 one-byte samples (7.4.4.4, ISO/IEC 15948, 9).
PNG_COLUMNS = 4
# Rows 0 to 2 whole with types 2, 1 and 3; row 3 cut after 2 samples, type 4.
PNG_ROWS = [
    (2, [10, 20, 30, 40]),
    (1, [11, 22, 33, 44]),
    (3, [200, 100, 50, 25]),
    (4, [7, 250]),
]
# Per range of literal/length values, its first code and its bits (RFC 1951, 3.2.6).
FIXED = [(0, 143, 0x30, 8), (144, 255, 0x190, 9), (256, 279, 0, 7), (280, 287, 0xC0, 8)]
RGB = 3
# TIFF 2 (TIFF 6.0, 14): 2 RGB pixels of 8-bit components a row; row 2 cut after 4.
TIFF_COLUMNS = 2
TIFF_ROWS = [
    [10, 20, 30, 15, 35, 25],
    [200, 100, 0, 255, 90, 10],
    [1, 2, 3, 9],
]


class Bits:
    """Deflate data (RFC 1951, 3.1.1): fields from their low bit, codes from high."""

    def __init__(self) -> None:
        """Start empty."""
        self.bits: list[int] = []

    def field(self, value: int, count: int) -> None:
        """Append `count` bits of `value`, low bit first."""
        self.bits += [value >> i & 1 for i in range(count)]

    def code(self, value: int, count: int) -> None:
        """Append the Huffman code `value` of `count` bits, high bit first."""
        self.bits += [value >> i & 1 for i in reversed(range(count))]

    def literal(self, value: int) -> None:
        """Append a fixed code (RFC 1951, 3.2.6) of literal or length `value`."""
        for first, last, code, count in FIXED:
            if first <= value <= last:
                self.code(code + value - first, count)
                return
        raise ValueError(value)

    def data(self) -> bytes:
        """Return the bits, the last byte filled with zeros."""
        padded = self.bits + [0] * (-len(self.bits) % 8)
        return bytes(
            sum(bit << i for i, bit in enumerate(padded[at : at + 8]))
            for at in range(0, len(padded), 8)
        )


def fixed(literals: bytes) -> Bits:
    """Return a last fixed-code block's header (RFC 1951, 3.2.3) and `literals`."""
    out = Bits()
    out.field(1, 1)
    out.field(1, 2)
    for value in literals:
        out.literal(value)
    return out


def inflated(data: bytes) -> bytes:
    """Return what zlib yields of `data`, which may end early."""
    return zlib.decompressobj().decompress(data)


def in_block() -> tuple[bytes, bytes]:
    """Return zlib data ending inside a fixed block, and the bytes before the end.

    3 header bits and 8-bit codes: after 21 bytes, 20 codes and 5 bits of 'A',
    which, with zeros after, would be the code of '@'.
    """
    cut = HEADER + fixed(b"ABCDEFGHIJKLMNOPQRSTA").data()[:21]
    before = b"ABCDEFGHIJKLMNOPQRST"
    if inflated(cut) != before:
        raise ValueError(cut)
    return cut, before


def not_last() -> bytes:
    """Return zlib data of TEXT ending after its blocks, none marked last."""
    packer = zlib.compressobj(9)
    data = packer.compress(TEXT) + packer.flush(zlib.Z_SYNC_FLUSH)
    if data[2] & 1 or not data.endswith(b"\0\0\xff\xff") or inflated(data) != TEXT:
        raise ValueError(data)
    return data


def paeth(left: int, up: int, corner: int) -> int:
    """Return the Paeth predictor (ISO/IEC 15948, 9.4)."""
    guess = left + up - corner
    to_left, to_up, to_corner = (abs(guess - at) for at in (left, up, corner))
    if to_left <= to_up and to_left <= to_corner:
        return left
    return up if to_up <= to_corner else corner


def png() -> tuple[bytes, bytes]:
    """Return PNG_ROWS filtered (ISO/IEC 15948, 9.2), and their samples."""
    filtered = bytearray()
    prior = [0] * PNG_COLUMNS
    for kind, row in PNG_ROWS:
        filtered.append(kind)
        for i, sample in enumerate(row):
            left = row[i - 1] if i else 0
            corner = prior[i - 1] if i else 0
            guess = {
                1: left,
                2: prior[i],
                3: (left + prior[i]) // 2,
                4: paeth(left, prior[i], corner),
            }[kind]
            filtered.append((sample - guess) % 256)
        prior = row
    return bytes(filtered), bytes(sample for _, row in PNG_ROWS for sample in row)


def tiff() -> tuple[bytes, bytes]:
    """Return TIFF_ROWS differenced per component (TIFF 6.0, 14), and their samples."""
    differenced = bytearray()
    for row in TIFF_ROWS:
        differenced += bytes(
            (sample - (row[i - RGB] if i >= RGB else 0)) % 256
            for i, sample in enumerate(row)
        )
    return bytes(differenced), bytes(sample for row in TIFF_ROWS for sample in row)


def adler_wrong() -> bytes:
    """Return TEXT as zlib data, its Adler-32 (RFC 1950, 2.2) one more than right."""
    data = zlib.compress(TEXT, 9)
    adler = (int.from_bytes(data[-4:], "big") + 1).to_bytes(4, "big")
    return data[:-4] + adler


def cut_streams() -> list[tuple[bytes, str, bytes]]:
    """Return streams 3 to 9 of flate-cut.pdf: data, DecodeParms and decoded bytes."""
    whole = zlib.compress(TEXT, 9)
    cut, before = in_block()
    filtered, samples = png()
    differenced, pixels = tiff()
    return [
        (whole[:-4], "", TEXT),
        (whole[:-2], "", TEXT),
        (adler_wrong(), "", TEXT),
        (cut, "", before),
        (not_last(), "", TEXT),
        (zlib.compress(filtered, 9), f"/Predictor 12 /Columns {PNG_COLUMNS}", samples),
        (
            zlib.compress(differenced, 9),
            f"/Predictor 2 /Colors {RGB} /Columns {TIFF_COLUMNS}",
            pixels,
        ),
    ]


def page_file(streams: Sequence[bytes]) -> bytes:
    """Return a one-page file of objects 1 and 2, `streams` as 3 on, then the page."""
    catalog, _, page = TREE
    last = len(streams) + 3
    tree = f"<< /Type /Pages /Kids [{last} 0 R] /Count 1 >>"
    return version_17([catalog, tree, *streams, page])


def version_17(bodies: Sequence[str | bytes]) -> bytes:
    """Return a PDF 1.7 file of objects 1 on, each a body, with catalog 1."""
    return document(
        bodies,
        header=b"%PDF-1.7\n" + BINARY,
        eol=b" \n",
        trailer="<< /Size {size} /Root 1 0 R >>",
    )


def flate(data: bytes, parms: str = "") -> bytes:
    """Return a FlateDecode stream of stored `data`, under DecodeParms `parms`."""
    decode = f"/DecodeParms << {parms} >> " if parms else ""
    return stream(f"<< /Filter /FlateDecode {decode}", data)


def no_distance() -> bytes:
    """Return a last dynamic block (RFC 1951, 3.2.7) ending in an invalid distance code.

    Literal/length 257 is 0, 'a' 10, 256 11; the one distance code is 0. The data
    is 'a', length 257, then distance code 1.
    """
    out = Bits()
    # Last, dynamic; 258 literal/length codes, 1 distance code, 18 code length codes.
    for value, count in [(1, 1), (2, 2), (1, 5), (0, 5), (14, 4)]:
        out.field(value, count)
    # Code length codes, in their order: 0, 1, 2 and 18 of 2 bits, so 00, 01, 10, 11.
    for symbol in [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1]:
        out.field(2 if symbol in {0, 1, 2, 18} else 0, 3)
    # 97 zeros, 2 for 'a', 138 and 20 zeros, 2 for 256, 1 for 257 and distance 0.
    for code, extra in [
        (3, 86),
        (2, None),
        (3, 127),
        (3, 9),
        (2, None),
        (1, None),
        (1, None),
    ]:
        out.code(code, 2)
        if extra is not None:
            out.field(extra, 7)
    out.code(2, 2)
    out.code(0, 1)
    out.code(1, 1)
    data = HEADER + out.data()
    try:
        inflated(data)
    except zlib.error:
        return data
    raise ValueError(data)


def damaged() -> bytes:
    """Return streams 3 to 6, each ending right after its damage.

    3: a zlib header whose check (RFC 1950, 2.2) is wrong; 4: literal/length code
    286 (RFC 1951, 3.2.6); 5: distance 2 after 1 byte (RFC 1951, 3.2.3); 6: an
    invalid distance code (RFC 1951, 3.2.7).
    """
    invalid = fixed(b"ab")
    invalid.literal(286)
    far = fixed(b"a")
    far.literal(257)
    far.code(1, 5)
    header = b"x\x9d"
    if int.from_bytes(header, "big") % 31 == 0:
        raise ValueError(header)
    return page_file(
        [
            flate(header),
            flate(HEADER + invalid.data()),
            flate(HEADER + far.data()),
            flate(no_distance()),
        ]
    )


def far_then_more() -> bytes:
    """Return stream 3: distance 2 after 1 byte (RFC 1951, 3.2.3), then TEXT."""
    out = fixed(b"a")
    out.literal(257)
    out.code(1, 5)
    for value in TEXT:
        out.literal(value)
    out.literal(256)
    return page_file([flate(HEADER + out.data())])


def pages_file(contents: Sequence[bytes], extra: Sequence[bytes] = ()) -> bytes:
    """Return a file of 100 x 100 pages, objects 3 on, drawing `contents`, then `extra`.

    Each page's content follows the pages, in their order.
    """
    catalog, _, _ = TREE
    count = len(contents)
    kids = " ".join(f"{3 + i} 0 R" for i in range(count))
    tree = f"<< /Type /Pages /Kids [{kids}] /Count {count} /MediaBox [0 0 100 100] >>"
    pages = [
        f"<< /Type /Page /Parent 2 0 R /Contents {3 + count + i} 0 R >>"
        for i in range(count)
    ]
    return version_17([catalog, tree, *pages, *contents, *extra])


def spaced(after: bytes) -> bytes:
    """Return a stream of a 10 x 10 square whose `stream` keyword `after` follows."""
    return b"<< /Length 14 >>\nstream" + after + b"0 0 10 10 re f\nendstream"


# 3 rows of 8 bytes: a black fill of the page, padded with spaces (7.8.2).
FILL = b"0 g 0 0 100 100 re f".ljust(24)
FILL_COLUMNS = 8


def fill_rows() -> list[bytes]:
    """Return FILL in rows of FILL_COLUMNS bytes."""
    return [FILL[at : at + FILL_COLUMNS] for at in range(0, len(FILL), FILL_COLUMNS)]


def png_none() -> bytes:
    """Return FILL's rows, each of PNG filter type 0 (ISO/IEC 15948, 9.2)."""
    return b"".join(b"\0" + row for row in fill_rows())


def tiff_gray() -> bytes:
    """Return FILL's rows differenced per byte (TIFF 6.0, 14), one 8-bit colour."""
    return b"".join(
        bytes((byte - (row[i - 1] if i else 0)) % 256 for i, byte in enumerate(row))
        for row in fill_rows()
    )


def then_reserved(data: bytes) -> bytes:
    """Return zlib data of a fixed block of `data`, not last, then a reserved block.

    Block type 3 is an error (RFC 1951, 3.2.3); 4 zero bytes follow, so the data
    does not end at it.
    """
    out = Bits()
    out.field(0, 1)
    out.field(1, 2)
    for value in data:
        out.literal(value)
    out.literal(256)
    if inflated(HEADER + out.data()) != data:
        raise ValueError(data)
    out.field(1, 1)
    out.field(3, 2)
    whole = HEADER + out.data() + bytes(4)
    try:
        inflated(whole)
    except zlib.error:
        return whole
    raise ValueError(whole)


def row_type() -> bytes:
    """Return a page of FILL in PNG rows of type 0, then a row of type 9 (7.4.4.4)."""
    rows = png_none() + b"\x09" + b" " * FILL_COLUMNS
    return pages_file(
        [flate(zlib.compress(rows, 9), f"/Predictor 12 /Columns {FILL_COLUMNS}")]
    )


def fill_cut() -> bytes:
    """Return a FlateDecode stream of FILL, the last 2 bytes of its Adler-32 cut."""
    return flate(zlib.compress(FILL, 9)[:-2])


def two_contents_cut() -> bytes:
    """Return 2 pages: FILL whole, then Contents [6 0 R 7 0 R], each fill_cut."""
    catalog, _, _ = TREE
    return version_17(
        [
            catalog,
            "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 100 100] >>",
            "<< /Type /Page /Parent 2 0 R /Contents 5 0 R >>",
            "<< /Type /Page /Parent 2 0 R /Contents [6 0 R 7 0 R] >>",
            flate(zlib.compress(FILL, 9)),
            fill_cut(),
            fill_cut(),
        ]
    )


def parent_loop() -> bytes:
    """Return a page of fill_cut whose Parent 4, not the root, is its own Parent."""
    catalog, _, _ = TREE
    kids = "3 0 R " * LOOP_KIDS
    return version_17(
        [
            catalog,
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            "<< /Type /Page /Parent 4 0 R /MediaBox [0 0 100 100] /Contents 5 0 R >>",
            f"<< /Type /Pages /Parent 4 0 R /Kids [{kids}4 0 R] /Count 1 >>",
            fill_cut(),
        ]
    )


def used(offset: int) -> bytes:
    """Return a /W [1 4 2] entry of an in-use object at `offset`."""
    return b"\1" + offset.to_bytes(4, "big") + b"\0\0"


def xref_file(cut: int | None) -> bytes:
    """Return TREE and FlateDecode cross-reference stream 4 (7.5.8).

    Its data lacks the Adler-32 when `cut` is None, else is cut where zlib yields
    `cut` bytes at most.
    """
    out = bytearray(b"%PDF-2.0\n")
    offsets = objects(out, TREE)
    start = len(out)
    rows = b"\0\0\0\0\0\xff\xff" + b"".join(used(at) for at in [*offsets, start])
    data = zlib.compress(rows, 9)[:-4]
    if inflated(data) != rows:
        raise ValueError(data)
    if cut is not None:
        while len(inflated(data)) > cut:
            data = data[:-1]
    keys = "<< /Type /XRef /Size 5 /W [1 4 2] /Root 1 0 R /Filter /FlateDecode "
    out += b"4 0 obj\n" + stream(keys, data) + b"\nendobj\n"
    out += f"startxref\n{start}\n%%EOF\n".encode()
    return bytes(out)


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    return {
        "streams/flate-cut.pdf": page_file(
            [flate(data, parms) for data, parms, _ in cut_streams()]
        ),
        "streams/flate-damaged.pdf": damaged(),
        "streams/flate-distance-too-far.pdf": far_then_more(),
        "streams/flate-empty.pdf": pages_file([flate(b"")]),
        "streams/flate-header-cut.pdf": pages_file([flate(HEADER[:1])]),
        "streams/flate-content-cut.pdf": pages_file([fill_cut()]),
        "streams/flate-two-contents-cut.pdf": two_contents_cut(),
        "streams/flate-parent-loop-cut.pdf": parent_loop(),
        # 7.3.8.1: spaces, a space or a tab, then an end-of-line marker.
        "streams/stream-keyword-spaces.pdf": pages_file(
            [spaced(b"  \n")], [spaced(b" \r\n"), spaced(b"\t\r\n")]
        ),
        "streams/predictor-row-type.pdf": row_type(),
        "streams/predictor-flate-damaged.pdf": pages_file(
            [
                flate(
                    then_reserved(png_none()), f"/Predictor 12 /Columns {FILL_COLUMNS}"
                ),
                flate(
                    then_reserved(tiff_gray()), f"/Predictor 2 /Columns {FILL_COLUMNS}"
                ),
            ]
        ),
        "page-count/flate-ends-at-adler-32.pdf": xref_file(None),
        # Entries 0 to 3 of 7 bytes at most, not entry 4.
        "page-count/flate-truncated-before-last-entry.pdf": xref_file(28),
    }
