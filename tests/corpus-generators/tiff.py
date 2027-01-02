"""Corpus TIFF files, valid, unsupported and broken: images/*.tif (TIFF 6.0).

Tests take their expected values from the samples and strips here.
"""

from __future__ import annotations

import struct
import zlib
from dataclasses import dataclass, field, replace
from typing import TYPE_CHECKING

import fax
from content import segment
from jpeg import ADOBE, EOI, SOI, coded, frame, huffman, quantisation
from jpegscans import Scan
from metadata import RGB_PROFILE

if TYPE_CHECKING:
    from collections.abc import Callable

# Field types and their struct codes (2); a rational is two numbers.
BYTE, SHORT, LONG, RATIONAL, UNDEFINED = 1, 3, 4, 5, 7
CODES = {BYTE: "B", SHORT: "H", LONG: "I", RATIONAL: "II", UNDEFINED: "B"}

# The bytes of an entry's own value (2).
SLOT = 4
# The longest run or literal of PackBits (9), and the shortest run worth one.
LONGEST, SHORTEST = 128, 3
# The bits of a sample in two bytes.
DEEP = 16
# The entry after the last an LZW table takes (13).
FULL = 4095

WIDTH, LENGTH, BITS, COMPRESSION, PHOTOMETRIC = 256, 257, 258, 259, 262
FILL_ORDER, OFFSETS, ORIENTATION, SAMPLES = 266, 273, 274, 277
ROWS, COUNTS, X_RESOLUTION, Y_RESOLUTION = 278, 279, 282, 283
PLANAR, T4_OPTIONS, T6_OPTIONS, UNIT = 284, 292, 293, 296
PREDICTOR, COLOR_MAP, INK_SET, DOT_RANGE = 317, 320, 332, 336
EXTRA_SAMPLES, SAMPLE_FORMAT, JPEG_TABLES, SUBSAMPLING = 338, 339, 347, 530

WHITE, BLACK, RGB, PALETTE, CMYK, YCBCR = 0, 1, 2, 3, 5, 6
# Samples a pixel (TIFF 6.0, 3 to 6, 16, 21).
CHANNELS = {WHITE: 1, BLACK: 1, RGB: 3, PALETTE: 1, CMYK: 4, YCBCR: 3, 8: 3}

RAW, HUFFMAN, GROUP3, GROUP4, LZW, OLD_JPEG, JPEG = range(1, 8)
DEFLATE, PACKBITS, OLD_DEFLATE = 8, 32773, 32946

# A field's type and numbers.
Field = tuple[int, tuple[int, ...]]


@dataclass(frozen=True)
class Frame:
    """A directory's fields, and strips, named by the fields `places` unless given."""

    fields: dict[int, Field]
    strips: tuple[bytes, ...] = ()
    places: tuple[int, int] = (OFFSETS, COUNTS)

    def having(self, fields: dict[int, Field]) -> Frame:
        """Return the frame with `fields` too."""
        return replace(self, fields=self.fields | fields)


@dataclass(frozen=True)
class Picture:
    """Samples, and how a frame stores them: rows of pixels, each its samples."""

    photometric: int
    bits: int
    width: int
    values: tuple[int, ...]
    compression: int = RAW
    # Whether by horizontal differencing (14).
    predicted: bool = False
    # Rows a strip; None: all, and no field.
    rows: int | None = None
    order: bytes = b"II"
    integer: int = SHORT
    extra: dict[int, Field] = field(default_factory=dict)

    def lines(self) -> list[tuple[int, ...]]:
        """Return the samples by row."""
        size = self.width * CHANNELS[self.photometric]
        return [self.values[at : at + size] for at in range(0, len(self.values), size)]


def differenced(row: tuple[int, ...], channels: int, bits: int) -> tuple[int, ...]:
    """Return `row`, each sample less the one a pixel to its left (14)."""
    left = (*(0,) * channels, *row)
    return tuple((a - b) % (1 << bits) for a, b in zip(row, left, strict=False))


def packed(row: tuple[int, ...], bits: int, order: bytes) -> bytes:
    """Return `row` in bytes: high bits first, 16-bit samples in byte `order`."""
    if bits == DEEP:
        return struct.pack(f"{'<' if order == b'II' else '>'}{len(row)}H", *row)
    return fax.filled("".join(f"{value:0{bits}b}" for value in row))


def packbits(rows: list[bytes]) -> bytes:
    """Return `rows`, each packed alone (9): runs of 3 and more, else literals."""
    out = bytearray()
    for row in rows:
        at = 0
        literal = bytearray()
        while at < len(row):
            run = 1
            while run < LONGEST and row[at : at + run + 1] == row[at : at + 1] * (
                run + 1
            ):
                run += 1
            if run < SHORTEST:
                run = 1
                literal.append(row[at])
            if literal and (run > 1 or at + run == len(row) or len(literal) == LONGEST):
                out += bytes([len(literal) - 1]) + literal
                literal.clear()
            if run > 1:
                out += bytes([257 - run, row[at]])
            at += run
    return bytes(out)


def lzw(data: bytes) -> bytes:
    """Return `data` in LZW (13): Clear first and when the table is full, end last."""
    bits = f"{256:09b}"
    table: dict[bytes, int] = {}
    # The entry the next code adds to the table.
    entry, known = 258, b""

    def write(code: int) -> str:
        """Return `code` of the width its place calls for."""
        return f"{code:0{entry.bit_length()}b}"

    def code(string: bytes) -> int:
        """Return the code of `string`."""
        return string[0] if len(string) == 1 else table[string]

    for byte in data:
        longer = known + bytes([byte])
        if len(longer) == 1 or longer in table:
            known = longer
            continue
        bits += write(code(known))
        table[longer] = entry
        entry += 1
        known = bytes([byte])
        if entry == FULL:
            bits += write(256)
            table.clear()
            entry = 258
    bits += write(code(known))
    entry += 1
    return fax.filled(bits + write(257))


def compress(rows: list[bytes], compression: int) -> bytes:
    """Return a strip of `rows`."""
    data = b"".join(rows)
    coders: dict[int, Callable[[], bytes]] = {
        RAW: lambda: data,
        LZW: lambda: lzw(data),
        DEFLATE: lambda: zlib.compress(data, 9),
        OLD_DEFLATE: lambda: zlib.compress(data, 9),
        PACKBITS: lambda: packbits(rows),
    }
    return coders[compression]()


def framed(picture: Picture) -> Frame:
    """Return the frame of `picture`."""
    channels, whole = CHANNELS[picture.photometric], picture.integer
    rows = picture.lines()
    fields: dict[int, Field] = {
        WIDTH: (whole, (picture.width,)),
        LENGTH: (whole, (len(rows),)),
        BITS: (SHORT, (picture.bits,) * channels),
        COMPRESSION: (SHORT, (picture.compression,)),
        PHOTOMETRIC: (SHORT, (picture.photometric,)),
        SAMPLES: (SHORT, (channels,)),
    }
    if picture.rows is not None:
        fields[ROWS] = (whole, (picture.rows,))
    if picture.predicted:
        fields[PREDICTOR] = (SHORT, (2,))
        rows = [differenced(row, channels, picture.bits) for row in rows]
    lines = [packed(row, picture.bits, picture.order) for row in rows]
    size = picture.rows or len(lines)
    strips = tuple(
        compress(lines[at : at + size], picture.compression)
        for at in range(0, len(lines), size)
    )
    return Frame(fields | picture.extra, strips)


def tiff(
    *frames: Frame,
    order: bytes = b"II",
    integer: int = LONG,
    backwards: bool = False,
    last: int | None = None,
) -> bytes:
    """Return the file of `frames`, in the file last to first if `backwards`.

    The last directory's next is 0, or frame `last`. Strips, values and directories
    start on even offsets (2). `integer` is the type of a strip offset.
    """
    o = "<" if order == b"II" else ">"
    out = bytearray(order + struct.pack(o + "HI", 42, 0))

    def put(data: bytes) -> int:
        """Return the even offset `data` is appended at."""
        out.extend(bytes(len(out) % 2))
        out.extend(data)
        return len(out) - len(data)

    starts: dict[int, int] = {}
    nexts: dict[int, int] = {}
    indices = list(range(len(frames)))
    for index in reversed(indices) if backwards else indices:
        shown = frames[index]
        offsets, counts = shown.places
        fields: dict[int, Field] = {
            offsets: (integer, tuple(put(strip) for strip in shown.strips)),
            counts: (integer, tuple(map(len, shown.strips))),
        }
        fields |= shown.fields
        body = struct.pack(o + "H", len(fields))
        for tag, (kind, numbers) in sorted(fields.items()):
            data = struct.pack(o + CODES[kind][0] * len(numbers), *numbers)
            value = data if len(data) <= SLOT else struct.pack(o + "I", put(data))
            count = len(numbers) // len(CODES[kind])
            body += struct.pack(o + "HHI4s", tag, kind, count, value)
        starts[index] = put(body + bytes(4))
        nexts[index] = len(out) - 4
    struct.pack_into(o + "I", out, 4, starts[0])
    for index in indices[:-1]:
        struct.pack_into(o + "I", out, nexts[index], starts[index + 1])
    if last is not None:
        struct.pack_into(o + "I", out, nexts[indices[-1]], starts[last])
    return bytes(out)


def noise(count: int, bits: int, seed: int) -> tuple[int, ...]:
    """Return `count` samples, each the high bits of an x after `seed`.

    x(n + 1) = (1103515245 x(n) + 12345) mod 2^31.
    """
    out = []
    for _ in range(count):
        seed = (1103515245 * seed + 12345) % 2**31
        out.append(seed >> 31 - bits)
    return tuple(out)


def grid() -> dict[str, tuple[Picture, bytes]]:
    """Return a 5 by 3 picture and file for each photometric and depth, by name.

    Each pair of photometric, depth, compression and `way` occurs once; the way gives
    byte order, differencing, rows a strip and the type of integers.
    """
    compressions = (RAW, PACKBITS, LZW, DEFLATE, OLD_DEFLATE)
    ways = (
        (b"MM", True, 2, SHORT),
        (b"II", True, 1, LONG),
        # Readers take BYTE for any unsigned integer (2).
        (b"MM", False, 3, BYTE),
        (b"II", False, 2, SHORT),
        (b"MM", False, None, LONG),
    )
    found = {}
    for p, photometric in enumerate((WHITE, BLACK, PALETTE, RGB, CMYK)):
        for d, bits in enumerate((1, 2, 4, 8, 16)):
            order, predicted, rows, integer = ways[(p + 2 * d) % 5]
            seed = 1 + 5 * p + d
            picture = Picture(
                photometric,
                bits,
                5,
                noise(15 * CHANNELS[photometric], bits, seed),
                compressions[(p + d) % 5],
                predicted,
                rows,
                order,
                integer,
            )
            extra: dict[int, Field] = {}
            if photometric == PALETTE:
                extra = {COLOR_MAP: (SHORT, colours(picture, seed))}
            if (photometric, bits) == (CMYK, 8):
                # The defaults, in full (16).
                extra = {INK_SET: (SHORT, (1,)), DOT_RANGE: (SHORT, (0, 255))}
            if (photometric, bits) == (RGB, 16):
                extra = {SAMPLE_FORMAT: (SHORT, (1, 1, 1))}
            picture = replace(picture, extra=extra)
            wide = LONG if integer == BYTE else integer
            found[f"p{photometric}-b{bits}"] = (
                picture,
                tiff(framed(picture), order=order, integer=wide),
            )
    return found


def colours(picture: Picture, seed: int) -> tuple[int, ...]:
    """Return a colour map (5): all reds, then greens, then blues; 0 if not used."""
    size = 1 << picture.bits
    out = [0] * 3 * size
    used = sorted(set(picture.values))
    for n, value in enumerate(noise(3 * len(used), 16, seed + 100)):
        out[n % 3 * size + used[n // 3]] = value
    return tuple(out)


def reversed_bits(data: bytes) -> bytes:
    """Return `data`, the bits of each byte in reverse (8, FillOrder 2)."""
    return bytes(int(f"{byte:08b}"[::-1], 2) for byte in data)


# The fax picture: 8 by 4, 1 black. Row 3 under a white row differs from it under black.
FAX = [[int(bit) for bit in f"{row:08b}"] for row in (0x0F, 0x0F, 0x00, 0x07)]


def faxed(
    compression: int,
    photometric: int,
    rows: int | None,
    coder: Callable[[list[fax.Row]], bytes],
    picture: list[fax.Row] = FAX,
) -> Frame:
    """Return the frame of `picture`, each strip of `rows` rows coded by `coder`."""
    fields: dict[int, Field] = {
        WIDTH: (SHORT, (len(picture[0]),)),
        LENGTH: (SHORT, (len(picture),)),
        COMPRESSION: (SHORT, (compression,)),
        PHOTOMETRIC: (SHORT, (photometric,)),
    }
    if rows is not None:
        fields[ROWS] = (SHORT, (rows,))
    size = rows or len(picture)
    strips = (picture[at : at + size] for at in range(0, len(picture), size))
    return Frame(fields, tuple(map(coder, strips)))


def resolution(
    x: tuple[int, int], y: tuple[int, int], unit: int = 0
) -> dict[int, Field]:
    """Return the resolution fields (8), with ResolutionUnit if `unit`."""
    fields: dict[int, Field] = {
        X_RESOLUTION: (RATIONAL, x),
        Y_RESOLUTION: (RATIONAL, y),
    }
    return fields | ({UNIT: (SHORT, (unit,))} if unit else {})


# DC codes of 4 bits for categories 0 to 8, an AC code of 1 bit for end of block.
TABLES = (
    quantisation(0, (8,) * 64)
    + huffman((0x00, (0, 0, 0, 9), bytes(range(9)).hex()))
    + huffman((0x10, (1,), "00"))
)


def flat(
    size: tuple[int, int], colour: tuple[int, ...], *, luma: int = 1, head: bytes = b""
) -> bytes:
    """Return a JPEG image of `colour` without tables, its first factor `luma`.

    A block's one coefficient, DC d of quantiser 8, decodes to d + 128 (T.81, A.3.3).
    """
    width, height = size
    factors = [luma if n == 0 else 1 for n in range(len(colour))]
    units = -(-width // (8 * luma)) * -(-height // (8 * luma))
    bits = ""
    for unit in range(units):
        for value, factor in zip(colour, factors, strict=True):
            # Differences from the block before (T.81, F.1.2.1): d, then 0.
            first = value - 128 if unit == 0 else 0
            category = abs(first).bit_length()
            low = first if first >= 0 else first + (1 << category) - 1
            bits += (
                f"{category:04b}" + (f"{low:0{category}b}" if category else "") + "0"
            )
            bits += "00000" * (factor * factor - 1)
    bits += "1" * (-len(bits) % 8)
    data = fax.filled(bits).replace(b"\xff", b"\xff\0")
    parts = [(n + 1, factor * 0x11, 0) for n, factor in enumerate(factors)]
    scan = Scan((), tuple((n, 0) for n, _, _ in parts), 0, 63, 0, data)
    header = frame(tuple(parts), height=height, width=width)
    return SOI + head + header + coded((scan,)) + EOI


def jpegs(
    photometric: int, size: tuple[int, int], *strips: bytes, shared: bool = False
) -> Frame:
    """Return the frame of `strips`, its tables in JPEGTables if `shared` (TN 2)."""
    width, height = size
    channels = CHANNELS[photometric]
    fields: dict[int, Field] = {
        WIDTH: (SHORT, (width,)),
        LENGTH: (SHORT, (height,)),
        BITS: (SHORT, (8,) * channels),
        COMPRESSION: (SHORT, (JPEG,)),
        PHOTOMETRIC: (SHORT, (photometric,)),
        SAMPLES: (SHORT, (channels,)),
        ROWS: (SHORT, (height // len(strips),)),
    }
    if shared:
        fields[JPEG_TABLES] = (UNDEFINED, tuple(SOI + TABLES + EOI))
        return Frame(fields, strips)
    return Frame(fields, tuple(SOI + TABLES + strip[2:] for strip in strips))


# 3 by 2: red, green, blue over cyan, magenta, yellow.
SIX = (
    *(255, 0, 0, 0, 255, 0, 0, 0, 255),
    *(0, 255, 255, 255, 0, 255, 255, 255, 0),
)
# What the refused files differ from in one field or two; both draw.
GREY = framed(Picture(BLACK, 8, 16, noise(256, 8, 40), rows=16))
COLOUR = framed(Picture(RGB, 8, 16, noise(768, 8, 41), rows=16))
LONG_LZW = Picture(BLACK, 8, 100, noise(6000, 8, 42), LZW)
WIDE = Picture(
    BLACK, 8, 70000, tuple(x * x % 251 for x in range(70000)), DEFLATE, predicted=True
)
# The rows of strips of 8 rows, 50 then 200, in JPEG.
BANDS = (50, 200)


def valid() -> dict[str, bytes]:
    """Return the files that draw, but the grid's, by name."""
    bilevel = framed(Picture(BLACK, 1, 9, (1, 0, 1, 1, 0, 0, 1, 0, 1, *(0, 1) * 4, 1)))
    required = (WIDTH, LENGTH, PHOTOMETRIC)
    six = framed(Picture(RGB, 8, 3, SIX))
    row = b"\x10"
    group4 = faxed(GROUP4, WHITE, None, fax.group4)
    strips = faxed(GROUP4, WHITE, 2, fax.group4)
    bands = [flat((16, 8), (value,)) for value in BANDS]
    halves = [
        flat((16, 16), colour, luma=2) for colour in ((128, 78, 178), (128, 178, 78))
    ]
    found = {
        "minimal": tiff(
            replace(bilevel, fields={tag: bilevel.fields[tag] for tag in required})
        ),
        # A profile, and a private field of no known type and a value past the end.
        "profile": profiled(six),
        # Literals and runs with a no-op, 80, between.
        "packbits-no-op": tiff(
            replace(
                framed(Picture(BLACK, 8, 4, (16, 16, 16, 16, 16, 32, 32, 32))),
                strips=(b"\xfd" + row + b"\x80\0" + row + b"\xfe\x20",),
            ).having({COMPRESSION: (SHORT, (PACKBITS,))})
        ),
        "lzw-long": tiff(framed(LONG_LZW)),
        "predictor-wide": tiff(framed(replace(WIDE, integer=LONG))),
        "jpeg-grey": tiff(jpegs(BLACK, (16, 16), *bands, shared=True)),
        "jpeg-white-is-zero": tiff(jpegs(WHITE, (16, 8), bands[0])),
        "jpeg-rgb": tiff(jpegs(RGB, (8, 8), flat((8, 8), (200, 100, 50)))),
        # Chroma at half the size, as YCbCrSubSampling's default says (21).
        "jpeg-ycbcr": tiff(jpegs(YCBCR, (16, 32), *halves, shared=True)),
        # No colour transform: the marker says nothing of polarity.
        "jpeg-cmyk": tiff(
            jpegs(CMYK, (8, 8), flat((8, 8), (200, 100, 0, 50), head=ADOBE))
        ),
        "grey": tiff(GREY),
        # No unit (8, ResolutionUnit 1): an aspect ratio only.
        "resolution-no-unit": tiff(GREY.having(resolution((300, 1), (300, 1), 1))),
        "rgb": tiff(COLOUR),
        "g4": tiff(group4),
        "g4-black-is-zero": tiff(faxed(GROUP4, BLACK, None, fax.group4)),
        "g4-strips": tiff(strips),
        "g4-fill-order": tiff(
            replace(group4, strips=tuple(map(reversed_bits, group4.strips))).having(
                {FILL_ORDER: (SHORT, (2,))}
            )
        ),
        "g4-strips-turned": tiff(strips.having({ORIENTATION: (SHORT, (6,))})),
        # 8 strips of 3 rows, all black.
        "g4-black": tiff(faxed(GROUP4, WHITE, 3, fax.group4, [[1] * 8] * 24)),
        # Each EOL ends on a byte boundary: T4Options bit 2.
        "g3-filled": tiff(
            faxed(
                GROUP3, BLACK, None, lambda rows: fax.group3(rows, aligned=True)
            ).having({T4_OPTIONS: (LONG, (4,))})
        ),
        "g3-strips": tiff(faxed(GROUP3, WHITE, 2, fax.group3), order=b"MM"),
        "g3-2d-strips": tiff(
            faxed(GROUP3, WHITE, 2, lambda rows: fax.group3(rows, k=2)).having(
                {T4_OPTIONS: (LONG, (1,))}
            )
        ),
        # A white fax page: a one-bit code a row.
        "fax-page": tiff(
            faxed(GROUP4, WHITE, None, fax.group4, [[0] * 1728] * 2200).having(
                resolution((204, 1), (196, 1), 2)
            )
        ),
        "fill-order": tiff(
            replace(bilevel, strips=tuple(map(reversed_bits, bilevel.strips))).having(
                {FILL_ORDER: (SHORT, (2,))}
            )
        ),
        "frames": tiff(*several(), backwards=True),
        "frames-tiled": tiff(framed(Picture(RGB, 8, 3, SIX)), tiled()),
    }
    for turn in range(1, 9):
        fields: dict[int, Field] = {ORIENTATION: (SHORT, (turn,))}
        found[f"turned-{turn}"] = tiff(
            six.having(fields | resolution((300, 1), (150, 1)))
        )
    return found


def several() -> tuple[Frame, Frame, Frame]:
    """Return frames of different sizes, compressions and resolutions.

    One is marked as of reduced resolution (8, NewSubfileType), one gives no resolution.
    """
    return (
        framed(Picture(RGB, 8, 3, SIX)).having(resolution((601, 2), (150, 1))),
        faxed(GROUP4, WHITE, None, fax.group4).having(
            {254: (LONG, (1,))} | resolution((100, 1), (50, 1), 3)
        ),
        framed(Picture(BLACK, 8, 2, (0, 255, 255, 0, 0, 0), LZW)),
    )


def profiled(shown: Frame) -> bytes:
    """Return the file of `shown` with an ICC profile and a field no reader knows."""
    whole = tiff(
        shown.having(
            {
                34675: (UNDEFINED, tuple(RGB_PROFILE)),
                65000: (LONG, (0xFFFFFFF0,)),
            }
        )
    )
    known = struct.pack("<HHI", 65000, LONG, 1)
    return whole.replace(known, struct.pack("<HHI", 65000, 99, 1000))


def tiled() -> Frame:
    """Return GREY as one tile (15)."""
    fields = {tag: value for tag, value in GREY.fields.items() if tag != ROWS}
    # TileWidth, TileLength, TileOffsets and TileByteCounts.
    size: dict[int, Field] = {322: (SHORT, (16,)), 323: (SHORT, (16,))}
    return Frame(fields | size, GREY.strips, (324, 325))


def unsupported() -> dict[str, bytes]:
    """Return the files of what the reader does not read, by name."""
    group4 = faxed(GROUP4, WHITE, None, fax.group4)
    group3 = faxed(GROUP3, WHITE, None, fax.group3)
    planes = b"".join(COLOUR.strips)
    # Modified Huffman: rows of runs, each from a byte boundary on (10).
    runs = b"".join(fax.filled(fax.line(row)) for row in FAX)
    old = SOI + TABLES + flat((16, 16), (128, 78, 178), luma=2)[2:]
    alone: dict[str, tuple[Frame, dict[int, Field]]] = {
        "planar-grey": (GREY, {PLANAR: (SHORT, (2,))}),
        "planar": (
            replace(COLOUR, strips=tuple(planes[n::3] for n in range(3))),
            {PLANAR: (SHORT, (2,))},
        ),
        "modified-huffman": (
            replace(group4, strips=(runs,)),
            {COMPRESSION: (SHORT, (HUFFMAN,))},
        ),
        "old-jpeg": (
            replace(COLOUR, strips=(old,)),
            {
                COMPRESSION: (SHORT, (OLD_JPEG,)),
                PHOTOMETRIC: (SHORT, (YCBCR,)),
                512: (SHORT, (1,)),
            },
        ),
        "ycbcr": (
            COLOUR,
            {PHOTOMETRIC: (SHORT, (YCBCR,)), SUBSAMPLING: (SHORT, (1, 1))},
        ),
        # Not named by the issue.
        "cielab": (COLOUR, {PHOTOMETRIC: (SHORT, (8,))}),
        "signed": (GREY, {SAMPLE_FORMAT: (SHORT, (2,))}),
        "zstd": (GREY, {COMPRESSION: (SHORT, (50000,))}),
        "fill-order-grey": (GREY, {FILL_ORDER: (SHORT, (2,))}),
        "extra-sample": (
            framed(Picture(CMYK, 8, 4, noise(64, 8, 43))),
            {PHOTOMETRIC: (SHORT, (RGB,)), EXTRA_SAMPLES: (SHORT, (2,))},
        ),
        "mixed-depths": (
            framed(Picture(BLACK, 16, 4, noise(16, 16, 44))),
            {
                BITS: (SHORT, (5, 6, 5)),
                PHOTOMETRIC: (SHORT, (RGB,)),
                SAMPLES: (SHORT, (3,)),
            },
        ),
        "ink-set": (
            framed(Picture(CMYK, 8, 4, noise(64, 8, 43))),
            {INK_SET: (SHORT, (2,))},
        ),
        "dot-range": (
            framed(Picture(CMYK, 8, 4, noise(64, 8, 43))),
            {DOT_RANGE: (SHORT, (16, 235))},
        ),
        "g3-uncompressed": (group3, {T4_OPTIONS: (LONG, (2,))}),
        "g4-uncompressed": (group4, {T6_OPTIONS: (LONG, (2,))}),
        "g4-predictor": (group4, {PREDICTOR: (SHORT, (2,))}),
    }
    found = {name: tiff(base.having(edit)) for name, (base, edit) in alone.items()}
    return found | {"tiles": tiff(tiled()), "bigtiff": bigtiff()}


def bigtiff() -> bytes:
    """Return a BigTIFF: version 43, offsets of 8 bytes, GREY's fields."""
    fields = {
        tag: numbers for tag, (_, numbers) in GREY.fields.items() if tag != ROWS
    } | {OFFSETS: (16,), COUNTS: (256,)}
    entries = b"".join(
        struct.pack("<HHQQ", tag, SHORT, 1, numbers[0])
        for tag, numbers in sorted(fields.items())
    )
    head = struct.pack("<2sHHHQ", b"II", 43, 8, 0, 16 + 256)
    return (
        head
        + b"".join(GREY.strips)
        + struct.pack("<Q", len(fields))
        + entries
        + bytes(8)
    )


def damaged() -> dict[str, bytes]:
    """Return the broken files by name."""
    group4 = faxed(GROUP4, WHITE, None, fax.group4)
    two = framed(Picture(BLACK, 8, 4, (16, 16, 16, 16, 32, 32, 32, 32)))
    deflated = zlib.compress(two.strips[0], 9)
    noisy = framed(Picture(BLACK, 8, 64, noise(2048, 8, 45), LZW))
    shared = framed(Picture(BLACK, 8, 64, noise(4096, 8, 46), rows=1))
    short: dict[int, Field] = {COLOR_MAP: (SHORT, (0,) * 5)}
    jpeg = jpegs(RGB, (8, 8), flat((8, 8), (200, 100, 50)))
    # Its transform 1: YCbCr.
    marked = flat((8, 8), (200, 100, 50), head=segment(0xEE, ADOBE[4:-1] + b"\x01"))
    edits: dict[str, tuple[Frame, dict[int, Field]]] = {
        "offset-past-end": (GREY, {OFFSETS: (LONG, (0x10000,))}),
        # A fax strip, whose length no sample count contradicts.
        "length-past-end": (group4, {COUNTS: (LONG, (0x10000,))}),
        # Offset and length pass 2^32 by 128.
        "offset-wraps": (GREY, {OFFSETS: (LONG, (2**32 - 128,))}),
        # 64 strips at one place, longer together than the file.
        "strips-shared": (
            replace(shared, strips=shared.strips[:1]),
            {OFFSETS: (LONG, (8,) * 64), COUNTS: (SHORT, (64,) * 64)},
        ),
        # 1 strip of 2.
        "strip-missing": (GREY, {ROWS: (SHORT, (8,))}),
        "turned-9": (GREY, {ORIENTATION: (SHORT, (9,))}),
        "raw-short": (replace(GREY, strips=(GREY.strips[0][:-1],)), {}),
        "raw-long": (replace(GREY, strips=(GREY.strips[0] + b"\0",)), {}),
        "packbits-short": packed_as(two, PACKBITS, b"\xfd\x10\xfe\x20"),
        # One run over both rows.
        "packbits-two-rows": packed_as(two, PACKBITS, b"\xf9\x10"),
        "lzw-no-clear": packed_as(two, LZW, codes(16, 258, 16, 32, 261, 32, 257)),
        "lzw-no-end": packed_as(two, LZW, codes(256, 16, 258, 16, 32, 261, 32)),
        "deflate-checksum": packed_as(
            two, DEFLATE, deflated[:-1] + bytes([deflated[-1] ^ 1])
        ),
        "color-map-short": (
            framed(Picture(PALETTE, 1, 8, (1, 0) * 4, extra=short)),
            {},
        ),
        # 8 rows in a strip of 16.
        "jpeg-rows": (jpeg, {LENGTH: (SHORT, (16,)), ROWS: (SHORT, (16,))}),
        "jpeg-adobe": (jpegs(RGB, (8, 8), marked), {}),
        "resolution-alone": (GREY, {X_RESOLUTION: (RATIONAL, (300, 1))}),
        "resolution-zero": (GREY, resolution((300, 0), (300, 1))),
        # A sound directory over LZW data without Clear.
        "damaged": (replace(noisy, strips=(bytes(1) + noisy.strips[0][1:],)), {}),
        # 2^32 - 1 square, over 8 bytes.
        "huge": (
            framed(Picture(CMYK, 16, 1, (0,) * 4)),
            {WIDTH: (LONG, (2**32 - 1,)), LENGTH: (LONG, (2**32 - 1,))},
        ),
    }
    found = {name: tiff(base.having(edit)) for name, (base, edit) in edits.items()}
    grey = tiff(GREY)
    start = int.from_bytes(grey[4:8], "little")
    count, *entries = (
        grey[max(start, at) : at + 12] for at in range(start - 10, len(grey) - 4, 12)
    )
    fewer = [entry for entry in entries if entry[:2] != struct.pack("<H", COUNTS)]
    return found | {
        "loop-self": tiff(GREY, last=0),
        "loop-back": tiff(*several(), last=1),
        "directory-none": grey[:4] + bytes(4) + grey[8:],
        "directory-cut": grey[:-8],
        "directory-odd": (
            grey[:4]
            + struct.pack("<I", start + 1)
            + grey[8:start]
            + b"\0"
            + grey[start:]
        ),
        # Width after length.
        "entries-swapped": (
            grey[:start]
            + b"".join([count, entries[1], entries[0], *entries[2:], bytes(4)])
        ),
        "counts-missing": (
            grey[:start] + b"".join([struct.pack("<H", len(fewer)), *fewer, bytes(4)])
        ),
    }


def packed_as(
    shown: Frame, compression: int, strip: bytes
) -> tuple[Frame, dict[int, Field]]:
    """Return `shown` with the one `strip`, and the field of its `compression`."""
    return replace(shown, strips=(strip,)), {COMPRESSION: (SHORT, (compression,))}


def codes(*values: int) -> bytes:
    """Return LZW codes of 9 bits (13)."""
    return fax.filled("".join(f"{value:09b}" for value in values))


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    found = {name: whole for name, (_, whole) in grid().items()}
    found |= valid() | unsupported() | damaged()
    return {f"images/{name}.tif": data for name, data in found.items()}
