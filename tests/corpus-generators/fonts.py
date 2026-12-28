"""Corpus files of tests/corpus/fonts, font files to add (OpenType 1.9.1).

A glyph is a rectangle on the baseline from x 0, told by its width and height.
"""

import struct
from collections.abc import Mapping, Sequence
from dataclasses import dataclass, field

import fallback
import redact
from security import glyph

# A character, or several of one glyph, and its glyph's width, height and advance.
Glyphs = Sequence[tuple[str, int, int, int]]
Tables = dict[bytes, bytes]
# The last character a format 4 subtable maps, 0xFFFF ending it.
BASIC = 0xFFFE
# The largest operands of 1 and 2 bytes (Adobe TN 5176, 4).
ONE_BYTE = 107
TWO_BYTES = 1131
WINDOWS = 3

LATIN: Glyphs = [(" ", 0, 0, 250), ("A", 500, 700, 600), ("B", 300, 700, 400)]
SANS: Glyphs = [
    *LATIN,
    ("C", 200, 700, 350),
    # MICRO SIGN and GREEK SMALL LETTER MU.
    ("\u00b5\u03bc", 400, 500, 450),
    ("\U00020000", 900, 800, 1000),
]
WORLD: Glyphs = [
    ("A", 300, 700, 500),
    ("\u03b1", 400, 500, 700),
    ("\u03bc", 400, 600, 800),
    ("\u0416", 600, 700, 900),
    ("\u4e2d", 900, 800, 1000),
]
# Of scripts not refused: Hebrew, Thai, Lao, Thaana, Hangul, of Script Common danda, and
# Arabic.
DRAWN: Glyphs = [
    ("\u05d0", 100, 500, 200),
    ("\u0e01", 200, 500, 300),
    ("\u0e81", 300, 500, 400),
    ("\u0780", 400, 500, 500),
    ("\uac00", 500, 500, 600),
    ("\u0964", 600, 500, 700),
    ("\u0627", 700, 500, 800),
]
# A letter of each script draw_font_scripts.tsv refuses, in its order.
REFUSED = (
    "\u0710\u0995\u0915\u0a95\u0a15\u0c95\u0d15\u0b15\u0b95\u0c15\u1780\u1000"
    "\U0001e900\U00011700\u1b05\u1bc0\U00011c00\U00011005\u1a00\u1740\U00011107\uaa00"
    "\U00010fb0\U00012f90\U00011900\U00011800\U0001bc00\U00013000\U00010fe0\U00010d50"
    "\U00011305\U00011d60\U00016100\U00010d00\u1720\ua984\U00011083\U00011f04\ua90a"
    "\U00010a00\U00018b00\U00011200\U000112b0\U00016d43\u1c00\u1901\U00011150"
    "\U00011ee0\u0840\U00010ac0\U00011c72\U00011d00\U00016e40\uabc0\U00016f00"
    "\U00011600\u1820\U00011280\U0001e4d0\U000119a0\U00011400\u07ca\U0001e100"
    "\U00010f00\U00010f70\U0001e5d0\U00016b00\ua840\U00010b80\ua930\ua882\U00011183"
    "\U00011580\u0d85\U00010f30\U00011a50\U00011bc0\u1b83\ua800\u1700\u1760\u1950"
    "\u1a20\uaa80\U00011680\U00016a70\u0f40\u2d30\U00011480\U000105c0\U0001e290"
    "\U00011380\U00010570\U0001e2c0\U00010e80\U00011a0b"
)


@dataclass(frozen=True, kw_only=True)
class Font:
    """What a font holds."""

    # name ID 6, and in the name table of which platforms.
    postscript: str
    platforms: Sequence[int] = (1, 3)
    glyphs: Glyphs = field(default_factory=lambda: LATIN)
    em: int = 1000
    # hhea's; OS/2 holds others.
    ascender: int = 800
    descender: int = -200
    # Editable embedding.
    embedding: int = 0x0008
    # Encoding 0 of platform 3, symbol, in place of Unicode.
    symbol: bool = False

    def boxes(self) -> list[tuple[int, int]]:
        """Return each glyph's width and height, .notdef first."""
        return [(100, 100), *((width, high) for _, width, high, _ in self.glyphs)]

    def bounds(self) -> tuple[int, int, int, int]:
        """Return the box of all glyphs."""
        boxes = self.boxes()
        return 0, 0, max(width for width, _ in boxes), max(high for _, high in boxes)

    def characters(self) -> dict[int, int]:
        """Return each character's glyph number, in order."""
        found = {
            ord(character): number
            for number, (characters, _, _, _) in enumerate(self.glyphs, 1)
            for character in characters
        }
        return dict(sorted(found.items()))


def cmap(font: Font) -> bytes:
    """Return a cmap of format 4 and, for characters above U+FFFF, 12."""
    given = font.characters()
    basic = {c + 0xF000 * font.symbol: g for c, g in given.items() if c <= BASIC}
    count = len(basic) + 1
    power = 1 << (count.bit_length() - 1)
    subtables = [
        (
            0 if font.symbol else 1,
            struct.pack(
                f">7H{count}HH{count}H{count}H{count}H",
                *(4, 16 + 8 * count, 0, 2 * count),
                *(2 * power, power.bit_length() - 1, 2 * (count - power)),
                *(*basic, 0xFFFF, 0, *basic, 0xFFFF),
                *((number - code) % 0x10000 for code, number in basic.items()),
                *(1, *[0] * count),
            ),
        )
    ]
    if max(given) > BASIC:
        groups = b"".join(
            struct.pack(">3I", code, code, number) for code, number in given.items()
        )
        subtables.append(
            (
                10,
                struct.pack(">2H3I", 12, 0, 16 + len(groups), 0, len(given)) + groups,
            )
        )
    records, body = b"", b""
    for encoding, data in subtables:
        at = 4 + 8 * len(subtables) + len(body)
        records += struct.pack(">2HI", 3, encoding, at)
        body += data
    return struct.pack(">2H", 0, len(subtables)) + records + body


def name(font: Font, names: Sequence[int] = (1, 2, 4, 6)) -> bytes:
    """Return a name table of the name IDs `names`."""
    family = font.postscript.partition("-")[0]
    texts = {1: family, 2: "Regular", 4: f"{family} Regular", 6: font.postscript}
    records, strings = b"", b""
    for platform in font.platforms:
        encoding, language, coding = (0, 0, "ascii")
        if platform == WINDOWS:
            encoding, language, coding = (1, 0x409, "utf-16-be")
        for number in names:
            text = texts[number].encode(coding)
            records += struct.pack(
                ">6H", platform, encoding, language, number, len(text), len(strings)
            )
            strings += text
    count = len(records) // 12
    return struct.pack(">3H", 0, count, 6 + len(records)) + records + strings


def metrics(font: Font) -> Tables:
    """Return the tables a font has whatever its outlines."""
    advances = [font.em, *(advance for _, _, _, advance in font.glyphs)]
    codes = [min(code, 0xFFFF) for code in font.characters()]
    return {
        b"OS/2": struct.pack(
            ">Hh3H11h10x4I4s3H3h2H2I2h3H",
            *(4, sum(advances) // len(advances), 400, 5, font.embedding),
            *(650, 600, 0, 75, 650, 600, 0, 350, 50, 250, 0),
            *(1, 0, 0, 0, b"SLPD", 0x40, codes[0], codes[-1]),
            *(font.ascender - 50, font.descender - 50, 0),
            *(font.ascender + 100, 100 - font.descender),
            *(1, 0, 500, 700, 0, 32, 1),
        ),
        b"cmap": cmap(font),
        b"head": struct.pack(
            ">4I2H16x4h2H3h",
            *(0x10000, 0x10000, 0, 0x5F0F3CF5, 3, font.em),
            *(*font.bounds(), 0, 8, 2, 1, 0),
        ),
        b"hhea": struct.pack(
            ">I3hH3h3h8xhH",
            *(0x10000, font.ascender, font.descender, 0, max(advances)),
            *(0, 0, font.bounds()[2], 1, 0, 0, 0, len(advances)),
        ),
        b"hmtx": b"".join(struct.pack(">Hh", advance, 0) for advance in advances),
        b"name": name(font),
        b"post": struct.pack(">2I2h5I", 0x30000, 0, 0, 0, 0, 0, 0, 0, 0),
    }


def truetype(font: Font) -> Tables:
    """Return the tables of `font` with glyf outlines."""
    shapes = [
        glyph([(0, 0), (0, high), (width, high), (width, 0)]) if width else b""
        for width, high in font.boxes()
    ]
    ends = [sum(map(len, shapes[:count])) for count in range(len(shapes) + 1)]
    return metrics(font) | {
        b"glyf": b"".join(shapes),
        b"loca": struct.pack(f">{len(ends)}I", *ends),
        b"maxp": struct.pack(">I14H", 0x10000, len(shapes), 4, 1, 0, 0, 2, *[0] * 8),
    }


def operand(value: int) -> bytes:
    """Return `value` as an operand of 3 bytes of a DICT or charstring."""
    return struct.pack(">Bh", 28, value)


def brief(value: int) -> bytes:
    """Return `value` as an operand of as few bytes as it takes (Adobe TN 5176, 4)."""
    if abs(value) <= ONE_BYTE:
        return bytes([139 + value])
    if abs(value) <= TWO_BYTES:
        high, low = divmod(abs(value) - ONE_BYTE - 1, 256)
        return bytes([(247 if value > 0 else 251) + high, low])
    return operand(value)


def cff(
    font: Font, cids: Sequence[int] = (), *, short: bool = False, names: int = 1
) -> bytes:
    """Return a CFF table (Adobe TN 5176), CID-keyed if `cids` gives its glyphs' CIDs.

    Its charstrings (Adobe TN 5177) leave out the width, so give 0, not hmtx's advance.
    `short`: their operands and the DICTs' offsets take as few bytes as they can.
    Its Name INDEX lists it `names` times.
    """
    own = brief if short else operand
    charstrings = fallback.index(
        [
            # 0 hmoveto, height vlineto, width hlineto, -height vlineto, endchar.
            own(0)
            + b"\x16"
            + own(high)
            + b"\x07"
            + own(width)
            + b"\x06"
            + own(-high)
            + b"\x07\x0e"
            if width
            else b"\x0e"
            for width, high in font.boxes()
        ]
    )
    # Format 0: CIDs, or SIDs of the standard strings, where space is 1 and A 34.
    charset = b"\0" + b"".join(
        struct.pack(">H", number)
        for number in cids or [ord(first[0]) - 31 for first, _, _, _ in font.glyphs]
    )
    private = operand(0) + b"\x14"  # defaultWidthX.
    head = b"\x01\x00\x04\x04" + fallback.index([font.postscript.encode()] * names)
    strings = fallback.index([b"Adobe", b"Identity"] if cids else [])

    def topped(start: int) -> bytes:
        """Return the Top DICT INDEX of a font whose charset is at `start`."""
        glyphs = start + len(charset)
        after = glyphs + len(charstrings)
        number = brief if short else fallback.integer
        # FontBBox, charset and CharStrings.
        top = b"".join(map(operand, font.bounds())) + b"\x05"
        top += number(start) + b"\x0f" + number(glyphs) + b"\x11"
        if cids:
            # ROS first, SIDs 391 and 392; CIDCount, FDSelect and FDArray.
            top = operand(391) + operand(392) + operand(0) + b"\x0c\x1e" + top
            top += operand(max(cids) + 1) + b"\x0c\x22"
            top += number(after + len(private)) + b"\x0c\x25"
            top += number(after + len(private) + len(select)) + b"\x0c\x24"
        else:
            top += own(len(private)) + number(after) + b"\x12"
        return fallback.index([top])

    # Format 0, each glyph of Font DICT 0.
    select = bytes(1 + len(font.boxes()))
    start, last = 0, -1
    # Until the offsets' lengths settle.
    while start != last:
        start, last = len(head) + len(topped(start)) + len(strings) + 2, start
    # No global subroutines.
    out = head + topped(start) + strings + b"\0\0" + charset + charstrings + private
    if cids:
        at = start + len(charset) + len(charstrings)
        entry = operand(len(private)) + fallback.integer(at) + b"\x12"
        out += select + fallback.index([entry])
    return out


def compact(font: Font, cids: Sequence[int] = (), *, short: bool = False) -> Tables:
    """Return the tables of `font` with CFF outlines, as `cff` says."""
    return metrics(font) | {
        b"CFF ": cff(font, cids, short=short),
        b"maxp": struct.pack(">IH", 0x5000, len(font.boxes())),
    }


def total(data: bytes) -> int:
    """Return the checksum of `data` (OpenType, Calculating checksums)."""
    padded = data + bytes(-len(data) % 4)
    words = range(0, len(padded), 4)
    return sum(int.from_bytes(padded[at : at + 4]) for at in words) & 0xFFFF_FFFF


def file(tables: Mapping[bytes, bytes]) -> bytes:
    """Return a font file of `tables`."""
    count = len(tables)
    power = 1 << (count.bit_length() - 1)
    version = b"OTTO" if b"CFF " in tables or b"CFF2" in tables else b"\0\1\0\0"
    head = version + struct.pack(
        ">4H", count, 16 * power, power.bit_length() - 1, 16 * (count - power)
    )
    body = b""
    for tag, data in sorted(tables.items()):
        at = 12 + 16 * count + len(body)
        head += tag + struct.pack(">3I", total(data), at, len(data))
        body += data + bytes(-len(data) % 4)
    out = head + body
    if b"head" in tables:
        # checkSumAdjustment.
        at = out.index(tables[b"head"]) + 8
        whole = (0xB1B0_AFBA - total(out)) & 0xFFFF_FFFF
        out = out[:at] + struct.pack(">I", whole) + out[at + 4 :]
    return out


def without(tables: Tables, *tags: bytes) -> bytes:
    """Return a font file of `tables` but those `tags` names."""
    return file({tag: data for tag, data in tables.items() if tag not in tags})


def past(data: bytes, tag: bytes) -> bytes:
    """Return the font file `data`, its table `tag` 64 KiB longer than it is."""
    at = data.index(tag) + 12
    length = int.from_bytes(data[at : at + 4]) + 0x10000
    return data[:at] + struct.pack(">I", length) + data[at + 4 :]


def woff(data: bytes) -> bytes:
    """Return the font file `data` as WOFF, its tables not compressed (WOFF 1.0)."""
    count = int.from_bytes(data[4:6])
    entries, body = b"", b""
    for at in range(12, 12 + 16 * count, 16):
        start = int.from_bytes(data[at + 8 : at + 12])
        length = int.from_bytes(data[at + 12 : at + 16])
        place = 44 + 20 * count + len(body)
        entries += data[at : at + 4]
        entries += struct.pack(">3I", place, length, length) + data[at + 4 : at + 8]
        body += data[start : start + length] + bytes(-length % 4)
    size = 44 + len(entries) + len(body)
    head = struct.pack(
        ">4s4sI2HI2H5I", b"wOFF", data[:4], size, count, 0, len(data), 1, *[0] * 6
    )
    return head + entries + body


def long(tables: Tables) -> bytes:
    """Return a font file of `tables` of 4096 records, past what searchRange counts."""
    fillers = {b"%04d" % number: b"" for number in range(4095 - len(tables))}
    # The last record is the first table's data: a tag, a checksum, offset and length 0.
    data = file(tables | fillers | {b"0000": bytes(16)})
    return data[:4] + struct.pack(">H", 4096) + data[6:]


def composite(tables: Tables) -> bytes:
    """Return a font file of `tables`, its .notdef a composite glyph of a cut record."""
    loca = tables[b"loca"]
    ends = [int.from_bytes(loca[at : at + 4]) for at in range(4, len(loca), 4)]
    data = struct.pack(">5hH", -1, 0, 0, 100, 100, 0)
    moved = [end + len(data) - ends[0] for end in ends]
    return file(
        tables
        | {
            b"glyf": data + tables[b"glyf"][ends[0] :],
            b"loca": struct.pack(f">{len(ends) + 1}I", 0, *moved),
        }
    )


def binary(text: bytes) -> bytes:
    """Return the start of the Type 1 font `text` as a PFB, in one text segment."""
    return b"\x80\x01" + struct.pack("<I", len(text)) + text + b"\x80\x03"


SLSANS = Font(postscript="SLSans-Regular", glyphs=SANS)
SLCFF = Font(postscript="SLCff-Regular")
SLCID = Font(postscript="SLCid-Regular")
# The font file of redact.program's stream.
TYPE1 = redact.program().partition(b"stream\n")[2].rpartition(b"\nendstream")[0]


def refused() -> dict[str, bytes]:
    """Return font files not supported, by name."""
    sans = truetype(SLSANS)
    latin = file(compact(SLCFF))
    outlines = {b"glyf", b"loca", b"CFF ", b"maxp"}
    shared = {tag: data for tag, data in sans.items() if tag not in outlines}
    # Glyphs count for CFF2 and bitmaps, without outlines in the font's own sense.
    shared[b"maxp"] = struct.pack(">IH", 0x5000, len(SLSANS.boxes()))

    def embedding(flags: int) -> bytes:
        """Return a font of fsType `flags`."""
        return file(truetype(Font(postscript="SLKept-Regular", embedding=flags)))

    return {
        "bare.cff": cff(SLCFF),
        # EBDT and EBLC 2.0 of no strikes.
        "bitmap.ttf": file(
            shared
            | {b"EBDT": struct.pack(">2H", 2, 0), b"EBLC": struct.pack(">2HI", 2, 0, 0)}
        ),
        # The header, and INDEXes and a Top DICT of nothing.
        "cff2.otf": file(shared | {b"CFF2": b"\2\0\5\0\0" + bytes(8)}),
        "collection.ttc": fallback.collection(file(sans), latin),
        "embedding-bitmap.ttf": embedding(0x0200),
        "embedding-none.ttf": embedding(0x0002),
        # With preview and print, and editable, allowed.
        "embedding-none-more.ttf": embedding(0x000E),
        "font.woff": woff(file(sans)),
        # The header of a font of one byte compressed, which is no Brotli.
        "font.woff2": struct.pack(
            ">4s4sI2H2I2H5I", b"wOF2", b"\0\1\0\0", 52, 1, 0, 400, 1, 1, *[0] * 6
        )
        + b"\x0a\x04\0\0",
        "type1.pfa": TYPE1,
        "type1.pfb": binary(TYPE1),
    }


def malformed() -> dict[str, bytes]:
    """Return font files with a required table missing or damaged, by name."""
    sans = truetype(SLSANS)
    whole = file(sans)
    compacted = compact(SLCFF)
    loca = sans[b"loca"]
    return {
        # Its last INDEX of glyphs runs past the table.
        "cff-cut.otf": file(compacted | {b"CFF ": compacted[b"CFF "][:-24]}),
        "cff-names.otf": file(compacted | {b"CFF ": cff(SLCFF, names=2)}),
        # Its subtable starts past the table.
        "cmap-past.ttf": file(
            sans | {b"cmap": struct.pack(">4HI", 0, 1, 3, 1, 0x10000)}
        ),
        "directory-cut.ttf": whole[:100],
        "directory-long.ttf": long(sans),
        "head-em-zero.ttf": file(
            sans | {b"head": sans[b"head"][:18] + b"\0\0" + sans[b"head"][20:]}
        ),
        "hmtx-short.ttf": file(sans | {b"hmtx": sans[b"hmtx"][:8]}),
        # Glyph 3's offset above the next.
        "loca-descending.ttf": file(
            sans | {b"loca": loca[:12] + struct.pack(">I", 0x200) + loca[16:]}
        ),
        "loca-past.ttf": file(sans | {b"loca": loca[:-4] + struct.pack(">I", 0x10000)}),
        "name-unnamed.ttf": file(sans | {b"name": name(SLSANS, (1, 2, 4))}),
        "notdef-cut.ttf": composite(sans),
        "no-cmap.ttf": without(sans, b"cmap"),
        "no-head.ttf": without(sans, b"head"),
        "no-hhea.ttf": without(sans, b"hhea"),
        "no-hmtx.ttf": without(sans, b"hmtx"),
        "no-loca.ttf": without(sans, b"loca"),
        "no-maxp.ttf": without(sans, b"maxp"),
        "no-name.ttf": without(sans, b"name"),
        "no-outlines.ttf": without(sans, b"glyf", b"loca"),
        "table-past.ttf": past(whole, b"glyf"),
    }


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    sans = truetype(SLSANS)
    scripts = [*DRAWN, *((letter, 700, 500, 800) for letter in REFUSED)]
    found = {
        "cff.otf": file(compact(SLCFF)),
        # Its DICTs as short as can be: offsets of 5 bytes take more than its full stop.
        "cff-short.otf": file(
            compact(
                Font(
                    postscript="SLShort-Regular",
                    glyphs=[*LATIN[1:], (".", 60, 60, 160)],
                ),
                short=True,
            )
        ),
        "cid.otf": file(compact(SLCID, (10, 20, 30))),
        # Bit 8: no subsetting.
        "embedding-whole.ttf": file(
            truetype(Font(postscript="SLWhole-Regular", embedding=0x0100))
        ),
        "em.ttf": file(
            truetype(
                Font(
                    postscript="SLEm-Regular",
                    glyphs=[("A", 1024, 1536, 1100), ("B", 512, 1536, 640)],
                    em=2048,
                    ascender=1536,
                    descender=-512,
                )
            )
        ),
        "helvetica.ttf": file(
            truetype(
                Font(
                    postscript="Helvetica",
                    platforms=(1,),
                    glyphs=[("A", 500, 700, 500)],
                )
            )
        ),
        # Over 100,000 bytes, of a table no reader knows.
        "large.ttf": file(
            truetype(Font(postscript="SLLarge-Regular")) | {b"SLPD": bytes(100_000)}
        ),
        "sans.ttf": file(sans),
        # Another font of the same name.
        "sans-other.ttf": file(truetype(Font(postscript=SLSANS.postscript))),
        "scripts.ttf": file(
            truetype(Font(postscript="SLScripts-Regular", glyphs=scripts))
        ),
        "symbol.ttf": file(truetype(Font(postscript="SLSymbol-Regular", symbol=True))),
        # Preview and print embedding.
        "world.ttf": file(
            truetype(
                Font(
                    postscript="SLWorld-Regular",
                    glyphs=WORLD,
                    ascender=900,
                    descender=-300,
                    embedding=0x0004,
                )
            )
        ),
    }
    return {
        f"fonts/{at}": data for at, data in (found | refused() | malformed()).items()
    }
