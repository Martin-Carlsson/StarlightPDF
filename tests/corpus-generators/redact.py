"""Corpus files of tests/corpus/redact."""

import struct
from collections.abc import Collection, Iterable, Mapping, Sequence
from fractions import Fraction

import security
from pdf import BINARY, document, flate, stream

ID = "<000102030405060708090a0b0c0d0e0f>"
CATALOG = "<< /Type /Catalog /Pages 2 0 R >>"
TREE = "<< /Type /Pages /Kids [3 0 R] /Count 1 >>"


def content(data: bytes) -> bytes:
    """Return a stream object whose dictionary holds only /Length."""
    return stream("<< ", data)


def refs(numbers: Iterable[int]) -> str:
    """Return references to the objects `numbers`."""
    return " ".join(f"{n} 0 R" for n in numbers)


def page(rest: str) -> str:
    """Return a 200 by 200 page under object 2 with entries `rest`."""
    return f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] {rest} >>"


def type3(
    first: int,
    last: int,
    proc: int,
    *,
    glyph: str = "g",
    encoding: str = "",
) -> str:
    """Return a Type 3 font of codes `first` to `last`, each `glyph`, object `proc`."""
    n = last - first + 1
    return (
        "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1000 1000] "
        f"/FontMatrix [0.001 0 0 0.001 0 0] /FirstChar {first} /LastChar {last} "
        f"/Widths [{' '.join(['1000'] * n)}] /Encoding << {encoding}/Differences "
        f"[{first}{f' /{glyph}' * n}] >> /CharProcs << /{glyph} {proc} 0 R >> "
        "/Resources << >> >>"
    )


def encrypt(data: bytes, key: int) -> bytes:
    """Return `data` encrypted as Adobe Type 1 Font Format 7.1 specifies."""
    out = bytearray()
    for plain in data:
        cipher = plain ^ key >> 8
        out.append(cipher)
        key = ((cipher + key) * 52845 + 22719) & 0xFFFF
    return bytes(out)


def program(
    *,
    encoding: bytes = b"StandardEncoding",
    glyphs: Sequence[tuple[str, bytes]] = (("A", b"\xfa\x7c"),),
    sbw: Collection[str] = (),
) -> bytes:
    """Return the font file of SLTest, whose `glyphs`, names and advances, are squares.

    Each advance is a charstring number (Adobe Type 1 Font Format 6.2), given by hsbw,
    or by sbw for glyphs named in `sbw`.
    """
    clear = (
        b"%!PS-AdobeFont-1.0: SLTest 001\n12 dict begin\n/FontName /SLTest def\n"
        b"/PaintType 0 def\n/FontType 1 def\n"
        b"/FontMatrix [0.001 0 0 0.001 0 0] readonly def\n"
        b"/Encoding " + encoding + b" def\n/FontBBox {0 0 1000 1000} readonly def\n"
        b"currentdict end\ncurrentfile eexec\n"
    )
    # Four zero bytes, then: 0 1000 hsbw endchar.
    notdef = encrypt(b"\0\0\0\0\x8b\xfa\x7c\x0d\x0e", 4330)
    # 100 advance hsbw, or 100 0 advance 0 sbw; then
    # 0 vmoveto 800 hlineto 800 vlineto -800 hlineto closepath endchar
    squares = b""
    for glyph, advance in glyphs:
        width = (
            b"\xef\x8b" + advance + b"\x8b\x0c\x07"
            if glyph in sbw
            else b"\xef" + advance + b"\x0d"
        )
        square = encrypt(
            b"\0\0\0\0"
            + width
            + b"\x8b\x04\xf9\xb4\x06\xf9\xb4\x07\xfd\xb4\x06\x09\x0e",
            4330,
        )
        squares += f" ND\n/{glyph} {len(square)} RD ".encode() + square
    private = (
        b"\0\0\0\0dup /Private 9 dict dup begin\n"
        b"/RD{string currentfile exch readstring pop}executeonly def\n"
        b"/ND{noaccess def}executeonly def\n/NP{noaccess put}executeonly def\n"
        b"/BlueValues [] def\n/MinFeature{16 16} def\n/password 5839 def\n"
        b"/lenIV 4 def\n2 index /CharStrings "
        + f"{1 + len(glyphs)} dict dup begin\n/.notdef {len(notdef)} RD ".encode()
        + notdef
        + squares
        + b" ND\nend\nend\nreadonly put\nnoaccess put\n"
        b"dup/FontName get exch definefont pop\nmark currentfile closefile\n"
    )
    hexed = encrypt(private, 55665).hex()
    lines = "".join(hexed[i : i + 64] + "\n" for i in range(0, len(hexed), 64))
    zeros = "\n" + ("0" * 64 + "\n") * 8 + "cleartomark\n"
    return stream(
        f"<< /Length1 {len(clear)} /Length2 {len(lines)} /Length3 {len(zeros)} ",
        clear + lines.encode() + zeros.encode(),
    )


# Objects 5 to 7: an embedded Type 1 font.
SLTEST: list[str | bytes] = [
    (
        "<< /Type /Font /Subtype /Type1 /BaseFont /SLTest /FirstChar 32 /LastChar "
        f"122 /Widths [{' '.join(['1000'] * 91)}] /Encoding << /Differences "
        f"[65{' /A' * 26}] >> /FontDescriptor 6 0 R >>"
    ),
    (
        "<< /Type /FontDescriptor /FontName /SLTest /Flags 32 /FontBBox [0 0 1000 "
        "1000] /ItalicAngle 0 /Ascent 800 /Descent 0 /CapHeight 800 /StemV 80 "
        "/FontFile 7 0 R >>"
    ),
    program(),
]


def subtable(platform: int, characters: Sequence[int]) -> bytes:
    """Return a cmap subtable mapping `characters`, ascending, to glyph 1.

    Format 0 for `platform` 1, else 4 (ISO/IEC 14496-22, 5.2.1.3).
    """
    if platform == 1:
        return struct.pack(">3H", 0, 262, 0) + bytes(
            c in characters for c in range(256)
        )
    count = len(characters) + 1
    power = count.bit_length() - 1
    return struct.pack(
        f">7H{count}HH{count}H{count}h{count}H",
        *(4, 16 + 8 * count, 0, 2 * count),
        *(2 << power, power, 2 * count - (2 << power)),
        *(*characters, 0xFFFF, 0, *characters, 0xFFFF),
        *((1 - c + 0x8000) % 0x10000 - 0x8000 for c in characters),
        *(1, *[0] * count),
    )


def truetype(
    character: int = 0x41,
    *,
    metrics: int = 2,
    cmaps: Sequence[tuple[int, int, Sequence[int]]] = (),
    changed: Mapping[bytes, bytes] | None = None,
) -> bytes:
    """Return a TrueType program whose glyph 1, `character` in its cmap, is a square.

    Its `hmtx` holds `metrics`, 1 or 2, advances, each 1000 (ISO/IEC 14496-22, 5.2.4).
    `cmaps`, ascending, replaces its (3, 1) subtable: each a platform, an encoding and
    the characters of glyph 1.
    Tables in `changed` replace or join its own.
    """
    records, subtables = b"", b""
    cmaps = cmaps or [(3, 1, [character])]
    for platform, encoding, characters in cmaps:
        at = 4 + 8 * len(cmaps) + len(subtables)
        records += struct.pack(">2HI", platform, encoding, at)
        subtables += subtable(platform, characters)
    # One contour of four on-curve points: 100,0 100,800 900,800 900,0.
    square = struct.pack(
        ">5h2H4B8h",
        *(1, 100, 0, 900, 800, 3, 0, 1, 1, 1, 1),
        *(100, 0, 800, 0, 0, 800, 0, -800),
    )
    tables = {
        b"cmap": struct.pack(">2H", 0, len(cmaps)) + records + subtables,
        b"glyf": square + b"\0\0",
        b"head": struct.pack(
            ">4I2H16x4h2H3h",
            *(0x10000, 0x10000, 0, 0x5F0F3CF5, 3, 1000),
            *(100, 0, 900, 800, 0, 8, 2, 1, 0),
        ),
        b"hhea": struct.pack(
            ">I3hH3h3h8xhH", 0x10000, 800, 0, 0, 1000, 0, 100, 900, 1, 0, 0, 0, metrics
        ),
        # Left side bearings 0 and 100, after an advance or alone.
        b"hmtx": b"".join(
            struct.pack(">2H", 1000, side)
            if glyph < metrics
            else struct.pack(">H", side)
            for glyph, side in enumerate((0, 100))
        ),
        b"loca": struct.pack(">3I", 0, 0, len(square) + 2),
        b"maxp": struct.pack(">I14H", 0x10000, 2, 4, 1, 0, 0, 2, *[0] * 8),
        b"post": struct.pack(">2I2h5I", 0x30000, 0, 0, 0, 0, 0, 0, 0, 0),
    } | dict(changed or {})
    power = 1 << (len(tables).bit_length() - 1)
    out = struct.pack(
        ">I4H",
        0x10000,
        len(tables),
        16 * power,
        power.bit_length() - 1,
        16 * (len(tables) - power),
    )
    body = b""
    for tag, data in sorted(tables.items()):
        padded = data + b"\0" * (-len(data) % 4)
        words = range(0, len(padded), 4)
        total = sum(int.from_bytes(padded[i : i + 4]) for i in words) & 0xFFFFFFFF
        at = 12 + 16 * len(tables) + len(body)
        out += tag + struct.pack(">3I", total, at, len(data))
        body += padded
    return out + body


def type0(encoding: str, *, embedded: bool) -> list[str | bytes]:
    """Return objects 5 on: a Type 0 font of `encoding` whose glyphs are squares."""
    ttf = truetype()
    # CIDs 0 to 791 are glyph 1.
    gids = content(b"\0\1" * 792)
    cid = (
        "<< /Type /Font /Subtype /CIDFontType2 /BaseFont /SLTest /FontDescriptor 7 0 "
        "R /CIDSystemInfo << /Registry (Adobe) /Ordering (Japan1) /Supplement 2 >> "
        f"/DW 1000 /CIDToGIDMap {'9 0 R' if embedded else '/Identity'} >>"
    )
    return [
        (
            "<< /Type /Font /Subtype /Type0 /BaseFont /SLTest /Encoding "
            f"/{encoding} /DescendantFonts [6 0 R] >>"
        ),
        cid,
        (
            "<< /Type /FontDescriptor /FontName /SLTest /Flags 4 /FontBBox [0 0 1000 "
            "1000] /ItalicAngle 0 /Ascent 800 /Descent 0 /CapHeight 800 /StemV 80"
            f"{' /FontFile2 8 0 R' if embedded else ''} >>"
        ),
        *([stream(f"<< /Length1 {len(ttf)} ", ttf), gids] if embedded else []),
    ]


# Nonsymbolic, not fixed pitch, sans serif.
SANS = (
    "<< /Type /FontDescriptor /FontName /SLSans /Flags 32 /FontBBox [0 -200 1000 800] "
    "/ItalicAngle 0 /Ascent 800 /Descent -200 /CapHeight 700 /StemV 80 >>"
)
GLYPH = content(b"1000 0 0 0 1000 1000 d1 100 100 800 800 re f")
# Two pages, objects 3 and 4, of contents 5 and 6.
PAIR = "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>"
UPPER = f"/Encoding << /Differences [65{' /A' * 26}] >>"
LOWER = f"/Encoding << /Differences [97{' /A' * 26}] >>"
THOUSANDS = " ".join(["1000"] * 91)


def described(name: str, file: int) -> str:
    """Return the descriptor of the Type 1 font `name`, its program object `file`."""
    return (
        f"<< /Type /FontDescriptor /FontName /{name} /Flags 32 /FontBBox [0 0 1000 "
        "1000] /ItalicAngle 0 /Ascent 800 /Descent 0 /CapHeight 800 /StemV 80 "
        f"/FontFile {file} 0 R >>"
    )


def shown(text: bytes, font: bytes = b"F") -> bytes:
    """Return content showing `text` in `font` at 10 points from 20, 100."""
    return b"0 0 0 rg BT /%b 10 Tf 20 100 Td (%b) Tj ET" % (font, text)


def pair(resources: str, first: bytes, second: bytes) -> list[str | bytes]:
    """Return objects 1 to 6: pages of `resources` and contents `first`, `second`."""
    return [
        CATALOG,
        PAIR,
        page(f"/Resources << {resources} >> /Contents 5 0 R"),
        page(f"/Resources << {resources} >> /Contents 6 0 R"),
        content(first),
        content(second),
    ]


# Meshes of 32-bit coordinates over a Decode of [0 X] by [0 Y] and 16-bit DeviceRGB, on
# a grid of 4 by 4 cells, 40 wide, from 20 to 180 (ISO 32000-2:2020, 8.7.4.5.5 to
# 8.7.4.5.8). The vertex at about 100, 100 holds SECRET in its coordinates, HUESEC in
# its colour.
MESH_X, MESH_Y = "307.431588", "369.258508"
MESH_TOP = 2**32 - 1
MESH_SECRET = (0x53454352, 0x45540000)
MESH_HUE = (0x4855, 0x4553, 0x4543)
MESH_STEPS = (20, 60, 100, 140, 180)
# The rows of cells mesh_free writes as strips; those above, as fans.
MESH_STRIPS = 2
Vertex = tuple[tuple[int, int], tuple[int, int, int]]


def mesh_start(kind: int, rest: str = "/BitsPerFlag 8") -> str:
    """Return a mesh's dictionary to /Length."""
    return (
        f"<< /ShadingType {kind} /ColorSpace /DeviceRGB /BitsPerCoordinate 32 "
        f"/BitsPerComponent 16 {rest} /Decode [0 {MESH_X} 0 {MESH_Y} 0 1 0 1 0 1] "
    )


def mesh_place(x: Fraction, y: Fraction) -> tuple[int, int]:
    """Return the coordinates of the point `x`, `y`."""
    return (
        round(x * MESH_TOP / Fraction(MESH_X)),
        round(y * MESH_TOP / Fraction(MESH_Y)),
    )


def mesh_vertex(i: int, j: int) -> Vertex:
    """Return the grid's vertex `i` across, `j` up."""
    if (i, j) == (2, 2):
        return MESH_SECRET, MESH_HUE
    place = mesh_place(Fraction(MESH_STEPS[i]), Fraction(MESH_STEPS[j]))
    return place, (4000 + 12000 * i, 4000 + 12000 * j, 30000)


def mesh_free() -> bytes:
    """Return the data of a type 4 mesh of the grid's triangles.

    The lower two rows of cells are strips, each triangle after the first of flag 1; the
    upper two fans of two triangles a cell, the second of flag 2.
    """
    triangles: list[tuple[Vertex, Vertex, Vertex]] = []
    for j in range(4):
        low = [mesh_vertex(i, j) for i in range(5)]
        high = [mesh_vertex(i, j + 1) for i in range(5)]
        if j < MESH_STRIPS:
            strip = [vertex for pair in zip(low, high, strict=True) for vertex in pair]
            triangles.extend(
                (strip[k], strip[k + 1], strip[k + 2]) for k in range(len(strip) - 2)
            )
        else:
            for i in range(4):
                triangles.append((low[i], low[i + 1], high[i + 1]))
                triangles.append((low[i], high[i + 1], high[i]))
    out = bytearray()
    last: tuple[Vertex, Vertex, Vertex] | None = None
    for triangle in triangles:
        one, two, three = triangle
        items = [(0, vertex) for vertex in triangle]
        if last is not None:
            first, second, third = last
            if (one, two) == (second, third):
                items = [(1, three)]
            elif (one, two) == (first, third):
                items = [(2, three)]
        for flag, (place, colour) in items:
            out += struct.pack(">BII3H", flag, *place, *colour)
        last = triangle
    return bytes(out)


def mesh_lattice() -> bytes:
    """Return the data of a type 5 mesh of the grid, 5 vertices a row."""
    return b"".join(
        struct.pack(">II3H", *place, *colour)
        for j in range(5)
        for place, colour in (mesh_vertex(i, j) for i in range(5))
    )


def mesh_patches(*, tensor: bool) -> bytes:
    """Return the data of a type 6, or where `tensor` 7, mesh of a patch a cell.

    In each row of cells the second patch shares its first's edge 3, 1, 2 or 1 by the
    row, the rest edge 2 of the one before (8.7.4.5.7).
    """
    # Grid places of points 0, 3, 6 and 9 of a row's first patch, edge `first` at right.
    starts = {
        1: [(0, 1), (1, 1), (1, 0), (0, 0)],
        2: [(0, 0), (0, 1), (1, 1), (1, 0)],
        3: [(1, 1), (0, 1), (0, 0), (1, 0)],
    }
    out = bytearray()
    for j in range(4):
        first = (3, 1, 2, 1)[j]
        grid = starts[first]
        for i in range(4):
            flag = 0 if i == 0 else first if i == 1 else 2
            if flag:
                one, two = grid[flag], grid[(flag + 1) % 4]
                grid = [one, two, (i + 1, two[1]), (i + 1, one[1])]
            corners = [(a, j + b) for a, b in grid]
            points = mesh_net(corners)
            for at, (a, b) in zip((0, 3, 6, 9), corners, strict=True):
                points[at] = mesh_vertex(a, b)[0]
            explicit = points[4 if flag else 0 : 12] + (points[12:] if tensor else [])
            out += struct.pack(">B", flag)
            for place in explicit:
                out += struct.pack(">II", *place)
            for a, b in corners[2 if flag else 0 :]:
                out += struct.pack(">3H", *mesh_vertex(a, b)[1])
    return bytes(out)


def mesh_pages(
    kind: int, data: bytes, rest: str = "/BitsPerFlag 8"
) -> list[str | bytes]:
    """Return a file of two pages of a mesh each.

    The first paints it by sh, the second as a shading pattern filling the page.
    """
    return [
        CATALOG,
        PAIR,
        page("/Resources << /Shading << /Sh 7 0 R >> >> /Contents 5 0 R"),
        page("/Resources << /Pattern << /P 9 0 R >> >> /Contents 6 0 R"),
        content(b"/Sh sh"),
        content(b"/Pattern cs /P scn 0 0 200 200 re f"),
        stream(mesh_start(kind, rest), data),
        stream(mesh_start(kind, rest), data),
        "<< /Type /Pattern /PatternType 2 /Shading 8 0 R >>",
    ]


def mesh_net(corners: Sequence[tuple[int, int]]) -> list[tuple[int, int]]:
    """Return a straight-edged patch's 16 points in the stream's order.

    `corners` are the grid places of points 0, 3, 6 and 9; the rest lie at thirds, the
    inner ones as the corners mix (8.7.4.5.7, 8.7.4.5.8).
    """
    c0, c3, c6, c9 = (
        (Fraction(MESH_STEPS[a]), Fraction(MESH_STEPS[b])) for a, b in corners
    )
    # The place along u and v of each point, in the stream's order.
    net = [
        (0, 0), (0, 1), (0, 2), (0, 3), (1, 3), (2, 3), (3, 3), (3, 2),
        (3, 1), (3, 0), (2, 0), (1, 0), (1, 1), (1, 2), (2, 2), (2, 1),
    ]  # fmt: skip
    points = []
    for u, v in net:
        a, b = Fraction(u, 3), Fraction(v, 3)
        x, y = (
            (1 - a) * (1 - b) * p0 + (1 - a) * b * p3 + a * b * p6 + a * (1 - b) * p9
            for p0, p3, p6, p9 in zip(c0, c3, c6, c9, strict=True)
        )
        points.append(mesh_place(x, y))
    return points


def mesh_hue(word: bytes) -> tuple[int, int, int]:
    """Return the colour whose 16-bit components spell the 6 bytes `word`."""
    first, second, third = (int.from_bytes(word[at : at + 2]) for at in (0, 2, 4))
    return first, second, third


def mesh_triangle(corners: Sequence[tuple[int, int]], word: bytes) -> bytes:
    """Return a type 4 triangle of flag 0 at the places `corners`, coloured `word`."""
    return b"".join(
        struct.pack(">BII3H", 0, *mesh_place(Fraction(x), Fraction(y)), *mesh_hue(word))
        for x, y in corners
    )


def mesh_predicted(data: bytes) -> bytes:
    """Return `data`, rows of a type 4 item, PNG Up predicted but rows holding HUESEC.

    Those stay of predictor None, so HUESEC and SECRET show once inflated (7.4.4.4).
    """
    width = 15
    out = bytearray()
    above = bytes(width)
    for start in range(0, len(data), width):
        row = data[start : start + width]
        if struct.pack(">3H", *MESH_HUE) in row:
            out += b"\0" + row
        else:
            out += b"\2" + bytes((a - b) % 256 for a, b in zip(row, above, strict=True))
        above = row
    return bytes(out)


def mesh_curved() -> bytes:
    """Return a type 6 mesh of a curved patch, BULGED, and a straight one, PLAINP.

    BULGED's 12 points lie left of 80, yet its surface's middle is at 90, 100, under a
    mark at 80, 80, 40, 40: its implied inner points reach there (8.7.4.5.7).
    """
    # Points 0 to 11 in the stream's order: corners 0, 3, 6, 9; the rest pull right.
    # The mark's left edge.
    mark_left = 80
    edge = [
        (20, 60), (70, 87), (70, 113), (20, 140), (70, 140), (70, 140),
        (40, 140), (70, 113), (70, 87), (40, 60), (70, 60), (70, 60),
    ]  # fmt: skip

    def mid(a: int, b: int, c: int, d: int) -> Fraction:
        """Return the middle of the cubic of `a` to `d`."""
        return Fraction(a + 3 * b + 3 * c + d, 8)

    # S(1/2, 1/2): the sides' middles less the corners' mix (8.7.4.5.7).
    sides = [(0, 1, 2, 3), (3, 4, 5, 6), (9, 8, 7, 6), (0, 11, 10, 9)]
    centre = [
        sum(mid(*(edge[i][axis] for i in side)) for side in sides) / 2
        - Fraction(sum(edge[i][axis] for i in (0, 3, 6, 9)), 4)
        for axis in (0, 1)
    ]
    if max(x for x, _ in edge) >= mark_left or centre != [90, 100]:
        raise ValueError(centre)
    out = bytearray(b"\0")
    for x, y in edge:
        out += struct.pack(">II", *mesh_place(Fraction(x), Fraction(y)))
    out += struct.pack(">3H", *mesh_hue(b"BULGED")) * 4
    out += b"\0"
    for place in mesh_net([(3, 0), (3, 1), (4, 1), (4, 0)])[:12]:
        out += struct.pack(">II", *place)
    out += struct.pack(">3H", *mesh_hue(b"PLAINP")) * 4
    return bytes(out)


def mesh_far() -> bytes:
    """Return a type 4 mesh of one thin triangle, FARAWY, for a CTM of 10000.

    It runs from 90, 0 up past 2 to the 31, crossing 91, 100, under a mark at 80, 80,
    40, 40; with its far corners clamped to the fixed-point range it would run to 190,
    100 instead, missing the mark.
    """
    top = 2**32 - 1
    corners = [
        (Fraction(9, 1000), Fraction(0)),
        (Fraction(220_000), Fraction(22_000_000)),
        (Fraction(220_000), Fraction(23_000_000)),
    ]
    return b"".join(
        struct.pack(
            ">BII3H",
            0,
            round(x * top / 300_000),
            round(y * top / 30_000_000),
            *mesh_hue(b"FARAWY"),
        )
        for x, y in corners
    )


def mesh_encrypted() -> bytes:
    """Return mesh-free.pdf's first page RC4-encrypted, user password user (7.6.2)."""
    bodies: list[str | bytes] = [
        CATALOG,
        TREE,
        page("/Resources << /Shading << /Sh 5 0 R >> >> /Contents 4 0 R"),
    ]
    for number, (start, data) in enumerate(
        [("<< ", b"/Sh sh"), (mesh_start(4), mesh_free())], 4
    ):
        key = security.md5(security.file_key() + number.to_bytes(3, "little") + b"\0\0")
        bodies.append(stream(start, security.rc4(key, data)))
    return security.encrypted(3, "", bodies)


# 20 by 20 redaction marks, 14 wide, on a 320 by 320 page.
GRID = " ".join(
    f"<< /Type /Annot /Subtype /Redact /Rect [{x} {y} {x + 14} {y + 14}] >>"
    for y in range(1, 320, 16)
    for x in range(1, 320, 16)
)


def gap_glyph(width: int) -> bytes:
    """Return a glyph procedure of advance `width`: a box within it."""
    return content(b"%d 0 5 0 %d 80 d1 5 0 %d 80 re f" % (width, width - 5, width - 10))


# Codes A to F of font F, 30, 50, 70, 90, 110 and 130 hundredths wide; F is a space.
GAP_WIDTHS = range(30, 131, 20)
# Each page's content streams. Font V is vertical, its glyphs 1000 long; X shows text.
GAPS: list[list[bytes]] = [
    [b"BT /F 10 Tf 20 100 Td (ABCDE) Tj ET"],
    [b"BT /F 10 Tf 20 100 Td (C) Tj () Tj (D) Tj [] TJ (E) Tj ET"],
    [b"BT /F 10 Tf 20 100 Td (ABCDEAB) Tj ET"],
    [b"BT /F 10 Tf 20 100 Td (AB) Tj (C) Tj (D) Tj (EAB) Tj ET"],
    [b"BT /F 10 Tf 20 100 Td (C) Tj /F 5 Tf 200 Tz (D) Tj [100 (E) -50 (AB)] TJ ET"],
    [b"BT /F 10 Tf 20 100 Td [(AB) -100 (C) -200 (DE) -300 (A) -400 (B)] TJ ET"],
    [b"BT /F 10 Tf 20 100 Td [(AB) -100 (C) -200 (DE) 2700] TJ [2900] TJ ET"],
    [b"BT /F 10 Tf 12 TL 20 124 Td (C) ' 1 2 (DE) \" (AB) ' ET"],
    [b'BT /F 10 Tf 12 TL 20 112 Td 1 2 (CAB) " ET'],
    [
        (
            b"BT /F 10 Tf 12 TL 20 160 Td (C) Tj 0 -12 Td (C) Tj 0 -12 TD (C) Tj "
            b"T* (C) Tj 1 0 0 1 20 100 Tm (AB) Tj ET"
        )
    ],
    [b"BT /F 0 Tf 2 Tc 20 100 Td (CDE) Tj ET"],
    [b"BT /F 0 Tf 2 Tc 20 100 Td (CD) Tj (E) Tj /F 10 Tf 0 Tc (AB) Tj ET"],
    [b"BT /V 10 Tf 100 180 Td <00010002000300040005> Tj ET"],
    [b"BT /V 10 Tf 100 180 Td <0001000200030004> Tj <0005> Tj ET"],
    [b"BT /F 10 Tf 20 100 Td (C) Tj /V 10 Tf <0001> Tj /F 10 Tf (AB) Tj ET"],
    [b"BT /V 10 Tf 100 180 Td <000100> Tj ET"],
    [b"BT /F 10 Tf 20 100 Td (C) Tj", b"(AB) Tj ET"],
    [b"/X Do"],
    [b"BT /F 0 Tf 2 Tc 20 100 Td (ABCDE) Tj ET"],
    [b"BT /F 0 Tf 2 Tc 20 100 Td (C) Tj /F 10 Tf (D) Tj (AB) Tj ET"],
    [b"BT /F 10 Tf 20 100 Td (C) Tj /N 10 Tf [-500] TJ /F 10 Tf (AB) Tj ET"],
    [
        (
            b"BT /F 10 Tf 20 100 Td (AB) Tj 8 0 Td (C) Tj 7 0 Td (D) Tj 9 0 Td (E) Tj "
            b"11 0 Td (AB) Tj 0 -20 Td (A) Tj ET"
        )
    ],
    [
        (
            b"BT /F 10 Tf 2 0 0 1 20 100 Tm (C) Tj 2 0 0 1 34 100 Tm (D) Tj 9 -20 Td "
            b"(AB) Tj 5 -20 Td (B) Tj ET"
        )
    ],
    [
        (
            b"BT /F 10 Tf 20 180 Td 0 -20 TD (C) Tj T* (C) Tj 0 -20 TD (AB) Tj "
            b"T* (B) ' ET BT /F 10 Tf 60 100 Td T* (A) Tj ET"
        )
    ],
    [b"BT /F 10 Tf 20 180 Td 0 -20 TD (C) Tj ET /Y Do"],
    [
        (
            b"BT /F 10 Tf 20 100 Td (C) Tj (F) Tj 20 0 Td (D) Tj [(F) -90 (F)] TJ ET "
            b"BT /F 10 Tf 20 60 Td (CFAB) Tj ET"
        )
    ],
    [b"BT /V 10 Tf 100 180 Td <00010318> Tj ET"],
    [b"BT /H 10 Tf 20 100 Td (A ) Tj ET"],
    [b"BT /F 10 Tf 12 TL 20 124 Td (C) Tj (FAB) ' ET"],
    [b"BT /F 10 Tf 12 TL 20 124 Td (C) Tj (F) ' (AB) Tj ET"],
    [b"BT /F 10 Tf 20 180 Td 0 -20 TD q (CB) Tj Q T* (AB) Tj ET"],
]


# What else removed text leaves; page 19's glyph shows text by the leading.
STATES: list[list[bytes]] = [
    [
        (
            b"q 1 0 0 1 28 100 cm BT /F 10 Tf (CD) Tj ET Q q 1 0 0 1 44 100 cm BT /F "
            b"10 Tf (E) Tj ET Q q 1 0 0 1 20 60 cm BT /F 10 Tf (AB) Tj ET Q"
        )
    ],
    [b"BT /F 10 Tf 1 Tc 20 100 Td (C) Tj ET 0 1 0 rg BT 2 Tc 28 100 Td (D) Tj ET"],
    [
        (
            b"BT /F 10 Tf 20 100 Td (C) Tj 1 0 0 rg /F 5 Tf 90 Tz 1 Tc (D) Tj 0 1 0 "
            b"rg /F 8 Tf 110 Tz 2 Tc (E) Tj 0 0 1 rg /F 10 Tf 100 Tz 0 Tc (AB) Tj ET"
        )
    ],
    [
        (
            b"BT /F 10 Tf 20 100 Td 1 g (C) Tj /DeviceRGB cs 1 0 0 sc (D) Tj 0 1 0 sc "
            b"0.5 G (E) Tj /DeviceCMYK CS 0 0 0 1 SC 0 0 1 RG (AB) Tj ET"
        )
    ],
    [
        (
            b"/P <</MCID 0>> BDC BT /F 10 Tf 20 100 Td (C) Tj ET EMC /Span BMC BT 27 "
            b"100 Td (D) Tj ET EMC q /Span <</MCID 1>> BDC 1 0 0 1 36 100 cm BT (E) "
            b"Tj ET EMC Q BT /F 10 Tf 20 60 Td (AB) Tj ET"
        )
    ],
    [
        (
            b"/Artifact <</Type /Pagination /BBox [28 100 44.125 108]>> BDC BT /F 10 "
            b"Tf 20 100 Td (ABCD) Tj ET EMC"
        )
    ],
    [b"/Artifact /P BDC BT /F 10 Tf 20 100 Td (ABCD) Tj ET EMC"],
    [
        (
            b"q 1 0 0 1 28 100 cm BT /F 10 Tf (CD) Tj ET 1 0 0 1 16 0 cm BT (E) Tj ET "
            b"1 0 0 1 -24 -40 cm BT (AB) Tj ET Q"
        )
    ],
    [b"BT /F 10 Tf 1 Tc 20 100 Td (C) Tj /G gs 2 Tc (D) Tj 3 Tc 0 Tc (AB) Tj ET"],
    [b"BT /F 10 Tf 20 100 Td [(AB) -80] TJ (C) Tj ET"],
    [b"BT /F 10 Tf 20 100 Td [(AB) -80] TJ (C) Tj (AB) Tj ET"],
    [b"BT /F 10 Tf 20 100 Td (C) Tj 9 0 Td BT 9 0 Td (D) Tj 9 0 Td (AB) Tj ET"],
    [
        (
            b"q 1 0 0 1 28 100 cm BT /F 10 Tf (C) Tj ET Q q 1 0 0 1 35 100 cm BT /F "
            b"10 Tf (F) Tj ET Q BT /F 10 Tf 48 100 Td (AB) Tj ET"
        )
    ],
    [b"BT /F 10 Tf 28 100 Td (C) Tj ET BT 35 100 Td (F) Tj ET BT 48 100 Td (AB) Tj ET"],
    [b'BT /F 10 Tf 12 TL 20 112 Td 1 2 (C) " 3 4 (D) " 0 0 (AB) " ET'],
    [
        (
            b"q 20 0 0 10 28 100 cm BI /W 1 /H 1 /BPC 8 /CS /G ID x EI Q q 1 0 0 1 28 "
            b"100 cm 0 0 10 10 re f Q BT /F 10 Tf 20 60 Td (AB) Tj ET"
        )
    ],
    [b"q 1 0 0 1 8 0 cm /X Do Q BT /F 10 Tf 20 60 Td (AB) Tj ET"],
    [
        (
            b"q BT /F 10 Tf 20 100 Td (AB) Tj 1 Tc (C) Tj 2 Tc (D) Tj ET Q BT /F 10 "
            b"Tf 20 60 Td (AB) Tj ET"
        )
    ],
    [b"BT /F 10 Tf 3 Tc 20 100 Td (C) Tj ET BT 20 60 Td (AB) Tj ET"],
    [b"BT /F 10 Tf 20 180 Td 0 -20 TD (C) Tj ET BT /T 10 Tf 20 60 Td (A) Tj ET"],
    [
        (
            b"/Artifact /P BDC BT /F 10 Tf 20 100 Td (C) Tj ET EMC /Artifact /P "
            b"BDC BT 30 100 Td (C) Tj ET EMC /Artifact /P BDC BT 40 100 Td (C) Tj "
            b"ET EMC BT 20 60 Td (AB) Tj ET"
        )
    ],
    [
        (
            b"q /M gs BT /F 10 Tf 20 100 Td (C) Tj ET Q q /M gs BT /F 10 Tf 30 100 "
            b"Td (C) Tj ET Q /M gs BT /F 10 Tf 20 60 Td (AB) Tj ET"
        )
    ],
    [b"BT /F 9.96 Tf 20 100 Td (AEAB) Tj ET"],
    [
        (
            b"BT /F 10 Tf 20 100 Td (AB) Tj 14.1 0 Td (C) Tj 14.1 0 Td (C) Tj 12.8 "
            b"0 Td (AB) Tj ET"
        )
    ],
    [
        (
            b"BT /F 10 Tf 20 100 Td (AB) Tj ET 1 0 0 1 14.1 0 cm BT 20 100 Td (C) "
            b"Tj ET 1 0 0 1 14.1 0 cm BT 20 100 Td (C) Tj ET 1 0 0 1 12.8 0 cm BT "
            b"20 100 Td (AB) Tj ET"
        )
    ],
    [
        (
            b"BT /F 10 Tf 20 100 Td (C) Tj (F) Tj ET BT 40 100 Td (C) Tj (F) Tj ET "
            b"BT 60 100 Td (C) Tj (F) Tj ET"
        )
    ],
    [
        (
            b"BT /F 10 Tf 20 100 Td (AB) Tj 100 0 Td (CF) Tj ET BT /F 10 Tf 28 100 "
            b"Td (DE) Tj ET"
        )
    ],
    [b"BT /F 10 Tf 20 100 Td (AFBCFA) Tj ET"],
    [b"BT /F 10 Tf 20 100 Td (CFCFA) Tj ET"],
    [
        (
            b"0 1 0 rg BT /F 10 Tf 20 100 Td (C) Tj ET q 1 0 0 rg BT 20 60 Td (AB) "
            b"Tj ET Q BT 20 40 Td (AB) Tj ET"
        )
    ],
    [
        (
            b"BT /F 10 Tf 20 100 Td (C) Tj ET 1 0 0 1 60 0 cm 0 50 20 20 re W n 1 "
            b"0 0 1 -60 0 cm BT 60 60 Td (AB) Tj ET"
        )
    ],
    [
        (
            b"q 1 0 0 1 20 100 cm (C) Tj Q q 1 0 0 1 20 100 cm (C) Zz Q BT /F 10 "
            b"Tf 20 60 Td (AB) Tj ET"
        )
    ],
    [
        (
            b"2 w 20 100 5 5 re f 3 w 0 J 30 100 5 5 re f 1 J [1] 0 d 1 w 0 j 2 M "
            b"1 i /Perceptual ri 40 100 5 5 re f 4 w 2 M 20 60 20 20 re S"
        )
    ],
    [
        (
            b"BT /V 10 Tf 100 180 Td <0001> Tj /F 10 Tf (C) Tj /F 0 Tf 2 Tc (A) Tj "
            b"/F 10 Tf 0 Tc (AB) Tj ET"
        )
    ],
]


def wide(text: str) -> bytes:
    """Return `text` as a string of two-byte codes."""
    return b"<" + text.encode("utf-16-be").hex().encode() + b">"


JANE, DOE, INVOICE = wide("Jane"), wide("Doe"), wide("Invoice")
# A space whose marked content gives other text for it, and for what comes after.
REPLACED = (
    b"BT 3 Tr /O 10 Tf 20 100 Td " + JANE + b" Tj "
    b"/Span <</ActualText ( Doe)>> BDC <0020> Tj " + DOE + b" Tj EMC ET"
)
# As a scan's text: font O has no outlines and Unicode values for codes 32 to 126.
INVISIBLE: list[list[bytes]] = [
    [
        b"BT 3 Tr /O 10 Tf 20 160 Td " + JANE + b" Tj ET BT /O 10 Tf 20 100 Td ",
        INVOICE + b" Tj ET BT /H 10 Tf 0 Tr 20 40 Td (Page) Tj ET",
    ],
    [
        b"BT 3 Tr /O 10 Tf 20 100 Td " + JANE + b" Tj <0020> Tj " + INVOICE,
        b"Tj ET BT 20 60 Td " + JANE + b" Tj <0020> Tj ET",
    ],
    [
        b"BT 3 Tr /H 10 Tf 20 100 Td (Jane) Tj ( ) Tj (Invoice) Tj ET ",
        b"BT 20 60 Td (Jane) Tj ( ) Tj ET",
    ],
    [b"BT 3 Tr /O 10 Tf 20 100 Td " + JANE + b" Tj <0100> Tj ET"],
    [
        b"BT 3 Tr /O 10 Tf 20 100 Td " + JANE + b" Tj ET",
        b"/Span <</ActualText ( )>> BDC BT 20 60 Td <0020> Tj ET EMC",
        b"/Span <</ActualText (Invoice)>> BDC BT 20 40 Td <0020> Tj ET EMC",
    ],
    [REPLACED],
    [REPLACED.replace(b"EMC", b"<0020> Tj " + INVOICE + b" Tj EMC")],
    [b"/Z Do"],
]


def spelled(first: int, last: int, text: int) -> bytes:
    """Return a ToUnicode CMap of codes `first` to `last`, from `text` on (9.10.3)."""
    return content(
        b"/CIDInit /ProcSet findresource begin 12 dict begin begincmap\n"
        b"/CIDSystemInfo << /Registry (SL) /Ordering (UCS) /Supplement 0 >> def\n"
        b"/CMapName /SL-UCS2 def /CMapType 2 def\n"
        b"1 begincodespacerange <0000> <FFFF> endcodespacerange\n"
        b"1 beginbfrange <%04X> <%04X> <%04X> endbfrange\n"
        % (first, last, text)
        + b"endcmap CMapName currentdict /CMap defineresource pop end end\n"
    )


def gaps(shown: list[list[bytes]]) -> list[str | bytes]:
    """Return the objects of a page each of `shown`."""
    glyphs = [gap_glyph(width) for width in GAP_WIDTHS[:-1]]
    glyphs.append(content(b"%d 0 d0" % GAP_WIDTHS[-1]))
    # After the catalog, page tree, forms X and Y, the fonts, their parts and a glyph.
    first = 21
    pages = first + len(glyphs)
    at = pages + len(shown)
    names = ("A", "B", "C", "D", "E", "space")
    procedures = " ".join(f"/{name} {first + n} 0 R" for n, name in enumerate(names))
    widths = " ".join(map(str, GAP_WIDTHS))
    resources = (
        "/Resources << /Font << /F 4 0 R /V 5 0 R /H 11 0 R /T 13 0 R "
        "/O 15 0 R >> /XObject << /X 3 0 R /Y 10 0 R /Z 20 0 R >> "
        "/ExtGState << /G << /LW 2 >> /M << "
        "/SMask << /S /Luminosity /G 3 0 R >> >> >> /Properties "
        "<< /P << /Type /Pagination /BBox [28 100 44.125 108] >> >> >>"
    )
    kids: list[str | bytes] = []
    contents: list[str | bytes] = []
    for streams in shown:
        held = refs(range(at + len(contents), at + len(contents) + len(streams)))
        kids.append(page(f"{resources} /Contents [{held}]"))
        contents += [content(data) for data in streams]
    return [
        CATALOG,
        f"<< /Type /Pages /Kids [{refs(range(pages, at))}] /Count {len(shown)} >>",
        stream(
            f"<< /Type /XObject /Subtype /Form /BBox [0 0 200 200] {resources} ",
            b"BT /F 10 Tf 20 100 Td (AB) Tj (CDE) Tj ET",
        ),
        (
            "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 0 0] /FontMatrix [0.01 0 0 "
            f"0.01 0 0] /FirstChar 65 /LastChar 70 /Widths [{widths}] "
            "/Encoding << /Differences [65 /A /B /C /D /E /space] >> /CharProcs << "
            f"{procedures} >> /Resources << >> >>"
        ),
        (
            "<< /Type /Font /Subtype /Type0 /BaseFont /SLTest /Encoding /Identity-V "
            "/DescendantFonts [6 0 R] /ToUnicode 19 0 R >>"
        ),
        *type0("Identity-V", embedded=True)[1:-1],
        # CID 792 is glyph 0, which is empty.
        content(b"\0\1" * 792 + b"\0\0"),
        # Its T* goes by the leading of what draws it.
        stream(
            f"<< /Type /XObject /Subtype /Form /BBox [0 0 200 200] {resources} ",
            b"BT /F 10 Tf 20 100 Td T* (AB) Tj ET",
        ),
        (
            "<< /Type /Font /Subtype /Type1 /BaseFont /SLSans /FirstChar 32 /LastChar "
            f"122 /Widths [{' '.join(['500'] * 91)}] /Encoding /WinAnsiEncoding "
            "/FontDescriptor 12 0 R >>"
        ),
        SANS,
        (
            "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 0 0] /FontMatrix [0.01 0 0 "
            "0.01 0 0] /FirstChar 65 /LastChar 65 /Widths [100] /Encoding << "
            "/Differences [65 /A] >> /CharProcs << /A 14 0 R >> /Resources << /Font << "
            "/F 4 0 R >> >> >>"
        ),
        content(b"100 0 d0 BT /F 100 Tf 0 20 Td T* (A) Tj ET"),
        (
            "<< /Type /Font /Subtype /Type0 /BaseFont /SLTest /Encoding /Identity-H "
            "/DescendantFonts [16 0 R] /ToUnicode 18 0 R >>"
        ),
        (
            "<< /Type /Font /Subtype /CIDFontType2 /BaseFont /SLTest /FontDescriptor 7 "
            "0 R /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) "
            "/Supplement 0 >> /DW 500 /CIDToGIDMap 17 0 R >>"
        ),
        content(b"\0\0" * 257),
        spelled(0x20, 0x7E, 0x20),
        # CID 792 is a space.
        spelled(792, 792, 0x20),
        stream(
            f"<< /Type /XObject /Subtype /Form /BBox [0 0 200 200] {resources} ",
            REPLACED,
        ),
        *glyphs,
        *kids,
        *contents,
    ]


# Painted squares around strings an unknown operator, one in BX/EX, and q take (7.8.2).
UNKNOWN = (
    b"0 0 1 rg 100 100 50 50 re f (SECRETU) Zz BX (SECRETX) Zy EX (SECRETS) q Q "
    b"0 1 0 rg 10 10 20 20 re f"
)

# These have no binary comment after the header.
PLAIN = {
    "redact/annotations-direct-marked.pdf",
    "redact/annotations-direct.pdf",
    "redact/annotations-reply-page.pdf",
    "redact/content-not-stream.pdf",
    "redact/content-replaced.pdf",
    "redact/content-split.pdf",
    "redact/content-start.pdf",
    "redact/graphics-mask-damaged.pdf",
    "redact/image-short.pdf",
    "redact/operator-malformed.pdf",
    "redact/pages-count-low.pdf",
    "redact/pages-dag.pdf",
    "redact/properties-inherited.pdf",
    "redact/properties-named-elsewhere.pdf",
    "redact/properties-optional-untyped.pdf",
    "redact/properties-optional.pdf",
    "redact/properties-shared.pdf",
    "redact/properties-stream.pdf",
    "redact/structure-no-limits.pdf",
    "redact/text-show-malformed.pdf",
    "redact/xobject-untyped.pdf",
}

# These end at %%EOF, without a line end.
UNENDED = {
    "redact/image-mask-shared.pdf",
    "redact/resources-form-elsewhere.pdf",
    "redact/resources-form-inline.pdf",
    "redact/resources-mask-elsewhere.pdf",
    "redact/resources-unused.pdf",
    "redact/text-type3-procedure.pdf",
}

FILES: dict[str, list[str | bytes]] = {
    "redact/acroform-order.pdf": [
        (
            "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [6 0 R] /CO "
            "[6 0 R] >> >>"
        ),
        TREE,
        page("/Contents 4 0 R /Annots [5 0 R 6 0 R]"),
        content(b""),
        "<< /Type /Annot /Subtype /Redact /Rect [10 10 90 90] /P 3 0 R >>",
        (
            "<< /Type /Annot /Subtype /Widget /FT /Tx /T (f) /V "
            "(ORDERFIELDGONE) /Rect [20 20 80 40] /P 3 0 R >>"
        ),
    ],
    "redact/annotations-direct-marked.pdf": [
        CATALOG,
        TREE,
        page(
            "/Resources << >> /Contents 4 0 R /Annots [<< /Type /Annot /Subtype /Link "
            "/Rect [50 50 90 90] /Contents (LINKSECRET) >> << /Type /Annot /Subtype "
            "/Redact /Rect [40 40 100 100] /IC [0 0 0] >> << /Type /Annot /Subtype "
            "/Text /Rect [150 150 160 160] >>]"
        ),
        content(b"0 0 1 rg 60 60 20 20 re f"),
    ],
    "redact/annotations-direct.pdf": [
        CATALOG,
        TREE,
        page(
            "/Resources << >> /Contents 4 0 R /Annots [<< /Type /Annot /Subtype /Text "
            "/Rect [10 170 20 180] >> << /Type /Annot /Subtype /Text /Rect [25 170 35 "
            "180] >> << /Type /Annot /Subtype /Text /Rect [40 170 50 180] >>]"
        ),
        content(b""),
    ],
    "redact/annotations-linked.pdf": [
        CATALOG,
        TREE,
        page("/Contents 4 0 R /Annots [5 0 R 6 0 R 7 0 R 8 0 R]"),
        content(b""),
        (
            "<< /Type /Annot /Subtype /Text /Rect [20 20 40 40] /Contents "
            "(REPLIEDSECRET) /P 3 0 R >>"
        ),
        (
            "<< /Type /Annot /Subtype /Text /Rect [150 150 170 170] /IRT 5 0 R "
            "/Contents (REPLYKEPT) /P 3 0 R >>"
        ),
        (
            "<< /Type /Annot /Subtype /Text /Rect [150 20 170 40] /Popup 8 0 R "
            "/P 3 0 R >>"
        ),
        (
            "<< /Type /Annot /Subtype /Popup /Rect [20 100 60 140] /Parent 7 0 "
            "R /Contents (POPUPSECRET) /P 3 0 R >>"
        ),
    ],
    "redact/annotations-no-rotate.pdf": [
        CATALOG,
        "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 200 200] >>",
        "<< /Type /Page /Parent 2 0 R /Rotate 90 /Contents 4 0 R /Annots [5 0 R] >>",
        content(b""),
        (
            "<< /Type /Annot /Subtype /Square /F 16 /Rect [100 100 140 120] "
            "/AP << /N 6 0 R >> >>"
        ),
        stream(
            "<< /Type /XObject /Subtype /Form /BBox [0 0 40 20] ",
            b"0 0 1 rg 0 0 40 20 re f",
        ),
    ],
    "redact/annotations-popup-structure.pdf": [
        (
            "<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 9 0 R /MarkInfo << "
            "/Marked true >> >>"
        ),
        TREE,
        page("/Contents 4 0 R /Annots [5 0 R 6 0 R 7 0 R]"),
        stream(
            "<<  ",
            b"",
        ),
        "<< /Type /Annot /Subtype /Text /Rect [20 20 40 40] /Popup 6 0 R /P 3 0 R >>",
        (
            "<< /Type /Annot /Subtype /Popup /Rect [120 120 180 180] /Parent 5 "
            "0 R /StructParent 0 /P 3 0 R >>"
        ),
        "<< /Type /Annot /Subtype /Redact /Rect [10 10 50 50] >>",
        (
            "<< /Type /StructElem /S /Annot /P 9 0 R /Pg 3 0 R /K << /Type "
            "/OBJR /Obj 6 0 R >> /Alt (POPUPALTGONE) >>"
        ),
        (
            "<< /Type /StructTreeRoot /K 8 0 R /ParentTree 10 0 R "
            "/ParentTreeNextKey 1 >>"
        ),
        "<< /Nums [0 8 0 R] >>",
    ],
    "redact/annotations-references.pdf": [
        "<< /Type /Catalog /Pages 2 0 R /Rect [0 0 1 1] >>",
        TREE,
        page(
            "/Resources << /Font << /F 5 0 R >> >> /Contents 4 0 R /Annots [6 0 R 7 0 "
            "R 1 0 R 9 0 R]"
        ),
        stream(
            "<<  ",
            b"0 0 0 rg BT /F 10 Tf 20 20 Td (KEEP) Tj ET",
        ),
        type3(65, 90, 8),
        "<< /Type /Annot /Subtype /Widget /Rect [100 100 120 120] /Parent 5 1 R >>",
        "<< /Type /Annot /Subtype /Text /Rect [100 130 120 150] /Popup 1 0 R >>",
        stream(
            "<<  ",
            b"1000 0 0 0 1000 1000 d1 100 100 800 800 re f",
        ),
        "<< /Type /Annot /Subtype /Redact /Rect [90 90 190 190] >>",
    ],
    "redact/annotations-reply-page.pdf": [
        CATALOG,
        "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>",
        page("/Contents 5 0 R /Annots [6 0 R]"),
        page("/Contents 5 0 R /Annots [7 0 R]"),
        content(b""),
        (
            "<< /Type /Annot /Subtype /Text /Rect [20 20 40 40] /Contents "
            "(REPLIEDONOTHERPAGE) /P 3 0 R >>"
        ),
        (
            "<< /Type /Annot /Subtype /Text /Rect [150 150 170 170] /IRT 6 0 R "
            "/Contents (REPLYKEPT) /P 4 0 R >>"
        ),
    ],
    "redact/annotations.pdf": [
        "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [10 0 R] >> >>",
        "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>",
        page(
            "/Resources << >> /Contents 5 0 R /Annots [7 0 R 8 0 R 9 0 R 10 0 R 11 0 R "
            "12 0 R] /Thumb 13 0 R"
        ),
        page("/Resources << >> /Contents 6 0 R /Thumb 14 0 R"),
        content(b"0 0 1 rg 10 150 30 30 re f"),
        content(b"0 0 1 rg 10 10 30 30 re f"),
        (
            "<< /Type /Annot /Subtype /Link /Rect [60 110 90 130] /Border [0 0 "
            "0] /A << /S /URI /URI (http://example.invalid/LINKURIGONE) >> /P "
            "3 0 R >>"
        ),
        (
            "<< /Type /Annot /Subtype /Text /Rect [120 160 140 180] /Contents "
            "(NOTEMEETSGONE) /Popup 9 0 R /P 3 0 R >>"
        ),
        (
            "<< /Type /Annot /Subtype /Popup /Rect [150 20 190 60] /Parent 8 0 "
            "R /P 3 0 R >>"
        ),
        (
            "<< /Type /Annot /Subtype /Widget /FT /Tx /T (field) /V "
            "(FIELDVALUEGONE) /Rect [100 90 140 110] /P 3 0 R >>"
        ),
        (
            "<< /Type /Annot /Subtype /Text /Rect [10 10 30 30] /Contents "
            "(FARNOTEKEPT) /P 3 0 R >>"
        ),
        "<< /Type /Annot /Subtype /Redact /Rect [50 100 150 180] /P 3 0 R >>",
        stream(
            ("<< /Width 9 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8 "),
            b"THUMBZERO",
        ),
        stream(
            ("<< /Width 9 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8 "),
            b"THUMBONEX",
        ),
    ],
    "redact/composite-not-embedded.pdf": [
        CATALOG,
        TREE,
        page("/Resources << /Font << /F 5 0 R >> >> /Contents 4 0 R"),
        content(b"0 0 0 rg BT /F 10 Tf 20 100 Td <00410042> Tj ET"),
        *type0("Identity-H", embedded=False),
    ],
    "redact/content-not-stream.pdf": [
        CATALOG,
        "<< /Type /Pages /Kids [3 0 R 5 0 R] /Count 2 /MediaBox [0 0 100 100] >>",
        "<< /Type /Page /Parent 2 0 R /Contents [3 0 R 4 0 R 5 0 R 7 0 R] >>",
        content(b"0 0 1 rg 20 20 20 20 re f 60 60 20 20 re f"),
        "<< /Type /Page /Parent 2 0 R /Contents 6 0 R /Resources 7 0 R >>",
        content(b"/GS gs 0 1 0 rg 60 60 20 20 re f"),
        "<< /ExtGState << /GS << /CA 0.5 /ca 0.5 >> >> >>",
    ],
    "redact/content-replaced.pdf": [
        CATALOG,
        (
            "<< /Type /Pages /Kids [3 0 R 5 0 R 7 0 R] /Count 3 /MediaBox [0 0 "
            "100 100] >>"
        ),
        (
            "<< /Type /Page /Parent 2 0 R /Contents 4 0 R /PieceInfo << /App "
            "<< /LastModified (D:20260101000000Z) /Private 4 0 R >> >> >>"
        ),
        stream(
            "<<  ",
            (b"/Span << /ActualText (PIECESECRET1) >> BDC 20 20 20 20 re f EMC"),
        ),
        "<< /Type /Page /Parent 2 0 R /Contents 6 0 R >>",
        stream(
            "<<  ",
            (b"/Span << /ActualText (SHAREDCONTENT1) >> BDC 20 20 20 20 re f EMC"),
        ),
        "<< /Type /Page /Parent 2 0 R /Contents 6 0 R >>",
    ],
    "redact/content-split.pdf": [
        CATALOG,
        "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 100 100] >>",
        "<< /Type /Page /Parent 2 0 R /Contents [4 0 R 5 0 R 6 0 R] >>",
        content(b"0 0 1 rg 20 20"),
        content(b"20 20 re f"),
        content(b"60 60 20 20 re f"),
    ],
    "redact/content-start.pdf": [
        CATALOG,
        "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 100 100] >>",
        "<< /Type /Page /Parent 2 0 R /Contents [4 0 R 5 0 R] >>",
        content(b"0 0 1 rg\n% STREAMKEPT1"),
        content(b"20 20 20 20 re f 60 60 20 20 re f"),
    ],
    "redact/fallback-not-embedded.pdf": [
        CATALOG,
        TREE,
        page("/Resources << /Font << /F 5 0 R >> >> /Contents 4 0 R"),
        content(b"0 0 0 rg BT /F 10 Tf 20 100 Td (SECRETKEEP) Tj ET"),
        (
            "<< /Type /Font /Subtype /TrueType /BaseFont /SLSans /FontDescriptor 6 0 R "
            f"/FirstChar 32 /LastChar 122 /Widths [{' '.join(['1000'] * 91)}] >>"
        ),
        SANS,
    ],
    "redact/fallback-without-widths.pdf": [
        CATALOG,
        TREE,
        page("/Resources << /Font << /F 5 0 R >> >> /Contents 4 0 R"),
        content(b"0 0 0 rg BT /F 10 Tf 20 100 Td (SECRETKEEP) Tj ET"),
        "<< /Type /Font /Subtype /TrueType /BaseFont /SLSans /FontDescriptor 6 0 R >>",
        SANS,
    ],
    "redact/form-operator-unknown.pdf": [
        CATALOG,
        TREE,
        page(
            "/Resources << /XObject << /Fm 5 0 R >> >> /Contents 4 0 R /Annots [6 0 R]"
        ),
        content(b"/Fm Do"),
        stream("<< /Type /XObject /Subtype /Form /BBox [0 0 200 200] ", UNKNOWN),
        "<< /Type /Annot /Subtype /Redact /Rect [95 45 155 105] >>",
    ],
    "redact/form-shared.pdf": [
        CATALOG,
        TREE,
        page("/Resources << /XObject << /Fm 7 0 R /Out 8 0 R >> >> /Contents 4 0 R"),
        content(
            b"q 1 0 0 1 20 150 cm /Fm Do Q q 1 0 0 1 20 80 cm /Fm Do Q "
            b"q 1 0 0 1 20 30 cm /Out Do Q"
        ),
        type3(32, 122, 6),
        GLYPH,
        stream(
            (
                "<< /Type /XObject /Subtype /Form /BBox [0 0 100 20] "
                "/Resources << /Font << /F 5 0 R >> >> "
            ),
            b"0 0 0 rg BT /F 10 Tf 0 5 Td (FORMKEPT) Tj ET",
        ),
        stream(
            (
                "<< /Type /XObject /Subtype /Form /BBox [0 0 150 30] "
                "/Resources << /XObject << /In 9 0 R >> >> "
            ),
            b"/In Do",
        ),
        stream(
            (
                "<< /Type /XObject /Subtype /Form /BBox [0 0 150 30] "
                "/Resources << /Font << /F 5 0 R >> >> "
            ),
            b"0 0 0 rg BT /F 10 Tf 0 5 Td (NESTEDHIDE) Tj ET",
        ),
    ],
    "redact/forms-many.pdf": [
        CATALOG,
        TREE,
        page("/Resources << /XObject << /F 5 0 R >> >> /Contents 4 0 R"),
        content(
            b"0 0 0 RG 1 0 0 1 8 100 cm\n" + b"1 0 0 1 0.0009765625 0 cm /F Do\n" * 1000
        ),
        stream("<< /Type /XObject /Subtype /Form /BBox [-1 -1 5 1] ", b"0 0 m 4 0 l S"),
    ],
    "redact/forms-tree.pdf": [
        CATALOG,
        TREE,
        page("/Resources << /XObject << /G 5 0 R >> >> /Contents 4 0 R"),
        content(b"0 0 0 RG /G Do"),
        *[
            stream(
                "<< /Type /XObject /Subtype /Form /BBox [0 0 200 200] "
                f"/Resources << /XObject << /G {n} 0 R >> >> ",
                b"/G Do /G Do",
            )
            for n in range(6, 18)
        ],
        stream(
            "<< /Type /XObject /Subtype /Form /BBox [0 0 200 200] ",
            b"20 100 m 180 100 l S",
        ),
    ],
    "redact/graphics-mask-damaged.pdf": [
        CATALOG,
        TREE,
        page("/Resources << /ExtGState << /G0 5 0 R >> >> /Contents 4 0 R"),
        content(b"/G0 gs 0 0 1 RG 20 20 m 180 20 l S 20 150 m 180 150 l S"),
        (
            "<< /Type /ExtGState /LW 8 /SMask << /Type /Mask /S /Luminosity /G "
            "6 0 R >> >>"
        ),
        stream(
            (
                "<< /Type /XObject /Subtype /Form /BBox [0 0 200 200] /Matrix "
                "[1 0 0] /Group << /S /Transparency /CS /DeviceRGB >> "
            ),
            b"1 1 1 rg 0 0 200 200 re f",
        ),
    ],
    "redact/image-dct.pdf": [
        CATALOG,
        TREE,
        page("/Resources << /XObject << /Im1 5 0 R >> >> /Contents 4 0 R"),
        content(b"q 160 0 0 80 20 100 cm /Im1 Do Q"),
        stream(
            (
                "<< /Type /XObject /Subtype /Image /Width 16 /Height 8 "
                "/ColorSpace /DeviceGray /BitsPerComponent 8 /Filter "
                "/DCTDecode "
            ),
            (
                b"\xff\xd8\xff\xdb\x00C\x00\x01\x01\x01\x01\x01\x01\x01\x01"
                b"\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01"
                b"\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01"
                b"\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01"
                b"\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01"
                b"\xff\xc0\x00\x0b\x08\x00\x08\x00\x10\x01\x01\x11\x00\xff"
                b"\xc4\x00\x15\x00\x00\x02\x00\x00\x00\x00\x00\x00\x00\x00"
                b"\x00\x00\x00\x00\x00\x00\n"
                b"\x0b\xff\xc4\x00\x14\x10\x01\x00\x00\x00\x00\x00\x00\x00"
                b"\x00\x00\x00\x00\x00\x00\x00\x00\x00\xff\xda\x00\x08\x01"
                b"\x01\x00\x00?\x00\x1f\xf3\x00\x1f\xff\xd9"
            ),
        ),
    ],
    "redact/image-inline.pdf": [
        CATALOG,
        TREE,
        page("/Resources << >> /Contents 4 0 R"),
        content(
            b"q 40 0 0 40 20 140 cm BI /W 4 /H 4 /CS /G /BPC 8 ID INLINEWHOLEGONE1\nEI "
            b"Q q 80 0 0 80 100 20 cm BI /W 4 /H 4 /CS /G /BPC 8 ID PARTINLINEDATA42\n"
            b"EI Q"
        ),
    ],
    "redact/image-key-unreachable.pdf": [
        CATALOG,
        TREE,
        page("/Resources << /XObject << /A 5 0 R /B 6 0 R >> >> /Contents 4 0 R"),
        content(b"q 80 0 0 80 10 60 cm /A Do Q q 80 0 0 80 110 60 cm /B Do Q"),
        stream(
            (
                "<< /Type /XObject /Subtype /Image /Width 4 /Height 4 "
                "/ColorSpace /DeviceGray /BitsPerComponent 8 /Mask [200 100] "
            ),
            b"@@@@@@@@@@@@@@@@",
        ),
        stream(
            (
                "<< /Type /XObject /Subtype /Image /Width 4 /Height 4 "
                "/ColorSpace /DeviceGray /BitsPerComponent 8 /Mask [300 400] "
            ),
            b"@@@@@@@@@@@@@@@@",
        ),
    ],
    "redact/image-mask-fine.pdf": [
        CATALOG,
        TREE,
        page("/Resources << /XObject << /Im 5 0 R >> >> /Contents 4 0 R"),
        content(b"q 100 0 0 100 50 50 cm /Im Do Q"),
        stream(
            (
                "<< /Type /XObject /Subtype /Image /Width 2 /Height 2 "
                "/ColorSpace /DeviceGray /BitsPerComponent 8 /SMask 6 0 R "
            ),
            b"ABCD",
        ),
        stream(
            (
                "<< /Type /XObject /Subtype /Image /Width 8 /Height 8 "
                "/ColorSpace /DeviceGray /BitsPerComponent 8 "
            ),
            b"\xff" * 64,
        ),
    ],
    "redact/image-mask-shared.pdf": [
        CATALOG,
        "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 200 200] >>",
        (
            "<< /Type /Page /Parent 2 0 R /Resources << /XObject << /Im 5 0 R "
            "/Y 6 0 R >> >> /Contents 4 0 R >>"
        ),
        content(b"q 40 0 0 40 20 20 cm /Im Do Q q 40 0 0 40 120 120 cm /Y Do Q"),
        stream(
            (
                "<< /Type /XObject /Subtype /Image /Width 4 /Height 4 "
                "/ColorSpace /DeviceGray /BitsPerComponent 8 "
            ),
            b"SHAREDMASKBYTES1",
        ),
        stream(
            (
                "<< /Type /XObject /Subtype /Image /Width 4 /Height 4 "
                "/ColorSpace /DeviceGray /BitsPerComponent 8 /SMask 5 0 R "
            ),
            b"0000000000000000",
        ),
    ],
    "redact/image-masks.pdf": [
        CATALOG,
        TREE,
        page(
            "/Resources << /XObject << /Im1 5 0 R /Im2 6 0 R /Im3 8 0 R >> >> "
            "/Contents 4 0 R"
        ),
        content(
            b"0 0 0 rg q 40 0 0 40 10 140 cm /Im1 Do Q q 40 0 0 40 80 140 cm /Im2 Do Q "
            b"q 40 0 0 40 150 140 cm /Im3 Do Q"
        ),
        stream(
            (
                "<< /Type /XObject /Subtype /Image /Width 4 /Height 4 "
                "/ImageMask true /BitsPerComponent 1 "
            ),
            b"\x00\x00\x00\x00",
        ),
        stream(
            (
                "<< /Type /XObject /Subtype /Image /Width 4 /Height 4 "
                "/ColorSpace /DeviceGray /BitsPerComponent 8 /Mask 7 0 R "
            ),
            b"EXPLICITMASKBASE",
        ),
        stream(
            (
                "<< /Type /XObject /Subtype /Image /Width 4 /Height 4 "
                "/ImageMask true /BitsPerComponent 1 "
            ),
            b"\x00\x00\x00\x00",
        ),
        stream(
            (
                "<< /Type /XObject /Subtype /Image /Width 4 /Height 4 "
                "/ColorSpace /DeviceGray /BitsPerComponent 8 /Mask [255 255] "
            ),
            b"COLOURKEYSAMPLE5",
        ),
    ],
    "redact/image-partial.pdf": [
        CATALOG,
        TREE,
        page("/Resources << /XObject << /Im1 5 0 R /Im2 6 0 R >> >> /Contents 4 0 R"),
        content(b"q 80 0 0 80 20 100 cm /Im1 Do Q q 80 0 0 80 110 20 cm /Im2 Do Q"),
        stream(
            (
                "<< /Type /XObject /Subtype /Image /Width 4 /Height 4 "
                "/ColorSpace /DeviceGray /BitsPerComponent 8 "
            ),
            b"ABCDEFGHIJKLMNOP",
        ),
        stream(
            (
                "<< /Type /XObject /Subtype /Image /Width 4 /Height 4 "
                "/ColorSpace /DeviceRGB /BitsPerComponent 8 /SMask 7 0 R "
            ),
            bytes(range(16, 64)),
        ),
        stream(
            (
                "<< /Type /XObject /Subtype /Image /Width 4 /Height 4 "
                "/ColorSpace /DeviceGray /BitsPerComponent 8 "
            ),
            bytes(range(192, 208)),
        ),
    ],
    "redact/image-short.pdf": [
        CATALOG,
        TREE,
        page("/Resources << /XObject << /Im 5 0 R >> >> /Contents 4 0 R"),
        content(b"q 100 0 0 100 50 50 cm /Im Do Q"),
        stream(
            (
                "<< /Type /XObject /Subtype /Image /Width 20 /Height 20 "
                "/ColorSpace /DeviceGray /BitsPerComponent 8 "
            ),
            (
                b"ABCDEFGHIJKLMNOPQRSTUVWXYZABCDEFGHIJKLMNOPQRSTUVWXYZABCDE"
                b"FGHIJKLMNOPQRSTUVWXYZABCDEFGHIJKLMNOPQRSTUVWXYZABCDEFGHIJ"
                b"KLMNOPQRSTUVWXYZABCDEFGHIJKLMNOPQRSTUVWXYZABCDEFGHIJKLMNO"
                b"PQRSTUVWXYZABCDEFGHIJKLMNOPQR"
            ),
        ),
    ],
    "redact/image-unreadable.pdf": [
        CATALOG,
        "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>",
        page("/Resources << /XObject << /Im 7 0 R >> >> /Contents 5 0 R"),
        page("/Resources << /XObject << /Im 8 0 R >> >> /Contents 6 0 R"),
        content(b"q 80 0 0 80 20 100 cm /Im Do Q"),
        content(b"q 80 0 0 80 20 100 cm /Im Do Q"),
        stream(
            (
                "<< /Type /XObject /Subtype /Image /Width 4 /Height 4 "
                "/ColorSpace /DeviceGray /BitsPerComponent 8 /Filter "
                "/NoSuchDecode "
            ),
            b"UNREADABLEZERO00",
        ),
        stream(
            (
                "<< /Type /XObject /Subtype /Image /Width 4 /Height 4 "
                "/ColorSpace /DeviceGray /BitsPerComponent 8 /Filter "
                "/NoSuchDecode "
            ),
            b"UNREADABLEONE000",
        ),
    ],
    "redact/image-whole.pdf": [
        CATALOG,
        TREE,
        page("/Resources << /XObject << /Im1 5 0 R /Im2 6 0 R >> >> /Contents 4 0 R"),
        content(b"q 40 0 0 40 20 140 cm /Im1 Do Q q 40 0 0 40 120 40 cm /Im2 Do Q"),
        stream(
            (
                "<< /Type /XObject /Subtype /Image /Width 4 /Height 4 "
                "/ColorSpace /DeviceGray /BitsPerComponent 8 "
            ),
            b"WHOLEIMAGEBYTES1",
        ),
        stream(
            (
                "<< /Type /XObject /Subtype /Image /Width 4 /Height 4 "
                "/ColorSpace /DeviceGray /BitsPerComponent 8 "
            ),
            b"KEPTIMAGEBYTES22",
        ),
    ],
    "redact/mark-no-rect.pdf": [
        CATALOG,
        TREE,
        page("/Resources << /Font << /F 5 0 R >> >> /Contents 4 0 R /Annots [7 0 R]"),
        stream(
            "<<  ",
            b"0 0 0 rg BT /F 10 Tf 20 20 Td (NORECTKEPT) Tj ET",
        ),
        type3(65, 90, 6),
        stream(
            "<<  ",
            b"1000 0 0 0 1000 1000 d1 100 100 800 800 re f",
        ),
        "<< /Type /Annot /Subtype /Redact /IC [1 0 0] >>",
    ],
    "redact/mark-overlay.pdf": [
        CATALOG,
        TREE,
        page("/Contents 4 0 R /Annots [5 0 R]"),
        content(b"0 0 0 rg 60 60 20 20 re f"),
        (
            "<< /Type /Annot /Subtype /Redact /Rect [50 50 150 100] /IC [1 0 0] "
            "/RO 6 0 R /P 3 0 R >>"
        ),
        stream(
            "<< /Type /XObject /Subtype /Form /BBox [0 0 100 50] ",
            b"0 0 1 rg 0 0 100 50 re f",
        ),
    ],
    "redact/mark-overlay-original.pdf": [
        CATALOG,
        TREE,
        page(
            "/Resources << /XObject << /Fm 6 0 R >> >> /Contents 4 0 R /Annots [5 0 R]"
        ),
        content(b"/Fm Do"),
        "<< /Type /Annot /Subtype /Redact /Rect [10 90 120 120] /RO 6 0 R /P 3 0 R >>",
        stream(
            (
                "<< /Type /XObject /Subtype /Form /BBox [0 0 200 200] /Resources << "
                "/Font << /F 7 0 R >> >> "
            ),
            (
                b"0 g BT /F 10 Tf 20 100 Td (OVERLAIDSECRET) Tj ET "
                b"0 0 1 rg 150 150 20 20 re f"
            ),
        ),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
    ],
    # The overlay shares the page's resources but draws none of them.
    "redact/mark-overlay-shared.pdf": [
        CATALOG,
        TREE,
        page("/Resources 5 0 R /Contents 4 0 R /Annots [6 0 R]"),
        content(b"q 40 0 0 40 20 100 cm /Im Do Q"),
        "<< /XObject << /Im 7 0 R >> >>",
        "<< /Type /Annot /Subtype /Redact /Rect [10 90 70 150] /RO 8 0 R /P 3 0 R >>",
        stream(
            (
                "<< /Type /XObject /Subtype /Image /Width 11 /Height 1 "
                "/ColorSpace /DeviceGray /BitsPerComponent 8 "
            ),
            b"IMAGESECRET",
        ),
        stream(
            "<< /Type /XObject /Subtype /Form /BBox [0 0 60 60] /Resources 5 0 R ",
            b"0 0 1 rg 0 0 60 60 re f",
        ),
    ],
    "redact/mark-quads-flat.pdf": [
        CATALOG,
        TREE,
        page("/Resources << /Font << /F 5 0 R >> >> /Contents 4 0 R /Annots [7 0 R]"),
        content(b"0 0 0 rg BT /F 10 Tf 10 100 Td (FLATSECRET) Tj ET"),
        type3(65, 90, 6),
        GLYPH,
        (
            "<< /Type /Annot /Subtype /Redact /Rect [8 90 162 120] /QuadPoints "
            "[8 95 162 95 8 95 162 95] /P 3 0 R >>"
        ),
    ],
    "redact/mark-quads-odd.pdf": [
        CATALOG,
        TREE,
        page("/Resources << /Font << /F 5 0 R >> >> /Contents 4 0 R /Annots [7 0 R]"),
        content(b"0 0 0 rg BT /F 10 Tf 10 100 Td (ODDSECRET) Tj ET"),
        type3(65, 90, 6),
        GLYPH,
        (
            "<< /Type /Annot /Subtype /Redact /Rect [8 90 162 120] /QuadPoints "
            "[8 95 162 95 8 115] /P 3 0 R >>"
        ),
    ],
    "redact/mark-quads.pdf": [
        CATALOG,
        TREE,
        page("/Resources << /Font << /F 5 0 R >> >> /Contents 4 0 R /Annots [7 0 R]"),
        content(
            b"0 0 0 rg BT /F 10 Tf 10 100 Td (QUADONE) Tj 80 0 Td (GAPWORD) Tj ET BT "
            b"/F 10 Tf 90 60 Td (QUADTWO) Tj ET"
        ),
        type3(32, 122, 6),
        GLYPH,
        (
            "<< /Type /Annot /Subtype /Redact /Rect [8 58 162 112] /QuadPoints "
            "[8 112 82 112 8 98 82 98 88 72 162 72 88 58 162 58] /P 3 0 R >>"
        ),
    ],
    "redact/mark-rect.pdf": [
        CATALOG,
        TREE,
        page("/Resources << /Font << /F 5 0 R >> >> /Contents 4 0 R /Annots [7 0 R]"),
        content(
            b"0 0 0 rg BT /F 10 Tf 20 150 Td (KEEPME) Tj ET BT /F 10 Tf"
            b" 20 100 Td (SECRETA) Tj ET"
        ),
        type3(32, 122, 6),
        GLYPH,
        (
            "<< /Type /Annot /Subtype /Redact /Rect [10 90 110 120] /IC [1 0 "
            "0] /P 3 0 R >>"
        ),
    ],
    "redact/marked-content.pdf": [
        CATALOG,
        TREE,
        page(
            "/Resources << /Font << /F 5 0 R >> /Properties << /P1 7 0 R >> >> "
            "/Contents 4 0 R"
        ),
        content(
            b"0 0 0 rg /Span << /ActualText (ACTUALGONE) >> BDC BT /F 10 Tf 20 150 Td "
            b"(AAAA) Tj ET EMC /Span << /Alt (ALTGONE) >> BDC BT /F 10 Tf 20 130 Td "
            b"(BBBB) Tj ET EMC /Span /P1 BDC BT /F 10 Tf 20 110 Td (CCCC) Tj ET EMC "
            b"/Span << /ActualText (ACTUALKEPT) >> BDC BT /F 10 Tf 20 40 Td (DDDD) Tj "
            b"ET EMC"
        ),
        type3(32, 122, 6),
        GLYPH,
        "<< /E (EXPANDGONE) >>",
    ],
    "redact/marked-open.pdf": [
        (
            "<< /Type /Catalog /Pages 2 0 R /OCProperties << /OCGs [5 0 R] /D "
            "<< /OFF [5 0 R] >> >> >>"
        ),
        TREE,
        page("/Resources << /Properties << /L 5 0 R >> >> /Contents 4 0 R"),
        content(b"/OC /L BDC 0 0 1 rg 20 20 160 160 re f"),
        "<< /Type /OCG /Name (L) >>",
    ],
    "redact/marks-many.pdf": [
        CATALOG,
        TREE,
        (
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 320 320] /Resources "
            f"<< /XObject << /Im 5 0 R >> >> /Contents 4 0 R /Annots [{GRID}] >>"
        ),
        content(
            b"q 128 0 0 256 0 0 cm /Im Do Q 0 0 0 RG 1 M\n"
            + "".join(
                f"{x} {y} m {x + 8} {y + 8} l S\n"
                for y in range(4, 320, 16)
                for x in range(164, 320, 16)
            ).encode()
        ),
        stream(
            "<< /Type /XObject /Subtype /Image /Width 512 /Height 1024 /ColorSpace "
            "/DeviceGray /BitsPerComponent 1 /Filter /RunLengthDecode ",
            b"\x81\x00" * 512 + b"\x80",
        ),
    ],
    "redact/marks-overlap.pdf": [
        CATALOG,
        TREE,
        page("/Resources << >> /Contents 4 0 R"),
        content(
            b"0 0 1 rg 60 180 m 60 60 l 180 60 l 180 180 l h f 0 0 0 RG"
            b" 4 w 20 100 m 180 100 l S"
        ),
    ],
    "redact/marks-text-many.pdf": [
        (
            "<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 6 0 R /MarkInfo << "
            "/Marked true >> >>"
        ),
        TREE,
        (
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 320 320] /Resources << "
            "/Font << /T 5 0 R >> >> /StructParents 1000 /Contents 4 0 R "
            f"/Annots [{GRID}] >>"
        ),
        content(
            (
                "BT /T 2 Tf\n"
                + "".join(
                    f"1 0 0 1 0 {8 * row + 4} Tm"
                    + "".join(
                        f" /P << /MCID {mcid} >> BDC (aaaaaaaa) Tj EMC"
                        for mcid in range(20 * row, 20 * row + 20)
                    )
                    + "\n"
                    for row in range(40)
                )
                + "ET"
            ).encode()
        ),
        (
            "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1000 500] /FontMatrix "
            "[0.001 0 0 0.001 0 0] /CharProcs << /a 9 0 R >> /Encoding << /Type "
            "/Encoding /Differences [97 /a] >> /FirstChar 97 /LastChar 97 /Widths "
            "[1000] >>"
        ),
        (
            "<< /Type /StructTreeRoot /K 7 0 R /ParentTree 8 0 R /ParentTreeNextKey "
            "1001 >>"
        ),
        (
            "<< /Type /StructElem /S /P /P 6 0 R /Pg 3 0 R /K 0 /ActualText "
            "(MANYMARKSSECRET) >>"
        ),
        "<< /Nums ["
        + " ".join(f"{key} null" for key in range(1000))
        + f" 1000 [{refs([7] * 800)}]] >>",
        content(b"1000 0 d0 0 0 800 500 re f"),
    ],
    # A tiling cell and a Type 3 glyph that paint a mesh.
    "redact/mesh-cell.pdf": [
        CATALOG,
        TREE,
        page("/Resources << /Pattern << /P 5 0 R >> >> /Contents 4 0 R"),
        content(b"/Pattern cs /P scn 0 0 200 200 re f"),
        stream(
            (
                "<< /Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 "
                "/BBox [0 0 200 200] /XStep 200 /YStep 200 /Resources << /Shading << "
                "/M 6 0 R >> >> "
            ),
            b"/M sh",
        ),
        stream(mesh_start(4), mesh_free()),
    ],
    "redact/mesh-coons.pdf": mesh_pages(6, mesh_patches(tensor=False)),
    "redact/mesh-curved.pdf": [
        CATALOG,
        TREE,
        page("/Resources << /Shading << /Sh 5 0 R >> >> /Contents 4 0 R"),
        content(b"/Sh sh"),
        stream(mesh_start(6), mesh_curved()),
    ],
    "redact/mesh-far.pdf": [
        CATALOG,
        TREE,
        page("/Resources << /Shading << /Sh 5 0 R >> >> /Contents 4 0 R"),
        content(b"q 10000 0 0 10000 0 0 cm /Sh sh Q"),
        stream(
            mesh_start(4).replace(
                f"/Decode [0 {MESH_X} 0 {MESH_Y}", "/Decode [0 300000 0 30000000"
            ),
            mesh_far(),
        ),
    ],
    # Page 1 selects a pattern, which a form of another space fills; on page 2 a
    # form paints by sh; on page 3 a form selects a pattern. Each mesh holds a
    # triangle a mark meets in one space only: OUTONE in the form's, UNDTWO and
    # UNDTRI in its own.
    "redact/mesh-forms.pdf": [
        CATALOG,
        f"<< /Type /Pages /Kids [{refs([3, 4, 12])}] /Count 3 >>",
        page(
            "/Resources << /Pattern << /P 9 0 R >> /XObject << /F 10 0 R >> >> "
            "/Contents 5 0 R"
        ),
        page("/Resources << /XObject << /G 11 0 R >> >> /Contents 6 0 R"),
        content(b"/Pattern cs /P scn /F Do"),
        content(b"/G Do"),
        stream(
            mesh_start(4),
            mesh_free()
            + mesh_triangle([(130, 130), (170, 130), (150, 170)], b"UNDTWO"),
        ),
        stream(
            mesh_start(4),
            mesh_free() + mesh_triangle([(40, 40), (75, 40), (75, 75)], b"OUTONE"),
        ),
        "<< /Type /Pattern /PatternType 2 /Shading 8 0 R >>",
        stream(
            (
                "<< /Type /XObject /Subtype /Form /BBox [0 0 200 200] "
                "/Matrix [0.5 0 0 0.5 50 50] /Resources << >> "
            ),
            b"0 0 200 200 re f",
        ),
        stream(
            (
                "<< /Type /XObject /Subtype /Form /BBox [0 0 200 200] "
                "/Matrix [0.5 0 0 0.5 40 40] /Resources << /Shading << /Sh 7 0 R >> >> "
            ),
            b"/Sh sh",
        ),
        page("/Resources << /XObject << /H 14 0 R >> >> /Contents 13 0 R"),
        content(b"/H Do"),
        stream(
            (
                "<< /Type /XObject /Subtype /Form /BBox [0 0 200 200] "
                "/Matrix [0.5 0 0 0.5 50 50] /Resources << /Pattern << /Q 15 0 R >> >> "
            ),
            b"/Pattern cs /Q scn 0 0 200 200 re f",
        ),
        "<< /Type /Pattern /PatternType 2 /Shading 16 0 R >>",
        stream(
            mesh_start(4),
            mesh_free() + mesh_triangle([(62, 62), (75, 62), (62, 75)], b"UNDTRI"),
        ),
    ],
    "redact/mesh-free.pdf": mesh_pages(4, mesh_free()),
    "redact/mesh-glyph.pdf": [
        CATALOG,
        TREE,
        page("/Resources << /Font << /F 5 0 R >> >> /Contents 4 0 R"),
        content(b"BT /F 10 Tf 90 95 Td (A) Tj ET"),
        type3(65, 65, 6).replace(
            "/Resources << >>", "/Resources << /Shading << /M 7 0 R >> >>"
        ),
        content(b"1000 0 d0 /M sh"),
        stream(mesh_start(4), mesh_free()),
    ],
    "redact/mesh-lattice.pdf": mesh_pages(5, mesh_lattice(), "/VerticesPerRow 5"),
    # A lattice, MIDDLE in place of SECRET, and a short last row, SHORTR, at 20, 190 and
    # 60, 190: the renderer draws its two triangles, then stops.
    "redact/mesh-lattice-short.pdf": [
        CATALOG,
        TREE,
        page("/Resources << /Shading << /Sh 5 0 R >> >> /Contents 4 0 R"),
        content(b"/Sh sh"),
        stream(
            mesh_start(5, "/VerticesPerRow 5"),
            mesh_lattice().replace(
                struct.pack(">II3H", *MESH_SECRET, *MESH_HUE),
                struct.pack(
                    ">II3H",
                    *mesh_place(Fraction(100), Fraction(100)),
                    *mesh_hue(b"MIDDLE"),
                ),
            )
            + b"".join(
                struct.pack(
                    ">II3H",
                    *mesh_place(Fraction(x), Fraction(190)),
                    *mesh_hue(b"SHORTR"),
                )
                for x in (20, 60)
            ),
        ),
    ],
    "redact/mesh-masked.pdf": [
        CATALOG,
        TREE,
        page("/Resources << /Pattern << /P 5 0 R >> >> /Contents 4 0 R"),
        content(b"/Pattern cs /P scn 0 0 200 200 re f"),
        (
            "<< /Type /Pattern /PatternType 2 /Shading << /ShadingType 2 "
            "/ColorSpace /DeviceRGB /Coords [0 0 200 0] /Function << "
            "/FunctionType 2 /Domain [0 1] /C0 [1 0 0] /C1 [0 0 1] /N 1 >> >> "
            "/ExtGState << /SMask << /Type /Mask /S /Luminosity /G 6 0 R >> >> >>"
        ),
        stream(
            (
                "<< /Type /XObject /Subtype /Form /BBox [0 0 200 200] /Group << /S "
                "/Transparency /CS /DeviceGray >> /Resources << /Shading << /M 7 0 R "
                ">> >> "
            ),
            b"/M sh",
        ),
        stream(mesh_start(4), mesh_free()),
    ],
    "redact/mesh-shared.pdf": [
        CATALOG,
        TREE,
        page("/Resources << /Shading << /Sh 5 0 R >> >> /Contents 4 0 R"),
        content(b"q 0.2 0 0 0.2 0 0 cm /Sh sh Q /Sh sh"),
        stream(mesh_start(4), mesh_free()),
    ],
    "redact/mesh-tensor.pdf": mesh_pages(7, mesh_patches(tensor=True)),
    # The same mesh by sh twice, the first at a quarter of the scale about 100, 100;
    # then by sh and by a pattern selecting it as sh does.
    "redact/mesh-twice.pdf": [
        CATALOG,
        PAIR,
        page("/Resources << /Shading << /Sh 7 0 R >> >> /Contents 5 0 R"),
        page(
            "/Resources << /Shading << /Sh 8 0 R >> /Pattern << /P 9 0 R >> >> "
            "/Contents 6 0 R"
        ),
        content(b"q 0.25 0 0 0.25 75 75 cm /Sh sh Q /Sh sh"),
        content(b"/Sh sh /Pattern cs /P scn 0 0 200 200 re f"),
        stream(mesh_start(4), mesh_free()),
        stream(mesh_start(4), mesh_free()),
        "<< /Type /Pattern /PatternType 2 /Shading 8 0 R >>",
    ],
    # A mesh Flate-coded with PNG predictors (7.4.4.4).
    "redact/mesh-predictor.pdf": [
        CATALOG,
        TREE,
        page("/Resources << /Shading << /Sh 5 0 R >> >> /Contents 4 0 R"),
        content(b"/Sh sh"),
        flate(
            mesh_start(4)
            + "/Filter /FlateDecode /DecodeParms << /Predictor 12 /Columns 15 >> ",
            mesh_predicted(mesh_free()),
        ),
    ],
    "redact/mesh-unreadable.pdf": [
        CATALOG,
        TREE,
        page("/Resources << /Shading << /Sh 5 0 R >> >> /Contents 4 0 R"),
        content(b"/Sh sh"),
        stream(
            mesh_start(4).replace("/BitsPerCoordinate 32", "/BitsPerCoordinate 3"),
            mesh_free(),
        ),
    ],
    "redact/no-marks.pdf": [
        CATALOG,
        TREE,
        page("/Resources << /Font << /F 5 0 R >> >> /Contents 4 0 R"),
        content(b"0 0 0 rg BT /F 10 Tf 20 150 Td (HELLO) Tj ET"),
        type3(32, 122, 6),
        GLYPH,
    ],
    "redact/operator-malformed.pdf": [
        CATALOG,
        TREE,
        page("/Resources << >> /Contents 4 0 R /Annots [5 0 R]"),
        content(b"0 0 1 rg 10 10 20 20 re f BT 50 60 Td (OPERATORSECRET) TJ ET"),
        "<< /Type /Annot /Subtype /Redact /Rect [40 40 100 100] >>",
    ],
    "redact/operand-malformed.pdf": [
        CATALOG,
        TREE,
        page("/Resources << >> /Contents 4 0 R /Annots [5 0 R]"),
        content(
            b"0 0 1 rg 10 10 20 20 re f BT 50 60 Td [(OPERANDSECRET) bogus] TJ ET "
            b"1 0 0 rg 150 150 30 30 re f",
        ),
        "<< /Type /Annot /Subtype /Redact /Rect [40 40 100 100] >>",
    ],
    # Strings past 1 MiB, which the renderer passes over, before and among rg's operands
    # (7.8.2).
    "redact/operand-long.pdf": [
        CATALOG,
        TREE,
        page("/Resources << >> /Contents 4 0 R /Annots [5 0 R]"),
        flate(
            "<< /Filter /FlateDecode ",
            b"0 0 1 rg 100 100 50 50 re f (SECRETL"
            + b"L" * 0x110000
            + b") q Q 1 0 0 (SECRETM"
            + b"M" * 0x110000
            + b") rg 10 10 20 20 re f 0 1 (SECRETN"
            + b"N" * 0x110000
            + b") 0 rg 160 10 20 20 re f",
        ),
        "<< /Type /Annot /Subtype /Redact /Rect [95 45 155 105] >>",
    ],
    "redact/operator-unknown.pdf": [
        CATALOG,
        TREE,
        page("/Resources << >> /Contents 4 0 R /Annots [5 0 R]"),
        content(UNKNOWN),
        "<< /Type /Annot /Subtype /Redact /Rect [95 45 155 105] >>",
    ],
    "redact/operator-unknown-unmet.pdf": [
        CATALOG,
        TREE,
        page("/Resources << >> /Contents 4 0 R /Annots [5 0 R]"),
        content(UNKNOWN),
        "<< /Type /Annot /Subtype /Redact /Rect [160 0 220 60] >>",
    ],
    "redact/pages-count-low.pdf": [
        CATALOG,
        "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 1 >>",
        page("/Resources << /Font << /F 7 0 R >> >> /Contents 5 0 R /Annots [10 0 R]"),
        page("/Resources << /Font << /F 7 0 R >> >> /Contents 6 0 R /Annots [9 0 R]"),
        content(b""),
        content(b"0 0 0 rg BT /F 10 Tf 20 100 Td (COUNTSECRET) Tj ET"),
        type3(32, 122, 8),
        GLYPH,
        "<< /Type /Annot /Subtype /Redact /Rect [10 90 150 120] >>",
        "<< /Type /Annot /Subtype /Redact /Rect [10 10 20 20] >>",
    ],
    "redact/pages-dag.pdf": [
        CATALOG,
        f"<< /Type /Pages /Kids [{refs([3] * 100)}] /Count 1 >>",
        *[
            f"<< /Type /Pages /Parent {n - 1} 0 R /Kids [{refs([n + 1] * 100)}] "
            "/Count 1 >>"
            for n in (3, 4)
        ],
        "<< /Type /Page /Parent 4 0 R /MediaBox [0 0 200 200] /Resources << >> >>",
        *["null"] * 100,
    ],
    "redact/pages-doubled.pdf": [
        CATALOG,
        "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] >>",
        "<< /Type /Pages /Parent 2 0 R /Kids [5 0 R 5 0 R] /Count 0 >>",
        *[
            f"<< /Type /Pages /Parent {n - 1} 0 R /Kids [{n + 1} 0 R {n + 1} 0 R] "
            "/Count 0 >>"
            for n in range(5, 33)
        ],
        "<< /Type /Pages /Parent 32 0 R /Kids [] /Count 0 >>",
    ],
    "redact/pages.pdf": [
        CATALOG,
        "<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R] /Count 3 >>",
        page("/Resources << /Font << /F 9 0 R >> >> /Contents 6 0 R /Annots [11 0 R]"),
        page("/Resources << /Font << /F 9 0 R >> >> /Contents 7 0 R /Annots [12 0 R]"),
        page("/Resources << /Font << /F 9 0 R >> >> /Contents 8 0 R /Annots [13 0 R]"),
        content(
            b"0 0 0 rg BT /F 10 Tf 20 100 Td (HIDDENPAGE0) Tj ET BT /F "
            b"10 Tf 20 40 Td (KEEPPAGE0) Tj ET"
        ),
        content(
            b"0 0 0 rg BT /F 10 Tf 20 100 Td (HIDDENPAGE1) Tj ET BT /F "
            b"10 Tf 20 40 Td (KEEPPAGE1) Tj ET"
        ),
        content(
            b"0 0 0 rg BT /F 10 Tf 20 100 Td (HIDDENPAGE2) Tj ET BT /F "
            b"10 Tf 20 40 Td (KEEPPAGE2) Tj ET"
        ),
        type3(32, 122, 10),
        GLYPH,
        "<< /Type /Annot /Subtype /Redact /Rect [10 90 140 120] /P 3 0 R >>",
        "<< /Type /Annot /Subtype /Redact /Rect [10 90 140 120] /P 4 0 R >>",
        "<< /Type /Annot /Subtype /Redact /Rect [10 90 140 120] /P 5 0 R >>",
    ],
    "redact/path-clip-inside.pdf": [
        CATALOG,
        TREE,
        page("/Resources <<  >> /Contents 4 0 R"),
        content(b"q 90 90 20 20 re W n 0 0 1 rg 0 0 200 200 re f Q"),
    ],
    "redact/path-curve-control.pdf": [
        CATALOG,
        TREE,
        page("/Resources <<  >> /Contents 4 0 R"),
        content(b"0 0 0 RG 1 w 20 20 m 60 180 140 180 180 20 c S"),
    ],
    "redact/path-dash-state.pdf": [
        CATALOG,
        TREE,
        page("/Resources << /ExtGState << /G << /D [[6 4] 0] >> >> >> /Contents 4 0 R"),
        content(b"0 0 0 RG 4 w /G gs 20 100 m 180 100 l S"),
    ],
    "redact/path-fill.pdf": [
        CATALOG,
        TREE,
        page("/Resources << >> /Contents 4 0 R"),
        content(
            b"0 0 1 rg 20 20 m 180 20 l 180 60 l 20 60 l h f 20 120 m 180 180 l 180 "
            b"120 l 20 180 l h f* 30 70 m 30 95 70 95 100 80 c 130 65 170 65 170 90 c "
            b"h f q 1 0 0 1 50 0 cm 40 100 m 60 110 l 40 115 l h f Q"
        ),
    ],
    "redact/path-lone-move.pdf": [
        CATALOG,
        TREE,
        page("/Contents 4 0 R /Annots [5 0 R]"),
        content(
            b"0 0 0 RG 10 10 m 190 10 l 100.4321 100.4321 m S 0 0 1 rg "
            b"100.5432 100.5432 m 150 150 l 150 20 l f"
        ),
        "<< /Type /Annot /Subtype /Redact /Rect [80 80 120 120] /P 3 0 R >>",
    ],
    "redact/path-points.pdf": [
        CATALOG,
        TREE,
        page("/Contents 4 0 R"),
        flate(
            "<< /Filter /FlateDecode ",
            b"0 0 0 RG 10 10 m\n" + b"10 20 10 30 10 40 c\n" * 5500 + b"190 40 l S\n",
        ),
    ],
    "redact/path-stroke-scaled.pdf": [
        CATALOG,
        TREE,
        page("/Resources <<  >> /Contents 4 0 R"),
        content(b"q 1 0 0 -25 0 100 cm 0 0 0 RG 1 w 0 J 20 0 m 180 0 l S Q"),
    ],
    "redact/path-stroke.pdf": [
        CATALOG,
        TREE,
        page("/Resources << >> /Contents 4 0 R"),
        content(
            b"0 0 0 RG 4 w 20 20 m 180 20 l 180 60 l 20 60 l h S [6 4] 0 d 1 J 20 100 "
            b"m 60 140 140 60 180 100 c S [] 0 d 0 J 20 80 m 100 90 l 180 80 l S q 20 "
            b"150 m 180 150 l 180 190 l 20 190 l h W n 0 1 0 rg 0 140 200 60 re f Q"
        ),
    ],
    # A tiling pattern a form of half the scale selects: its cells are 50 wide.
    "redact/pattern-form.pdf": [
        CATALOG,
        TREE,
        page("/Resources << /XObject << /F 5 0 R >> >> /Contents 4 0 R"),
        content(b"/F Do"),
        stream(
            (
                "<< /Type /XObject /Subtype /Form /BBox [0 0 400 400] "
                "/Matrix [0.5 0 0 0.5 0 0] /Resources << /Pattern << /P 6 0 R >> >> "
            ),
            b"/Pattern cs /P scn 0 0 400 400 re f",
        ),
        stream(
            (
                "<< /Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 "
                "/BBox [0 0 100 100] /XStep 100 /YStep 100 /Resources << >> "
            ),
            b"0 0 0 rg 10 10 30 80 re f",
        ),
    ],
    "redact/pattern-once.pdf": [
        CATALOG,
        TREE,
        page("/Resources << /Pattern << /P 5 0 R >> >> /Contents 4 0 R"),
        content(b"/Pattern cs /P scn 0 0 200 200 re f"),
        stream(
            (
                "<< /Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 "
                "/BBox [0 0 200 200] /XStep 200 /YStep 200 /Resources << >> "
            ),
            b"0 0 0 rg 20 20 160 160 re f % SECRET",
        ),
    ],
    "redact/pattern-hidden.pdf": [
        CATALOG,
        PAIR,
        page("/Resources << /Pattern << /P 7 0 R >> >> /Contents 5 0 R"),
        page("/Resources << /Pattern << /P 8 0 R >> >> /Contents 6 0 R"),
        content(b"/Pattern cs /P scn 0 0 200 200 re f"),
        content(b"/Pattern cs /P scn 0 0 200 200 re f"),
        *[
            stream(
                (
                    "<< /Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 "
                    f"/BBox [0 0 100 100] /XStep {step} /YStep 100 /Resources << >> "
                ),
                b"0 0 0 rg 10 10 30 80 re f % SECRET",
            )
            for step in (100, 0)
        ],
    ],
    "redact/pattern-reached.pdf": [
        CATALOG,
        "<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R 6 0 R] /Count 4 >>",
        page("/Resources << /Pattern << /P1 10 0 R >> >> /Contents 7 0 R"),
        page("/Resources << /Pattern << /P1 12 0 R >> >> /Contents 7 0 R"),
        page(
            "/Resources << /Pattern << /P1 11 0 R >> /Font << /F 14 0 R >> >> "
            "/Contents 8 0 R"
        ),
        page(
            "/Resources << /Pattern << /P1 11 0 R >> /XObject << /S 13 0 R >> >> "
            "/Contents 9 0 R"
        ),
        content(b"/Pattern cs /P1 scn 0 0 200 200 re f"),
        content(b"/Pattern cs /P1 scn BT /F 20 Tf 50 90 Td (AB) Tj ET"),
        content(b"/Pattern cs /P1 scn 100 0 0 100 50 50 cm /S Do"),
        stream(
            (
                "<< /Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 "
                "/BBox [0 0 100 20] /XStep 100 /YStep 20 /Resources << "
                "/Pattern << /P2 11 0 R >> >> "
            ),
            b"/Pattern cs /P2 scn 0 0 100 20 re f",
        ),
        stream(
            (
                "<< /Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 "
                "/BBox [0 0 100 20] /XStep 100 /YStep 20 /Resources << /Font "
                "<< /F 14 0 R >> >> "
            ),
            b"0 0 0 rg BT /F 10 Tf 0 5 Td (CELLSECRET) Tj ET",
        ),
        stream(
            (
                "<< /Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 "
                "/BBox [0 0 100 20] /XStep 100 /YStep 20 /Resources << "
                "/ExtGState << /M 15 0 R >> >> "
            ),
            b"/M gs 0 0 0 rg 0 0 100 20 re f",
        ),
        stream(
            (
                "<< /Type /XObject /Subtype /Image /Width 8 /Height 1 "
                "/ImageMask true /BitsPerComponent 1 "
            ),
            b"U",
        ),
        type3(65, 90, 17),
        "<< /Type /ExtGState /SMask << /Type /Mask /S /Luminosity /G 16 0 R >> >>",
        stream(
            (
                "<< /Type /XObject /Subtype /Form /BBox [0 0 100 20] /Group << "
                "/S /Transparency /CS /DeviceGray >> /Resources << /Font << /F "
                "14 0 R >> >> "
            ),
            b"1 g BT /F 10 Tf 0 5 Td (MASKSECRET) Tj ET",
        ),
        GLYPH,
    ],
    "redact/pattern-shading-mask.pdf": [
        CATALOG,
        (
            "<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R] /Count 3 /MediaBox [0 0 "
            "200 200] >>"
        ),
        (
            "<< /Type /Page /Parent 2 0 R /Resources << /Pattern << /P 7 0 R "
            ">> >> /Contents 6 0 R >>"
        ),
        (
            "<< /Type /Page /Parent 2 0 R /Resources << /ExtGState << /M << "
            "/SMask << /Type /Mask /S /Luminosity /G 11 0 R >> >> >> >> "
            "/Contents 10 0 R >>"
        ),
        (
            "<< /Type /Page /Parent 2 0 R /Resources << /Pattern << /P 12 0 R "
            ">> >> /Contents 6 0 R >>"
        ),
        content(b"/Pattern cs /P scn 0 0 200 200 re f"),
        (
            "<< /Type /Pattern /PatternType 2 /Shading << /ShadingType 2 "
            "/ColorSpace /DeviceRGB /Coords [0 0 200 0] /Function << "
            "/FunctionType 2 /Domain [0 1] /C0 [1 0 0] /C1 [1 0 0] /N 1 >> "
            "/Extend [true true] >> /ExtGState << /SMask << /Type /Mask /S "
            "/Luminosity /G 8 0 R >> >> >>"
        ),
        stream(
            (
                "<< /Type /XObject /Subtype /Form /BBox [0 0 200 200] /Group "
                "<< /S /Transparency /CS /DeviceGray >> /Resources << /Font << "
                "/F 9 0 R >> >> "
            ),
            b"1 g BT /F 10 Tf 0 5 Td (SHADEMASKKEPT) Tj ET",
        ),
        type3(65, 90, 13),
        content(b"/M gs 0 0 1 rg 0 0 200 200 re f"),
        stream(
            (
                "<< /Type /XObject /Subtype /Form /BBox [0 0 200 200] /Group "
                "<< /S /Transparency /CS /DeviceGray >> "
            ),
            b"1 g 0 0 100 200 re f",
        ),
        (
            "<< /Type /Pattern /PatternType 2 /Shading << /ShadingType 2 "
            "/ColorSpace /DeviceRGB /Coords [0 0 200 0] /Function << "
            "/FunctionType 2 /Domain [0 1] /C0 [1 0 0] /C1 [1 0 0] /N 1 >> "
            "/Extend [true true] >> /ExtGState << /SMask << /Type /Mask /S "
            "/Luminosity /G 11 0 R >> >> >>"
        ),
        GLYPH,
    ],
    "redact/pattern-text.pdf": [
        CATALOG,
        TREE,
        page("/Resources << /Pattern << /P1 5 0 R >> >> /Contents 4 0 R"),
        content(b"/Pattern cs /P1 scn 0 0 200 200 re f"),
        stream(
            (
                "<< /Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 "
                "/BBox [0 0 100 20] /XStep 100 /YStep 20 /Resources << /Font "
                "<< /F 6 0 R >> >> "
            ),
            b"0 0 0 rg BT /F 10 Tf 0 5 Td (PATTERNTXT) Tj ET",
        ),
        type3(32, 122, 7),
        GLYPH,
    ],
    # Each page's pattern may show only under its mark: clipped, turned, through
    # glyph outlines or a striped stencil mask, clipped around a form, under a soft
    # mask, off the page, clipped by a glyph.
    "redact/pattern-unproven.pdf": [
        CATALOG,
        f"<< /Type /Pages /Kids [{refs([3, 4, 5, 6, 7, 8, 24, 26])}] /Count 8 >>",
        page("/Resources << /Pattern << /P 15 0 R >> >> /Contents 9 0 R"),
        page("/Resources << /Pattern << /P 16 0 R >> >> /Contents 10 0 R"),
        page(
            "/Resources << /Pattern << /P 15 0 R >> /Font << /F 17 0 R >> >> "
            "/Contents 11 0 R"
        ),
        page(
            "/Resources << /Pattern << /P 15 0 R >> /XObject << /S 19 0 R >> >> "
            "/Contents 12 0 R"
        ),
        page("/Resources << /XObject << /Fm 20 0 R >> >> /Contents 13 0 R"),
        page(
            "/Resources << /Pattern << /P 15 0 R >> /ExtGState << /M 21 0 R >> >> "
            "/Contents 14 0 R"
        ),
        content(b"q 100 100 40 40 re W n /Pattern cs /P scn 0 0 200 200 re f Q"),
        content(b"/Pattern cs /P scn 0 100 200 3 re f"),
        content(b"/Pattern CS /P SCN 0.1 w BT 1 Tr /F 40 Tf 20 80 Td (AB) Tj ET"),
        content(b"/Pattern cs /P scn q 100 0 0 100 50 50 cm /S Do Q"),
        content(b"q 100 100 40 40 re W n /Fm Do Q"),
        content(b"/M gs /Pattern cs /P scn 0 0 200 200 re f"),
        stream(
            (
                "<< /Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 "
                "/BBox [0 0 20 20] /XStep 20 /YStep 20 /Resources << >> "
            ),
            b"0 0 0 rg 2 2 16 16 re f % SECRET",
        ),
        stream(
            (
                "<< /Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 "
                "/BBox [0 0 5 5] /XStep 5 /YStep 5 /Matrix [0.6 0.8 -0.8 0.6 0 0] "
                "/Resources << >> "
            ),
            b"0 0 0 rg 1 1 3 3 re f % SECRET",
        ),
        (
            "<< /Type /Font /Subtype /Type1 /BaseFont /SLTest /FirstChar 65 "
            f"/LastChar 66 /Widths [1000 1000] {UPPER} /FontDescriptor 18 0 R >>"
        ),
        described("SLTest", 23),
        stream(
            (
                "<< /Type /XObject /Subtype /Image /Width 8 /Height 1 "
                "/ImageMask true /BitsPerComponent 1 "
            ),
            b"U",
        ),
        stream(
            (
                "<< /Type /XObject /Subtype /Form /BBox [0 0 200 200] /Resources << "
                "/Pattern << /P 15 0 R >> >> "
            ),
            b"/Pattern cs /P scn 0 0 200 200 re f",
        ),
        "<< /Type /ExtGState /SMask << /Type /Mask /S /Luminosity /G 22 0 R >> >>",
        stream(
            (
                "<< /Type /XObject /Subtype /Form /BBox [0 0 200 200] /Group << "
                "/S /Transparency /CS /DeviceGray >> "
            ),
            b"1 g 100 100 40 40 re f",
        ),
        program(),
        page("/Resources << /Pattern << /P 15 0 R >> >> /Contents 25 0 R"),
        content(b"/Pattern cs /P scn 100 100 400 400 re f"),
        page(
            "/Resources << /Pattern << /P 15 0 R >> /Font << /F 17 0 R >> >> "
            "/Contents 27 0 R"
        ),
        content(
            b"BT /F 40 Tf 7 Tr 20 80 Td (A) Tj ET /Pattern cs /P scn 0 0 200 200 re f"
        ),
    ],
    "redact/predefined-cmap.pdf": [
        CATALOG,
        TREE,
        page("/Resources << /Font << /F 5 0 R >> >> /Contents 4 0 R"),
        content(b"0 0 0 rg BT /F 10 Tf 20 100 Td <826053454382614b454550> Tj ET"),
        *type0("90ms-RKSJ-H", embedded=True),
    ],
    "redact/private-data.pdf": [
        "<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 11 0 R >>",
        TREE,
        page(
            "/Resources << /XObject << /Im 5 0 R /Fm 6 0 R >> /Properties << /P1 7 0 "
            "R >> >> /Contents 4 0 R /StructParents 0 /PieceInfo << /App << "
            "/LastModified (D:20260101000000Z) /Private (PAGEPIECESECRET) >> >> "
            "/Metadata 8 0 R /AF [<< /Type /Filespec /F (PAGEAFSECRET) >>]"
        ),
        content(
            b"q 80 0 0 80 20 100 cm /Im Do Q /Fm Do /Span /P1 BDC 0 g 120 20 20 20 re f"
            b" EMC /Figure << /MCID 0 >> BDC 0 g 160 20 20 20 re f EMC"
        ),
        stream(
            (
                "<< /Type /XObject /Subtype /Image /Width 4 /Height 4 /ColorSpace "
                "/DeviceGray /BitsPerComponent 8 /Metadata 9 0 R /AF [<< /Type "
                "/Filespec /F (IMAGEAFSECRET) >>] /OPI << /2.0 << /Type /OPI /Version "
                "2.0 /F (IMAGEOPISECRET) /Inks /full_color >> >> "
            ),
            b"ABCDEFGHIJKLMNOP",
        ),
        stream(
            (
                "<< /Type /XObject /Subtype /Form /BBox [0 0 200 200] /PieceInfo << "
                "/App << /LastModified (D:20260101000000Z) /Private (FORMPIECESECRET) "
                ">> >> /Metadata 10 0 R /AF [<< /Type /Filespec /F (FORMAFSECRET) >>] "
                "/OPI << /2.0 << /Type /OPI /Version 2.0 /F (FORMOPISECRET) /Inks "
                "/full_color >> >> /Ref << /F << /Type /Filespec /F (FORMREFSECRET) "
                ">> /Page 0 >> /PtData << /Type /PtData /Subtype /Cloud /Names [/LAT] "
                "/XPTS [[(FORMPTSECRET)]] >> "
            ),
            b"0 0 1 rg 20 60 160 20 re f",
        ),
        "<< /AF [<< /Type /Filespec /F (SPANAFSECRET) >>] >>",
        stream("<< /Type /Metadata /Subtype /XML ", b"PAGEXMPSECRET"),
        stream("<< /Type /Metadata /Subtype /XML ", b"IMAGEXMPSECRET"),
        stream("<< /Type /Metadata /Subtype /XML ", b"FORMXMPSECRET"),
        (
            "<< /Type /StructTreeRoot /K 12 0 R /ParentTree 13 0 R "
            "/ParentTreeNextKey 1 >>"
        ),
        (
            "<< /Type /StructElem /S /Figure /P 11 0 R /Pg 3 0 R /K 0 /AF [<< /Type "
            "/Filespec /F (STRUCTAFSECRET) >>] >>"
        ),
        "<< /Nums [0 [12 0 R]] >>",
    ],
    "redact/properties-inherited.pdf": [
        CATALOG,
        (
            "<< /Type /Pages /Kids [3 0 R 5 0 R] /Count 2 /MediaBox [0 0 100 "
            "100] /Resources << /Properties << /MC0 << /ActualText "
            "(PROPSECRET3) >> >> >> >>"
        ),
        "<< /Type /Page /Parent 2 0 R /Contents 4 0 R >>",
        stream(
            "<<  ",
            b"/Span /MC0 BDC 20 20 20 20 re f EMC",
        ),
        "<< /Type /Page /Parent 2 0 R /Contents 6 0 R >>",
        stream(
            "<<  ",
            b"60 60 20 20 re f",
        ),
    ],
    "redact/properties-named-elsewhere.pdf": [
        CATALOG,
        "<< /Type /Pages /Kids [3 0 R 6 0 R] /Count 2 /MediaBox [0 0 100 100] >>",
        (
            "<< /Type /Page /Parent 2 0 R /Resources << /Properties << /P1 5 0 "
            "R >> >> /Contents 4 0 R >>"
        ),
        content(b"/Span /P1 BDC 20 20 20 20 re f EMC"),
        "<< /ActualText (PROPXOBJECT1) >>",
        (
            "<< /Type /Page /Parent 2 0 R /Resources << /XObject << /X 5 0 R "
            ">> >> /Contents 7 0 R >>"
        ),
        content(b"/X Do"),
    ],
    "redact/properties-optional-untyped.pdf": [
        (
            "<< /Type /Catalog /Pages 2 0 R /OCProperties << /OCGs [5 0 R] /D "
            "<< /OFF [5 0 R] >> >> >>"
        ),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 100 100] >>",
        (
            "<< /Type /Page /Parent 2 0 R /Resources << /Properties << /L1 5 0 "
            "R >> >> /Contents 4 0 R >>"
        ),
        content(b"/OC /L1 BDC 0 0 1 rg 20 20 20 20 re f 60 60 20 20 re f EMC"),
        "<< /Name (L) /Alt (LAYERSECRET2) >>",
    ],
    "redact/properties-optional.pdf": [
        (
            "<< /Type /Catalog /Pages 2 0 R /OCProperties << /OCGs [5 0 R] /D "
            "<< /OFF [5 0 R] >> >> >>"
        ),
        "<< /Type /Pages /Kids [3 0 R 6 0 R] /Count 2 /MediaBox [0 0 100 100] >>",
        (
            "<< /Type /Page /Parent 2 0 R /Resources << /Properties << /L1 5 0 "
            "R >> >> /Contents 4 0 R >>"
        ),
        content(b"/OC /L1 BDC 0 0 1 rg 20 20 20 20 re f 60 60 20 20 re f EMC"),
        "<< /Type /OCG /Name (L) /Alt (LAYERSECRET1) >>",
        (
            "<< /Type /Page /Parent 2 0 R /Resources << /Properties << /M1 8 0 "
            "R >> >> /Contents 7 0 R >>"
        ),
        content(b"/OC /M1 BDC 0 0 1 rg 60 60 20 20 re f EMC"),
        "<< /Type /OCMD /OCGs [5 0 R] >>",
    ],
    "redact/properties-shared.pdf": [
        CATALOG,
        (
            "<< /Type /Pages /Kids [3 0 R 5 0 R] /Count 2 /MediaBox [0 0 100 "
            "100] /Resources 7 0 R >>"
        ),
        "<< /Type /Page /Parent 2 0 R /Contents 4 0 R >>",
        stream(
            "<<  ",
            (
                b"/Span /MC0 BDC 20 20 20 20 re f EMC /Span /MC1 BDC 20 20 "
                b"20 20 re f EMC /Span /MC2 BDC 20 20 20 20 re f EMC"
            ),
        ),
        "<< /Type /Page /Parent 2 0 R /Contents 6 0 R >>",
        stream(
            "<<  ",
            b"/Span /MC2 BDC 60 60 20 20 re f EMC",
        ),
        (
            "<< /Properties << /MC0 << /ActualText (PROPSECRET1) >> /MC1 8 0 R "
            "/MC2 << /ActualText (PROPKEEP1) >> >> >>"
        ),
        "<< /ActualText (PROPSECRET2) >>",
    ],
    "redact/properties-stream.pdf": [
        CATALOG,
        "<< /Type /Pages /Kids [3 0 R 6 0 R] /Count 2 /MediaBox [0 0 100 100] >>",
        (
            "<< /Type /Page /Parent 2 0 R /Resources << /Properties << /P1 5 0 "
            "R >> /XObject << /X1 5 0 R >> >> /Contents 4 0 R >>"
        ),
        content(b"/Span /P1 BDC /X1 Do EMC /Span /P1 DP"),
        stream(
            ("<< /Type /XObject /Subtype /Form /BBox [0 0 100 100] /Alt (FORMALT) "),
            (
                b"q 30 0 0 30 15 15 cm BI /W 4 /H 4 /CS /G /BPC 8 ID STREAMLISTDATA01\n"
                b"EI Q"
            ),
        ),
        (
            "<< /Type /Page /Parent 2 0 R /Resources << /Properties << /P1 5 0 "
            "R >> >> /Contents 7 0 R >>"
        ),
        content(b"/Span /P1 BDC EMC"),
    ],
    "redact/resources-appearance-unnamed.pdf": [
        (
            "<< /Type /Catalog /Pages 2 0 R /OCProperties << /OCGs [13 0 R] /D "
            "<< /OFF [13 0 R] >> >> >>"
        ),
        "<< /Type /Pages /Kids [3 0 R 9 0 R] /Count 2 /MediaBox [0 0 200 200] >>",
        (
            "<< /Type /Page /Parent 2 0 R /Resources << /XObject << /Im 7 0 R "
            "/Im2 8 0 R >> >> /Contents 4 0 R /Annots [5 0 R] >>"
        ),
        content(b"q 40 0 0 40 20 140 cm /Im Do Q"),
        (
            "<< /Type /Annot /Subtype /Square /Rect [120 20 160 60] /AP << /N "
            "6 0 R >> >>"
        ),
        stream(
            "<< /Type /XObject /Subtype /Form /BBox [0 0 40 40] ",
            b"q 40 0 0 40 0 0 cm /Im2 Do Q",
        ),
        stream(
            (
                "<< /Type /XObject /Subtype /Image /Width 2 /Height 2 "
                "/ColorSpace /DeviceGray /BitsPerComponent 8 "
            ),
            b"0@P`",
        ),
        stream(
            (
                "<< /Type /XObject /Subtype /Image /Width 2 /Height 2 "
                "/ColorSpace /DeviceGray /BitsPerComponent 8 "
            ),
            b"\x10 \x80\xc0",
        ),
        (
            "<< /Type /Page /Parent 2 0 R /Resources << /XObject << /Im 7 0 R "
            ">> /Properties << /L 13 0 R >> >> /Contents 10 0 R /Annots [11 0 "
            "R] >>"
        ),
        content(b"q 40 0 0 40 20 140 cm /Im Do Q"),
        (
            "<< /Type /Annot /Subtype /Square /Rect [120 20 160 60] /AP << /N "
            "12 0 R >> >>"
        ),
        stream(
            "<< /Type /XObject /Subtype /Form /BBox [0 0 40 40] ",
            b"/OC /L BDC 0 g 0 0 40 40 re f EMC",
        ),
        "<< /Type /OCG /Name (Hidden) >>",
    ],
    "redact/resources-appearance.pdf": [
        CATALOG,
        "<< /Type /Pages /Kids [3 0 R 9 0 R] /Count 2 /MediaBox [0 0 200 200] >>",
        (
            "<< /Type /Page /Parent 2 0 R /Resources 8 0 R /Contents 4 0 R "
            "/Annots [5 0 R] >>"
        ),
        content(b"q 40 0 0 40 20 140 cm /Im Do Q"),
        (
            "<< /Type /Annot /Subtype /Square /Rect [120 20 160 60] /AP << /N "
            "6 0 R >> >>"
        ),
        stream(
            ("<< /Type /XObject /Subtype /Form /BBox [0 0 40 40] /Resources 8 0 R "),
            b"q 40 0 0 40 0 0 cm /Im Do Q",
        ),
        stream(
            (
                "<< /Type /XObject /Subtype /Image /Width 2 /Height 2 "
                "/ColorSpace /DeviceGray /BitsPerComponent 8 "
            ),
            b"0@P`",
        ),
        "<< /XObject << /Im 7 0 R >> >>",
        (
            "<< /Type /Page /Parent 2 0 R /Resources << /XObject << /Im 7 0 R "
            ">> >> /Contents 10 0 R /Annots [11 0 R] >>"
        ),
        content(b"q 40 0 0 40 20 140 cm /Im Do Q"),
        (
            "<< /Type /Annot /Subtype /Square /Rect [120 20 160 60] /AP << /N "
            "12 0 R >> >>"
        ),
        stream(
            "<< /Type /XObject /Subtype /Form /BBox [0 0 40 40] ",
            b"q 40 0 0 40 0 0 cm /Im Do Q",
        ),
    ],
    "redact/resources-form-elsewhere.pdf": [
        CATALOG,
        (
            "<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R] /Count 3 /MediaBox [0 0 "
            "200 200] >>"
        ),
        "<< /Type /Page /Parent 2 0 R /Resources 8 0 R /Contents 6 0 R >>",
        "<< /Type /Page /Parent 2 0 R /Resources 8 0 R /Contents 7 0 R >>",
        (
            "<< /Type /Page /Parent 2 0 R /Resources << /XObject << /F 10 0 R "
            ">> >> /Contents 11 0 R >>"
        ),
        content(b"q 40 0 0 40 20 20 cm /Im Do Q"),
        content(b"0 0 1 rg 100 100 50 50 re f"),
        "<< /XObject << /Im 9 0 R >> >>",
        stream(
            (
                "<< /Type /XObject /Subtype /Image /Width 4 /Height 4 "
                "/ColorSpace /DeviceGray /BitsPerComponent 8 "
            ),
            b"SHAREDFORMIMAGE1",
        ),
        stream(
            ("<< /Type /XObject /Subtype /Form /BBox [0 0 200 200] /Resources 8 0 R "),
            b"q 40 0 0 40 120 120 cm /Im Do Q",
        ),
        content(b"/F Do"),
    ],
    "redact/resources-form-inline.pdf": [
        CATALOG,
        "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 200 200] >>",
        (
            "<< /Type /Page /Parent 2 0 R /Resources << /XObject << /Im 7 0 R "
            ">> >> /Contents 5 0 R >>"
        ),
        (
            "<< /Type /Page /Parent 2 0 R /Resources << /XObject << /F 8 0 R "
            ">> >> /Contents 6 0 R >>"
        ),
        content(b"q 40 0 0 40 20 20 cm /Im Do Q"),
        content(b"/F Do"),
        stream(
            (
                "<< /Type /XObject /Subtype /Image /Width 4 /Height 4 "
                "/ColorSpace /DeviceGray /BitsPerComponent 8 "
            ),
            b"INLINENAMESECRET",
        ),
        stream(
            (
                "<< /Type /XObject /Subtype /Form /BBox [0 0 200 200] "
                "/Resources << /XObject << /Pic 7 0 R >> >> "
            ),
            b"0 0 1 rg 120 120 40 40 re f",
        ),
    ],
    "redact/resources-form-listed.pdf": [
        CATALOG,
        (
            "<< /Type /Pages /Kids [3 0 R 7 0 R 10 0 R] /Count 3 /MediaBox [0 "
            "0 200 200] /Resources << /XObject << /Im 5 0 R /F 6 0 R >> >> >>"
        ),
        "<< /Type /Page /Parent 2 0 R /Contents 4 0 R >>",
        content(b"q 40 0 0 40 20 20 cm /Im Do Q"),
        stream(
            (
                "<< /Type /XObject /Subtype /Image /Width 4 /Height 4 "
                "/ColorSpace /DeviceGray /BitsPerComponent 8 "
            ),
            b"LISTEDSECRETONE1",
        ),
        stream(
            (
                "<< /Type /XObject /Subtype /Form /BBox [0 0 200 200] "
                "/Resources << /XObject << /Im 5 0 R >> >> "
            ),
            b"q 40 0 0 40 20 20 cm /Im Do Q",
        ),
        "<< /Type /Page /Parent 2 0 R /Resources 9 0 R /Contents 8 0 R >>",
        content(b"q 40 0 0 40 20 20 cm /Im Do Q"),
        "<< /XObject << /Im 12 0 R /G 13 0 R >> >>",
        "<< /Type /Page /Parent 2 0 R /Resources 9 0 R /Contents 11 0 R >>",
        content(b"q Q"),
        stream(
            (
                "<< /Type /XObject /Subtype /Image /Width 4 /Height 4 "
                "/ColorSpace /DeviceGray /BitsPerComponent 8 "
            ),
            b"LISTEDSECRETTWO2",
        ),
        stream(
            "<< /Type /XObject /Subtype /Form /BBox [0 0 200 200] ",
            b"q 40 0 0 40 20 20 cm /Im Do Q",
        ),
    ],
    "redact/resources-icons.pdf": [
        (
            "<< /Type /Catalog /Pages 2 0 R /Names << /Templates << /Names "
            "[(T) 10 0 R] >> >> /AcroForm << /Fields [9 0 R] >> >>"
        ),
        "<< /Type /Pages /Kids [3 0 R 7 0 R] /Count 2 /MediaBox [0 0 200 200] >>",
        (
            "<< /Type /Page /Parent 2 0 R /Resources << /XObject << /I 5 0 R "
            "/T 6 0 R >> >> /Contents 4 0 R >>"
        ),
        content(b"q 1 0 0 1 10 10 cm /I Do /T Do Q"),
        stream(
            "<< /Type /XObject /Subtype /Form /BBox [0 0 40 40] ",
            b"0 0 1 rg 1.2345 1.2345 30 30 re f",
        ),
        stream(
            "<< /Type /XObject /Subtype /Form /BBox [0 0 40 40] ",
            b"0 1 0 rg 2.3456 2.3456 30 30 re f",
        ),
        "<< /Type /Page /Parent 2 0 R /Contents 8 0 R /Annots [9 0 R] >>",
        content(b"q Q"),
        (
            "<< /Type /Annot /Subtype /Widget /FT /Btn /Ff 65536 /T (B) /Rect "
            "[100 100 140 140] /P 7 0 R /MK << /I 5 0 R >> >>"
        ),
        (
            "<< /Type /Page /MediaBox [0 0 200 200] /Resources << /XObject << "
            "/T 6 0 R >> >> /Contents 11 0 R >>"
        ),
        content(b"/T Do"),
    ],
    "redact/resources-many-pages.pdf": [
        CATALOG,
        f"<< /Type /Pages /Kids [{refs(range(4, 452, 3))}] /Count 150 /MediaBox "
        "[0 0 200 200] /Resources << /XObject << "
        + " ".join(f"/Im{i} 3 0 R" for i in range(150))
        + " >> >> >>",
        stream(
            "<< /Type /XObject /Subtype /Image /Width 4 /Height 4 /ColorSpace "
            "/DeviceGray /BitsPerComponent 8 ",
            b"MANYPAGESSECRET1",
        ),
        *[
            body
            for i in range(150)
            for body in [
                f"<< /Type /Page /Parent 2 0 R /Contents {3 * i + 6} 0 R /Annots "
                f"[{3 * i + 5} 0 R] >>".encode(),
                b"<< /Type /Annot /Subtype /Redact /Rect [0 0 70 70] >>",
                content(
                    f"q 50 0 0 50 10 10 cm /Im{i} Do Q".encode()
                    + b" 0 0 m 1 1 l S" * 20
                ),
            ]
        ],
    ],
    "redact/resources-mask-elsewhere.pdf": [
        CATALOG,
        "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 200 200] >>",
        (
            "<< /Type /Page /Parent 2 0 R /Resources << /ExtGState << /M 7 0 R "
            ">> >> /Contents 5 0 R >>"
        ),
        (
            "<< /Type /Page /Parent 2 0 R /Resources << /ExtGState << /N 9 0 R "
            ">> >> /Contents 6 0 R >>"
        ),
        content(b"q /M gs 0 0 0 rg 20 20 60 60 re f Q"),
        content(b"0 0 1 rg 120 120 40 40 re f"),
        "<< /Type /ExtGState /SMask << /Type /Mask /S /Luminosity /G 8 0 R >> >>",
        stream(
            (
                "<< /Type /XObject /Subtype /Form /BBox [0 0 200 200] /Group "
                "<< /S /Transparency /CS /DeviceGray >> /Resources << /Font << "
                "/F 10 0 R >> >> "
            ),
            b"1 g BT /F 5 Tf 25 40 Td (MASKGROUPSECRET) Tj ET",
        ),
        "<< /Type /ExtGState /SMask << /Type /Mask /S /Luminosity /G 8 0 R >> >>",
        type3(65, 90, 11, glyph="r", encoding="/Type /Encoding "),
        content(b"1000 0 0 0 1000 1000 d1 0 0 1000 1000 re f"),
    ],
    "redact/resources-page-damaged.pdf": [
        CATALOG,
        (
            "<< /Type /Pages /Kids [3 0 R 6 0 R 7 0 R] /Count 3 /MediaBox [0 0 "
            "200 200] >>"
        ),
        (
            "<< /Type /Page /Parent 2 0 R /Resources << /XObject << /Im 5 0 R "
            ">> >> /Contents 4 0 R >>"
        ),
        content(b"q 40 0 0 40 20 20 cm /Im Do Q"),
        stream(
            (
                "<< /Type /XObject /Subtype /Image /Width 4 /Height 4 "
                "/ColorSpace /DeviceGray /BitsPerComponent 8 "
            ),
            b"DAMAGEDSECRETIMG",
        ),
        (
            "<< /Type /Page /Parent 2 0 R /Resources << /XObject << /Im 5 0 R "
            ">> >> /Contents 9 >>"
        ),
        "<< /Type /Page /Parent 9 /Contents 8 0 R >>",
        content(b"q 40 0 0 40 20 20 cm /Im Do Q"),
    ],
    "redact/resources-pattern-unnamed.pdf": [
        CATALOG,
        "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 200 200] >>",
        (
            "<< /Type /Page /Parent 2 0 R /Resources << /XObject << /Im 5 0 R "
            "/Im2 6 0 R >> /Pattern << /P 7 0 R >> >> /Contents 4 0 R >>"
        ),
        content(b"q 40 0 0 40 20 140 cm /Im Do Q /Pattern cs /P scn 120 20 80 80 re f"),
        stream(
            (
                "<< /Type /XObject /Subtype /Image /Width 2 /Height 2 "
                "/ColorSpace /DeviceGray /BitsPerComponent 8 "
            ),
            b"0@P`",
        ),
        stream(
            (
                "<< /Type /XObject /Subtype /Image /Width 2 /Height 2 "
                "/ColorSpace /DeviceGray /BitsPerComponent 8 "
            ),
            b"\x10 \x80\xc0",
        ),
        stream(
            (
                "<< /Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 "
                "/BBox [0 0 20 20] /XStep 20 /YStep 20 "
            ),
            b"q 20 0 0 20 0 0 cm /Im2 Do Q",
        ),
    ],
    "redact/resources-procedures.pdf": [
        CATALOG,
        (
            "<< /Type /Pages /Kids [3 0 R 8 0 R 10 0 R] /Count 3 /MediaBox [0 "
            "0 200 200] /Resources << /XObject << /Im1 5 0 R >> /Font << /T 6 "
            "0 R >> /ExtGState << /GS << /SMask << /S /Luminosity /G 12 0 R >> "
            ">> >> >> >>"
        ),
        "<< /Type /Page /Parent 2 0 R /Contents 4 0 R >>",
        content(b"q 50 0 0 50 10 10 cm /Im1 Do Q"),
        stream(
            (
                "<< /Type /XObject /Subtype /Image /Width 1 /Height 1 "
                "/ColorSpace /DeviceGray /BitsPerComponent 8 "
            ),
            b"\x80",
        ),
        (
            "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1000 1000] "
            "/FontMatrix [0.001 0 0 0.001 0 0] /CharProcs << /a 7 0 R >> "
            "/Encoding << /Type /Encoding /Differences [97 /a] >> /FirstChar "
            "97 /LastChar 97 /Widths [1000] >>"
        ),
        content(b"1000 0 d0 q 1000 0 0 1000 0 0 cm /Im1 Do Q"),
        "<< /Type /Page /Parent 2 0 R /Contents 9 0 R >>",
        content(b"BT /T 50 Tf 10 100 Td (a) Tj ET"),
        "<< /Type /Page /Parent 2 0 R /Contents 11 0 R >>",
        content(b"/GS gs 0 0 1 rg 0 0 200 200 re f"),
        stream(
            (
                "<< /Type /XObject /Subtype /Form /BBox [0 0 200 200] /Group "
                "<< /S /Transparency /CS /DeviceGray >> "
            ),
            b"q 100 0 0 100 50 50 cm /Im1 Do Q",
        ),
    ],
    "redact/resources-shared.pdf": [
        CATALOG,
        (
            "<< /Type /Pages /Kids [3 0 R 6 0 R 10 0 R 13 0 R] /Count 4 "
            "/MediaBox [0 0 200 200] /Resources << /XObject << /Im 5 0 R >> >> "
            ">>"
        ),
        "<< /Type /Page /Parent 2 0 R /Contents 4 0 R >>",
        content(b"q 40 0 0 40 20 20 cm /Im Do Q"),
        stream(
            (
                "<< /Type /XObject /Subtype /Image /Width 4 /Height 4 "
                "/ColorSpace /DeviceGray /BitsPerComponent 8 "
            ),
            b"INHERITEDSECRET1",
        ),
        "<< /Type /Page /Parent 2 0 R /Resources 8 0 R /Contents 9 0 R >>",
        stream(
            (
                "<< /Type /XObject /Subtype /Image /Width 4 /Height 4 "
                "/ColorSpace /DeviceGray /BitsPerComponent 8 "
            ),
            b"SHAREDSECRETIMG1",
        ),
        "<< /XObject << /Im 7 0 R /Keep 11 0 R >> >>",
        content(b"q 40 0 0 40 20 20 cm /Im Do Q"),
        "<< /Type /Page /Parent 2 0 R /Resources 8 0 R /Contents 12 0 R >>",
        stream(
            (
                "<< /Type /XObject /Subtype /Image /Width 4 /Height 4 "
                "/ColorSpace /DeviceGray /BitsPerComponent 8 "
            ),
            b"SHAREDKEEPIMAGE1",
        ),
        content(b"q 40 0 0 40 120 120 cm /Keep Do Q"),
        "<< /Type /Page /Parent 2 0 R /Resources 14 0 R /Contents 15 0 R >>",
        "<< /XObject << /F 16 0 R /Im 17 0 R >> >>",
        content(b"/F Do"),
        stream(
            ("<< /Type /XObject /Subtype /Form /BBox [0 0 200 200] /Resources 14 0 R "),
            b"q 40 0 0 40 20 20 cm /Im Do Q",
        ),
        stream(
            (
                "<< /Type /XObject /Subtype /Image /Width 4 /Height 4 "
                "/ColorSpace /DeviceGray /BitsPerComponent 8 "
            ),
            b"FORMSHAREDSECRET",
        ),
    ],
    "redact/resources-unused.pdf": [
        CATALOG,
        "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 200 200] >>",
        (
            "<< /Type /Page /Parent 2 0 R /Resources << /XObject << /Fm 6 0 R "
            "/Im 7 0 R >> >> /Contents 5 0 R >>"
        ),
        (
            "<< /Type /Page /Parent 2 0 R /Resources << /XObject << /Other 6 0 "
            "R /Pic 7 0 R >> >> /Contents 8 0 R >>"
        ),
        content(b"q 40 0 0 40 20 20 cm /Im Do Q /Fm Do"),
        stream(
            (
                "<< /Type /XObject /Subtype /Form /BBox [0 0 200 200] "
                "/Resources << /Font << /F 9 0 R >> >> "
            ),
            b"0 g BT /F 5 Tf 20 40 Td (FORMSECRETX) Tj ET",
        ),
        stream(
            (
                "<< /Type /XObject /Subtype /Image /Width 4 /Height 4 "
                "/ColorSpace /DeviceGray /BitsPerComponent 8 "
            ),
            b"UNUSEDNAMESECRET",
        ),
        content(b"0 0 1 rg 100 100 50 50 re f"),
        type3(65, 90, 10, glyph="r", encoding="/Type /Encoding "),
        content(b"1000 0 0 0 1000 1000 d1 0 0 1000 1000 re f"),
    ],
    "redact/rotated.pdf": [
        CATALOG,
        TREE,
        (
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] /Resources "
            "<< /Font << /F 5 0 R >> >> /Contents 4 0 R /CropBox [50 20 250 "
            "180] /Rotate 90 >>"
        ),
        content(
            b"0 0 0 rg BT /F 10 Tf 100 100 Td (ROTSECRET) Tj ET BT /F 10 Tf 100 140 Td "
            b"(ROTKEEP) Tj ET"
        ),
        type3(32, 122, 6),
        GLYPH,
    ],
    "redact/shading-mesh.pdf": [
        CATALOG,
        "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>",
        page("/Resources << /Shading << /Sh 7 0 R >> >> /Contents 5 0 R"),
        page("/Resources << /Pattern << /P 8 0 R >> >> /Contents 6 0 R"),
        content(b"/Sh sh"),
        content(b"/Pattern cs /P scn 0 0 200 200 re f"),
        stream(
            (
                "<< /ShadingType 4 /ColorSpace /DeviceRGB /BitsPerCoordinate 8 "
                "/BitsPerComponent 8 /BitsPerFlag 8 /Decode [0 200 0 200 0 1 0 1 0 1] "
            ),
            bytes([0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 255, 0, 0, 0, 255, 0, 0, 255])
            + b"SECRET",
        ),
        "<< /Type /Pattern /PatternType 2 /Shading 7 0 R >>",
    ],
    "redact/shading-pattern.pdf": [
        CATALOG,
        TREE,
        page(
            "/Resources << /Shading << /Sh 5 0 R >> /Pattern << /P0 6 0 R /P1 7 0 R >> "
            ">> /Contents 4 0 R"
        ),
        content(
            b"q 0 140 200 50 re W n /Sh sh Q /Pattern cs /P0 scn 0 80 200 40 re f "
            b"/Pattern cs /P1 scn 0 20 200 40 re f"
        ),
        (
            "<< /ShadingType 2 /ColorSpace /DeviceRGB /Coords [0 0 200 0] "
            "/Function << /FunctionType 2 /Domain [0 1] /C0 [1 0 0] /C1 [0 0 "
            "1] /N 1 >> >>"
        ),
        (
            "<< /Type /Pattern /PatternType 2 /Shading << /ShadingType 2 "
            "/ColorSpace /DeviceRGB /Coords [0 0 200 0] /Function << "
            "/FunctionType 2 /Domain [0 1] /C0 [0 1 0] /C1 [0 0 1] /N 1 >> >> "
            ">>"
        ),
        stream(
            (
                "<< /Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 "
                "/BBox [0 0 10 10] /XStep 10 /YStep 10 /Resources << >> "
            ),
            b"0 0 0 rg 0 0 5 5 re f",
        ),
    ],
    "redact/singular.pdf": [
        CATALOG,
        TREE,
        page("/Contents 4 0 R"),
        content(
            b"q 1 0 0 0 0 50 cm 0 0 m 100 0 l 100 10 l f 0 0 100 5 re W"
            b" n Q 0 0 1 rg 150 150 20 20 re f"
        ),
    ],
    # Helvetica 20 wide and 100 high, whose outlines reach no higher than 123.7.
    "redact/standard-face-bbox.pdf": [
        CATALOG,
        TREE,
        page("/Resources << /Font << /F 5 0 R >> >> /Contents 4 0 R"),
        content(b"0 0 0 rg BT /F 1 Tf 20 0 0 100 20 50 Tm (SECRETKEEP) Tj ET"),
        "<< /Type /Font /Subtype /Type1 /BaseFont /SLTEST+Helvetica >>",
    ],
    "redact/standard-missing-glyph.pdf": [
        CATALOG,
        TREE,
        page("/Resources << /Font << /F 5 0 R >> >> /Contents 4 0 R"),
        content(b"0 0 0 rg BT /F 20 Tf 20 100 Td (S*CRETKEEP) Tj ET"),
        (
            "<< /Type /Font /Subtype /Type1 /BaseFont /SLTEST+Helvetica /Encoding "
            "<< /Differences [42 /Ccaron] >> >>"
        ),
    ],
    "redact/standard-not-embedded.pdf": [
        CATALOG,
        TREE,
        page("/Resources << /Font << /F 5 0 R >> >> /Contents 4 0 R"),
        content(b"0 0 0 rg BT /F 10 Tf 20 100 Td (SECRETKEEP) Tj ET"),
        (
            "<< /Type /Font /Subtype /Type1 /BaseFont /Times-Roman /FirstChar 32 "
            f"/LastChar 122 /Widths [{' '.join(['1000'] * 91)}] >>"
        ),
    ],
    "redact/standard-built-in.pdf": [
        *pair("/Font << /F 7 0 R >>", shown(b"KEEPSECRET"), shown(b"KEEPXTEXT")),
        (
            "<< /Type /Font /Subtype /Type1 /BaseFont /ABCDEF+Helvetica "
            "/FontDescriptor 8 0 R >>"
        ),
        described("ABCDEF+Helvetica", 9),
        program(
            encoding=b"256 array 0 1 255 {1 index exch /.notdef put} for "
            + b"".join(b"dup %d /W put " % code for code in b"CEKPRST")
            + b"readonly",
            glyphs=(("W", b"\xfa\x44"),),
        ),
    ],
    # Helvetica's letters as its program's Gcaron, 1000 wide, which its face lacks.
    "redact/standard-program-widths.pdf": [
        CATALOG,
        TREE,
        page("/Resources << /Font << /F 5 0 R >> >> /Contents 4 0 R"),
        content(b"0 0 0 rg BT /F 10 Tf 20 100 Td (SECRETKEEP) Tj ET"),
        (
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding << "
            f"/Differences [65{' /Gcaron' * 26}] >> /FontDescriptor 6 0 R >>"
        ),
        described("Helvetica", 7),
        program(glyphs=(("Gcaron", b"\xfa\x7c"),)),
    ],
    "redact/structure-copied.pdf": [
        (
            "<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 6 0 R /MarkInfo << "
            "/Marked true >> >>"
        ),
        TREE,
        page(
            "/Resources << /XObject << /Fm 5 0 R /Fm2 9 0 R /Im 12 0 R /Im2 13 0 R >> "
            ">> /Contents 4 0 R /Annots [10 0 R]"
        ),
        content(
            b"/Fm Do /Fm2 Do q 100 0 0 40 50 50 cm /Im Do Q q 30 0 0 30"
            b" 30 30 cm /Im2 Do Q"
        ),
        stream(
            ("<< /Type /XObject /Subtype /Form /BBox [0 0 200 200] /StructParent 0 "),
            b"0 0 0 RG 23.4567 23.4567 m 61.2345 61.2345 l S",
        ),
        (
            "<< /Type /StructTreeRoot /K [7 0 R 11 0 R 14 0 R 15 0 R] "
            "/ParentTree 8 0 R /ParentTreeNextKey 4 >>"
        ),
        (
            "<< /Type /StructElem /S /Figure /P 6 0 R /Pg 3 0 R /K << /Type "
            "/OBJR /Obj 5 0 R >> >>"
        ),
        "<< /Nums [0 7 0 R 1 [11 0 R] 2 14 0 R 3 15 0 R] >>",
        stream(
            ("<< /Type /XObject /Subtype /Form /BBox [0 0 200 200] /StructParents 1 "),
            (b"/P <</MCID 0>> BDC 0 0 0 RG 24.5678 24.5678 m 62.3456 62.3456 l S EMC"),
        ),
        (
            "<< /Type /Annot /Subtype /Redact /Rect [10 10 90 90] /IC [0 0 0] "
            "/P 3 0 R >>"
        ),
        (
            "<< /Type /StructElem /S /Figure /P 6 0 R /Pg 3 0 R /K << /Type "
            "/MCR /Stm 9 0 R /MCID 0 >> >>"
        ),
        stream(
            (
                "<< /Type /XObject /Subtype /Image /Width 16 /Height 1 "
                "/ColorSpace /DeviceGray /BitsPerComponent 8 /StructParent 2 "
            ),
            b"PARTIALIMAGESECR",
        ),
        stream(
            (
                "<< /Type /XObject /Subtype /Image /Width 16 /Height 1 "
                "/ColorSpace /DeviceGray /BitsPerComponent 8 /StructParent 3 "
            ),
            b"WHOLEIMAGESECRET",
        ),
        (
            "<< /Type /StructElem /S /Figure /P 6 0 R /Pg 3 0 R /K << /Type "
            "/OBJR /Obj 12 0 R >> >>"
        ),
        (
            "<< /Type /StructElem /S /Figure /P 6 0 R /Pg 3 0 R /K << /Type "
            "/OBJR /Obj 13 0 R >> /Alt (IMAGEALTGONE) >>"
        ),
    ],
    "redact/structure-form.pdf": [
        (
            "<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 6 0 R /MarkInfo << "
            "/Marked true >> >>"
        ),
        TREE,
        page("/Resources << /XObject << /Fm 5 0 R >> >> /Contents 4 0 R"),
        content(b"/Fm Do"),
        stream(
            ("<< /Type /XObject /Subtype /Form /BBox [0 0 200 200] /StructParent 0 "),
            b"0 0 0 RG 20 20 m 60 60 l S",
        ),
        "<< /Type /StructTreeRoot /K 7 0 R /ParentTree 8 0 R /ParentTreeNextKey 1 >>",
        (
            "<< /Type /StructElem /S /Figure /P 6 0 R /Pg 3 0 R /K << /Type "
            "/OBJR /Obj 5 0 R >> /Alt (FORMFIGUREGONE) >>"
        ),
        "<< /Nums [0 7 0 R] >>",
    ],
    "redact/structure-no-limits.pdf": [
        (
            "<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 6 0 R /MarkInfo << "
            "/Marked true >> >>"
        ),
        TREE,
        page("/Resources << >> /Contents 4 0 R /StructParents 0 /Annots [5 0 R]"),
        content(b"/P << /MCID 0 >> BDC 0 0 1 rg 60 60 20 20 re f EMC"),
        "<< /Type /Annot /Subtype /Redact /Rect [40 40 100 100] >>",
        "<< /Type /StructTreeRoot /K 7 0 R /ParentTree 8 0 R >>",
        (
            "<< /Type /StructElem /S /P /P 6 0 R /Pg 3 0 R /K 0 /ActualText "
            "(NOLIMITSSECRET) >>"
        ),
        "<< /Kids [9 0 R] >>",
        "<< /Nums [0 [7 0 R]] >>",
    ],
    "redact/structure.pdf": [
        (
            "<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 7 0 R /MarkInfo << "
            "/Marked true >> >>"
        ),
        TREE,
        page(
            "/Resources << /Font << /F 5 0 R >> >> /Contents 4 0 R /StructParents 0 "
            "/Annots [13 0 R]"
        ),
        content(
            b"0 0 0 rg /P << /MCID 0 >> BDC BT /F 10 Tf 20 150 Td (UNDERTEXT) Tj ET "
            b"EMC /P << /MCID 1 >> BDC BT /F 10 Tf 20 40 Td (OUTSIDETEXT) Tj ET EMC"
        ),
        type3(32, 122, 6),
        GLYPH,
        (
            "<< /Type /StructTreeRoot /K 8 0 R /ParentTree 12 0 R "
            "/ParentTreeNextKey 2 /ClassMap << /CLASSKEPT << /O /Layout "
            "/TextAlign /Center >> >> >>"
        ),
        (
            "<< /Type /StructElem /S /Document /P 7 0 R /K [9 0 R 10 0 R 11 0 "
            "R] /Alt (DOCALTGONE) /T (DOCTITLEKEPT) /C /DOCCLASSKEPT /A [14 0 R << /O "
            "/Layout /Height 93.125 /Placement /DOCPLACEKEPT >>] >>"
        ),
        (
            "<< /Type /StructElem /S /P /P 8 0 R /Pg 3 0 R /K 0 /ActualText "
            "(STRUCTGONE) /Alt (STRUCTALTGONE) /T (TITLEGONE) /Phoneme (PHONEMEGONE) "
            "/PhoneticAlphabet /ipa /C /CLASSGONE /A << /O /Layout /BBox [20 150 "
            "110 160] /Width 90.125 >> >>"
        ),
        (
            "<< /Type /StructElem /S /P /P 8 0 R /Pg 3 0 R /K 1 /ActualText "
            "(STRUCTKEPT) /T (TITLEKEPT) /C /CLASSKEPT /A << /O /Layout /Width "
            "91.125 >> >>"
        ),
        (
            "<< /Type /StructElem /S /Link /P 8 0 R /Pg 3 0 R /K << /Type "
            "/OBJR /Obj 13 0 R >> /Alt (LINKALTGONE) >>"
        ),
        "<< /Nums [0 [9 0 R 10 0 R] 1 11 0 R] >>",
        (
            "<< /Type /Annot /Subtype /Link /Rect [18 145 120 165] /Border [0 "
            "0 0] /StructParent 1 /P 3 0 R >>"
        ),
        "<< /O /List /ListNumbering /DOCLISTKEPT /Width 92.125 /BBox [1 2 3 94.125] >>",
    ],
    "redact/text-clip.pdf": [
        CATALOG,
        TREE,
        page("/Resources << /Font << /F 5 0 R >> >> /Contents 4 0 R"),
        content(
            b"BT /F 10 Tf 7 Tr 10 100 Td (CLIPSECRET) Tj ET 0 0 1 rg 0 0 200 200 re f"
        ),
        *SLTEST,
    ],
    "redact/text-embedded.pdf": [
        CATALOG,
        TREE,
        (
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 220 200] /Resources "
            "<< /Font << /F 5 0 R >> >> /Contents 4 0 R >>"
        ),
        content(
            b"0 0 0 rg BT /F 10 Tf 10 100 Td [(KEEPB) -1000 (SECRETB) -"
            b"1000 (TAILB)] TJ ET"
        ),
        *SLTEST,
    ],
    "redact/text-gaps.pdf": gaps(GAPS),
    "redact/text-invisible.pdf": gaps(INVISIBLE),
    "redact/text-hidden.pdf": [
        (
            "<< /Type /Catalog /Pages 2 0 R /OCProperties << /OCGs [7 0 R] /D "
            "<< /OFF [7 0 R] >> >> >>"
        ),
        TREE,
        page(
            "/Resources << /Font << /F 5 0 R >> /Properties << /L 7 0 R >> >> "
            "/Contents 4 0 R"
        ),
        content(
            b"0 0 0 rg BT /F 10 Tf 3 Tr 20 150 Td (HIDDENINK) Tj 0 Tr ET q 0 0 1 1 re "
            b"W n BT /F 10 Tf 20 120 Td (CLIPPEDINK) Tj ET Q /OC /L BDC BT /F 10 Tf 20 "
            b"90 Td (LAYEREDINK) Tj ET EMC BT /F 10 Tf 20 40 Td (VISIBLEKEEP) Tj ET"
        ),
        type3(32, 122, 6),
        GLYPH,
        "<< /Type /OCG /Name (L) >>",
    ],
    "redact/text-outside.pdf": [
        CATALOG,
        TREE,
        page("/Contents 4 0 R"),
        content(b"(OUTSIDESECRET) Tj"),
    ],
    "redact/text-show-malformed.pdf": [
        CATALOG,
        "<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R] /Count 3 >>",
        page("/Resources << /Font << /F 9 0 R >> >> /Contents 6 0 R"),
        page("/Resources << /Font << /F 9 0 R >> >> /Contents 7 0 R"),
        page("/Resources << /Font << /F 9 0 R >> >> /Contents 8 0 R"),
        content(
            b"0 0 0 rg BT /F 10 Tf 12 TL 20 150 Td 50000 Tj (SECRETA) Tj 50000 ' "
            b"(SECRETB) Tj T* (KEEPA) Tj ET"
        ),
        content(b"0 0 0 rg BT /F 10 Tf 20 150 Td BT (SECRETC) Tj ET"),
        content(b"0 0 0 rg BT /F 10 Tf 20 150 Td (XY) TJ (KEEPC) Tj ET"),
        type3(32, 122, 10),
        GLYPH,
    ],
    "redact/text-size-zero.pdf": [
        CATALOG,
        TREE,
        page("/Resources << /Font << /F 5 0 R >> >> /Contents 4 0 R"),
        content(
            b"0 0 0 rg BT /F 0 Tf 4 Tc 10 100 Td (ZEROSIZED) Tj /F 10 Tf 0 Tc (A) Tj ET"
        ),
        type3(65, 90, 6),
        GLYPH,
    ],
    "redact/text-state.pdf": gaps(STATES),
    "redact/text-stroked-miter.pdf": [
        CATALOG,
        TREE,
        page("/Resources << /Font << /F 5 0 R >> >> /Contents 4 0 R"),
        content(b"0 0 0 RG 8 w BT /F 10 Tf 1 Tr 1 0 3 1 10 100 Tm (A) Tj ET"),
        *SLTEST,
    ],
    "redact/text-stroked.pdf": [
        CATALOG,
        TREE,
        page("/Resources << /Font << /F 5 0 R >> >> /Contents 4 0 R"),
        content(b"0 0 0 RG 8 w BT /F 20 Tf 1 Tr 62 100 Td (STROKEPARTLY) Tj ET"),
        *SLTEST,
    ],
    "redact/text-type3-nested.pdf": [
        CATALOG,
        TREE,
        (
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 200] /Resources << /Font "
            "<< /FA 5 0 R /GB 6 0 R >> /XObject << /X 9 0 R >> >> /Contents 4 0 R >>"
        ),
        content(
            b"0 g BT /GB 10 Tf 20 150 Td (A) Tj ET BT /FA 10 Tf 20 100 Td (SECRET) "
            b"Tj ET"
        ),
        type3(32, 122, 7).replace(
            "/Resources << >>",
            "/Resources << /Font << /GB 6 0 R >> /XObject << /X 10 0 R >> >>",
        ),
        type3(32, 122, 8).replace(" /Resources << >>", ""),
        content(b"1000 0 d0 BT /GB 1000 Tf (A) Tj ET"),
        content(b"1000 0 d0 /X Do"),
        stream(
            "<< /Type /XObject /Subtype /Form /BBox [0 0 1000 1000] ",
            b"100 100 800 800 re f",
        ),
        stream(
            "<< /Type /XObject /Subtype /Form /BBox [0 0 20000 1000] ",
            b"0 0 20000 1000 re f",
        ),
    ],
    "redact/text-type3-procedure.pdf": [
        CATALOG,
        (
            "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 200 "
            "200] /Resources << /Font << /F 7 0 R >> >> >>"
        ),
        "<< /Type /Page /Parent 2 0 R /Contents 5 0 R >>",
        "<< /Type /Page /Parent 2 0 R /Contents 6 0 R >>",
        content(b"0 g BT /F 50 Tf 20 20 Td (A) Tj ET"),
        content(b"0 g BT /F 50 Tf 20 20 Td (B) Tj ET"),
        (
            "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1000 1000] "
            "/FontMatrix [0.001 0 0 0.001 0 0] /FirstChar 65 /LastChar 66 "
            "/Widths [1000 1000] /Encoding << /Type /Encoding /Differences [65 "
            "/a /b] >> /CharProcs << /a 8 0 R /b 9 0 R >> /Resources << /Font "
            "<< /G 10 0 R >> /XObject << /Im 12 0 R >> >> >>"
        ),
        content(b"1000 0 d0 BT /G 80 Tf 0 0 Td (INNERSECRET) Tj ET"),
        content(b"1000 0 d0 q 1000 0 0 1000 0 0 cm /Im Do Q"),
        type3(65, 90, 11, glyph="r", encoding="/Type /Encoding "),
        content(b"1000 0 0 0 1000 1000 d1 0 0 1000 1000 re f"),
        stream(
            (
                "<< /Type /XObject /Subtype /Image /Width 4 /Height 4 "
                "/ColorSpace /DeviceGray /BitsPerComponent 8 "
            ),
            b"GLYPHIMAGESECRET",
        ),
    ],
    "redact/text-type3-shared.pdf": [
        CATALOG,
        TREE,
        (
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 200] /Resources << /Font "
            "<< /FA 5 0 R /FB 6 0 R >> >> /Contents 4 0 R >>"
        ),
        content(
            b"0 g BT /FA 10 Tf 20 150 Td (A) Tj ET BT /FB 10 Tf 20 100 Td (SECRET) "
            b"Tj ET"
        ),
        type3(32, 122, 7).replace(
            "/Resources << >>", "/Resources << /XObject << /X 8 0 R >> >>"
        ),
        type3(32, 122, 7).replace(
            "/Resources << >>", "/Resources << /XObject << /X 9 0 R >> >>"
        ),
        content(b"1000 0 d0 /X Do"),
        stream(
            "<< /Type /XObject /Subtype /Form /BBox [0 0 1000 1000] ",
            b"100 100 800 800 re f",
        ),
        stream(
            "<< /Type /XObject /Subtype /Form /BBox [0 0 20000 1000] ",
            b"0 0 20000 1000 re f",
        ),
    ],
    "redact/text-type3-width.pdf": [
        CATALOG,
        TREE,
        page("/Resources << /Font << /F 6 0 R >> >> /Contents 4 0 R /Annots [5 0 R]"),
        content(
            b"0 g 0 G 1 w BT /F 20 Tf 10 150 Td (FARKEPT) Tj ET 600 w BT /F 20 Tf 20 "
            b"50 Td (NEARGONE) Tj ET"
        ),
        "<< /Type /Annot /Subtype /Redact /Rect [110.5 40 130 80] /P 3 0 R >>",
        (
            "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 500 1000] "
            "/FontMatrix [0.001 0 0 0.001 0 0] /CharProcs << /a 7 0 R >> "
            "/Encoding << /Type /Encoding /Differences [65 /a /a /a /a /a /a "
            "/a /a /a /a /a /a /a /a /a /a /a /a /a /a /a /a /a /a /a /a] >> "
            "/FirstChar 65 /LastChar 90 /Widths [500 500 500 500 500 500 500 "
            "500 500 500 500 500 500 500 500 500 500 500 500 500 500 500 500 "
            "500 500 500] /Resources << >> >>"
        ),
        content(b"500 0 d0 250 100 m 250 900 l S"),
    ],
    "redact/text-type3.pdf": [
        CATALOG,
        TREE,
        page("/Resources << /Font << /F 5 0 R /G 7 0 R >> >> /Contents 4 0 R"),
        content(
            b"0 0 0 rg BT /F 10 Tf 20 170 Td (KEEPTHREE) Tj ET BT /F 10 Tf 20 120 Td "
            b"(HALFSEEN) Tj ET BT /G 10 Tf 10 60 Td (GHOSTINK) Tj ET"
        ),
        type3(32, 122, 6),
        GLYPH,
        type3(32, 122, 8, glyph="w").replace("[0 0 1000", "[0 0 11000"),
        content(b"1000 0 10000 100 11000 900 d1 10000 100 1000 800 re f"),
    ],
    "redact/text-type3-widths-absent.pdf": [
        CATALOG,
        TREE,
        page("/Resources << /Font << /F 5 0 R >> >> /Contents 4 0 R"),
        content(b"0 0 0 rg BT /F 10 Tf 20 100 Td (KEEPSECRET) Tj ET"),
        type3(32, 122, 6).replace(f"/Widths [{' '.join(['1000'] * 91)}] ", ""),
        GLYPH,
    ],
    "redact/text-widths-absent.pdf": [
        CATALOG,
        TREE,
        page("/Resources << /Font << /F 5 0 R >> >> /Contents 4 0 R"),
        content(b"0 0 0 rg BT /F 10 Tf 20 100 Td (KEEPSECRET) Tj ET"),
        (
            "<< /Type /Font /Subtype /Type1 /BaseFont /SLTest /Encoding << "
            f"/Differences [65{' /A' * 26}] >> /FontDescriptor 6 0 R >>"
        ),
        *SLTEST[1:],
    ],
    # The third page's text paints nothing.
    "redact/text-widths-first.pdf": [
        CATALOG,
        "<< /Type /Pages /Kids [3 0 R 4 0 R 11 0 R] /Count 3 >>",
        *pair(
            "/Font << /F 7 0 R /G 8 0 R >>",
            shown(b"keepsecret"),
            shown(b"KEEPTEXT", b"G"),
        )[2:],
        (
            "<< /Type /Font /Subtype /Type1 /BaseFont /SLTest /FirstChar 32.0 "
            f"/LastChar 122 /Widths [{THOUSANDS}] {LOWER} /FontDescriptor 9 0 R >>"
        ),
        (
            "<< /Type /Font /Subtype /Type1 /BaseFont /SLTest /LastChar 122 "
            f"/Widths [{THOUSANDS}] {UPPER} /FontDescriptor 9 0 R >>"
        ),
        described("SLTest", 10),
        program(),
        page("/Resources << /Font << /G 8 0 R >> >> /Contents 12 0 R"),
        content(b"BT /G 10 Tf 3 Tr 20 100 Td (KEEPTEXT) Tj ET"),
    ],
    "redact/text-widths-null.pdf": [
        *pair("/Font << /F 7 0 R >>", shown(b"KEEPSECRET"), shown(b"KEEPZTEXT")),
        (
            "<< /Type /Font /Subtype /Type1 /BaseFont /SLTest /FirstChar 32 /LastChar "
            f"122 /Widths [{' '.join(['1000'] * 58)} null {' '.join(['1000'] * 32)}] "
            f"{UPPER} /FontDescriptor 8 0 R >>"
        ),
        described("SLTest", 9),
        program(),
    ],
    "redact/text-widths-malformed.pdf": [
        CATALOG,
        TREE,
        page("/Resources << /Font << /F 5 0 R >> >> /Contents 4 0 R"),
        content(b"0 0 0 rg BT /F 10 Tf 20 100 Td (KEEPSECRET) Tj ET"),
        (
            "<< /Type /Font /Subtype /TrueType /BaseFont /SLSans /FontDescriptor 6 0 R "
            "/FirstChar 32 /LastChar 122 /Widths 1000 >>"
        ),
        SANS,
    ],
    "redact/text-widths-standard.pdf": [
        CATALOG,
        TREE,
        page("/Resources << /Font << /F 5 0 R >> >> /Contents 4 0 R"),
        content(b"0 0 0 rg BT /F 10 Tf 20 100 Td (KEEPSECRET) Tj ET"),
        (
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding << "
            f"/Differences [65{' /A' * 26}] >> /FontDescriptor 6 0 R >>"
        ),
        *SLTEST[1:],
    ],
    "redact/widgets-many.pdf": [
        "<< /Type /Catalog /Pages 2 0 R /AcroForm 5 0 R >>",
        TREE,
        (
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R "
            f"/Annots [{refs(range(6, 206))}] >>"
        ),
        content(b""),
        f"<< /Fields [{refs(range(6, 206))}] >>",
        *[
            f"<< /Type /Annot /Subtype /Widget /FT /Tx /T (f{n}) /Rect [20 20 40 40] "
            "/P 3 0 R >>"
            for n in range(6, 206)
        ],
    ],
    "redact/xobject-untyped.pdf": [
        CATALOG,
        TREE,
        page(
            "/Resources << /XObject << /X 6 0 R >> >> /Contents 4 0 R /Annots [5 0 R]"
        ),
        content(b"0 0 1 rg 10 10 20 20 re f q 40 0 0 40 50 50 cm /X Do Q"),
        "<< /Type /Annot /Subtype /Redact /Rect [40 40 100 100] >>",
        stream(
            "<< /Type /XObject /BBox [0 0 1 1] ",
            b"BT (UNTYPEDSECRET) Tj ET",
        ),
    ],
}


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    out = {
        name: document(
            bodies,
            header=b"%PDF-2.0\n" + (b"" if name in PLAIN else BINARY),
            eol=b" \n",
            trailer=f"<< /Size {{size}} /Root 1 0 R /ID [{ID} {ID}] >>",
        )
        for name, bodies in FILES.items()
    }
    for name in UNENDED:
        out[name] = out[name].removesuffix(b"\n")
    out["redact/mesh-encrypted.pdf"] = mesh_encrypted()
    return out
