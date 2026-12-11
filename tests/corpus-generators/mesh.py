"""Corpus files of Gray's mesh shadings: optimize/gray-mesh-*.pdf."""

from collections.abc import Callable, Iterable, Sequence

from pdf import BINARY, document, flate, stream

Bodies = list[str | bytes]
TRAILER = "<< /Root 1 0 R /Size {size} >>"
CATALOG = "<< /Type /Catalog /Pages 2 0 R >>"
MATRIX = "0.4124 0.2126 0.0193 0.3576 0.7152 0.1192 0.1805 0.0722 0.9505"
DEFAULT_RGB = (
    "/ColorSpace << /DefaultRGB [/CalRGB << /WhitePoint [0.9505 1 1.089] "
    f"/Gamma [2.2 2.2 2.2] /Matrix [{MATRIX}] >>] >> "
)
CALRGB = "[/CalRGB << /WhitePoint [0.9505 1 1.089] /Matrix [{}] {}>>]"
LAB = "[/Lab << /WhitePoint [0.9505 1 1.089] /Range [-128 127 -128 127] >>]"
LAB_DECODE = "0 100 0 100 0 100 -128 127 -128 127"
AB = "[/DeviceN [/A /B] /DeviceGray {} 0 R]"
ABC = "[/DeviceN [/A /B /C] /Device{} 6 0 R]"
RGB, CMYK = "/DeviceRGB", "/DeviceCMYK"
U1, U3, U4 = "0 1", "0 1 0 1 0 1", "0 1 0 1 0 1 0 1"
FLATE = "/Filter /FlateDecode "
SINES, POPS = b"0 sin pop ", b"0 pop "
# A Coons patch's 12 points, 16 bits, over a 200 by 100 Decode: 100 to 200 by 10 to 90.
COONS = """
    0  32768 6554 65535 6554 65535 58982 32768 58982 65535 58982 65535 39321
    32768 39321 65535 39321 65535 26214 32768 26214 65535 26214 65535 6554
"""


def pdf(bodies: Bodies, version: str = "2.0", trailer: str = TRAILER) -> bytes:
    """Return the file of objects 1 on, in this family's dialect."""
    header = f"%PDF-{version}\n".encode() + BINARY
    return document(bodies, header=header, eol=b"\r\n", trailer=trailer)


def body(start: str, data: bytes) -> bytes:
    """Return a stream of dictionary `start`, compressed if it says /FlateDecode."""
    return (flate if "/FlateDecode" in start else stream)(start, data)


def shading(
    kind: int, space: str, bits: str, decode: str, rest: str = "/BitsPerFlag 8"
) -> str:
    """Return a mesh shading's dictionary to /Length; `bits` per coordinate, colour."""
    coord, comp = bits.split()
    return (
        f"<< /ShadingType {kind} /ColorSpace {space} /BitsPerCoordinate {coord} "
        f"/BitsPerComponent {comp} {rest} /Decode [{decode}] "
    )


def mesh(start: str, values: str | Sequence[int]) -> bytes:
    """Return a mesh shading of dictionary `start`.

    `values` hold, per vertex or patch, its flag, coordinates and colour components,
    packed as ISO 32000-2 8.7.4.5.5 to 8.7.4.5.7 say: high bit first, each vertex or
    patch from a byte boundary.
    """
    words = start.split()
    flag, coord, comp = (
        int(words[words.index(key) + 1]) if key in words else 0
        for key in ("/BitsPerFlag", "/BitsPerCoordinate", "/BitsPerComponent")
    )
    decode = start.partition("/Decode [")[2].partition("]")[0].split()
    comps = (len(decode) - 2 * decode.count("R")) // 2 - 2
    patches = "/ShadingType 6" in start
    data = [int(v) for v in values.split()] if isinstance(values, str) else values
    out, pos = bytearray(), 0
    while pos < len(data):
        # A Coons patch of flag 0 has 12 points, 4 colours; one sharing an edge 8, 2.
        points, colours = (
            (1, 1) if not patches else (12, 4) if data[pos] == 0 else (8, 2)
        )
        widths = (
            ([flag] if flag else []) + [coord] * 2 * points + [comp] * comps * colours
        )
        acc = 0
        for width in widths:
            acc = acc << width | data[pos]
            pos += 1
        size = sum(widths)
        out += (acc << -size % 8).to_bytes((size + 7) // 8, "big")
    return body(start, bytes(out))


def even(i: int, n: int, top: int) -> int:
    """Return step `i` of `n` from 0 to `top`, rounded."""
    return round(i * top / n)


def grid(
    cols: int, rows: int, top: int, colour: Callable[[int, int], Iterable[int]]
) -> list[int]:
    """Return `rows` rows of `cols` vertices, evenly 0 to `top`, of `colour(i, j)`."""
    return [
        v
        for j in range(rows)
        for i in range(cols)
        for v in (even(i, cols - 1, top), even(j, rows - 1, top), *colour(i, j))
    ]


def ramp(n: int) -> list[int]:
    """Return an `n` by `n` lattice, 8 bits, whose colour equals its coordinates."""
    return grid(n, n, 255, lambda i, j: (even(i, n - 1, 255), even(j, n - 1, 255)))


def jitter(n: int) -> list[int]:
    """Return an `n` by `n` lattice, 16 bits, chequered .75 .35 .35 and .35 .35 .75."""
    values = []
    for j in range(n):
        for i in range(n):
            hi, lo = 49151 + (7 * i + 13 * j) % 97, 22937 + (7 * i + 13 * j) % 97
            colour = (hi, lo, lo) if (i + j) % 2 == 0 else (lo, lo, hi)
            values += [i * 65535 // (n - 1), j * 65535 // (n - 1), *colour]
    return values


def square(c00: str, c10: str, c11: str, c01: str) -> str:
    """Return two triangles, 16 bits, filling the Decode square, of corners `cXY`."""
    top = "0 65535 0 {} 0 65535 65535 {}".format
    return (
        f"0 0 0 {c00} {top(c10, c11)} 0 0 0 {c00} 0 65535 65535 {c11} 0 0 65535 {c01}"
    )


def lattice(function: int, n: int, decode: str) -> str:
    """Return the dictionary of an `n` by `n` lattice in DeviceN A B, compressed."""
    return (
        shading(
            5, AB.format(function), "8 8", f"{decode} 0 1 0 1", f"/VerticesPerRow {n}"
        )
        + FLATE
    )


def function(inputs: int, outputs: int, program: bytes, filters: str = FLATE) -> bytes:
    """Return a Type 4 function over [0 1] each of PostScript `program`."""
    domain, rng = " ".join([U1] * inputs), " ".join([U1] * outputs)
    return body(
        f"<< /FunctionType 4 /Domain [{domain}] /Range [{rng}] {filters}", program
    )


def page(box: str, shadings: str, contents: int, extra: str = "") -> str:
    """Return a page of MediaBox `box` and shading resources `shadings`."""
    resources = f"<< /Shading << {shadings} >> {extra}>>"
    return (
        f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {box}] /Resources {resources} "
        f"/Contents {contents} 0 R >>"
    )


def one(
    box: str,
    start: str,
    *bodies: bytes,
    shadings: str = "/Sh0 5 0 R",
    content: bytes = b"/Sh0 sh",
) -> bytes:
    """Return a file of one page, its content of dictionary `start`, then `bodies`."""
    pages = "<< /Type /Pages /Kids [3 0 R] /Count 1 >>"
    return pdf(
        [CATALOG, pages, page(box, shadings, 4), stream(start, content), *bodies]
    )


def bits() -> bytes:
    """Return gray-mesh-bits.pdf: a page per mesh of unusual depths or colour spaces."""
    spot = (
        "[/Separation /Spot /DeviceRGB << /FunctionType 2 /Domain [0 1] /C0 [1 1 1] "
        "/C1 [0 0 0] /N 3 >>]"
    )
    tri = "0 0 0 {0} 0 0  0 255 0 0 {0} 0  0 128 255 0 0 {0}"
    meshes = [
        *(
            mesh(shading(4, RGB, f"8 {b}", f"0 100 0 100 {U3}"), tri.format(2**b - 1))
            for b in (1, 2, 4)
        ),
        mesh(
            shading(4, CMYK, "8 8", f"0 100 0 100 {U4}"),
            """0 0 0 230 230 230 230  0 255 0 0 0 0 0
            0 0 255 230 230 230 230  1 255 255 0 0 0 0""",
        ),
        mesh(
            shading(6, CMYK, "8 8", f"0 100 0 100 {U4}"),
            """0  0 0 0 85 0 170 0 255 85 255 170 255
            255 255 255 170 255 85 255 0 170 0 85 0
            230 230 230 230  230 230 230 230  0 0 0 0  0 0 0 0""",
        ),
        mesh(
            shading(4, LAB, "8 8", LAB_DECODE),
            """0 0 0 102 188 158  0 255 0 153 78 178
            0 0 255 127 158 68  1 255 255 204 108 108""",
        ),
        mesh(
            shading(4, spot, "8 8", "0 100 0 100 0 1"),
            "0 0 0 255  0 255 0 64  0 0 255 128  1 255 255 191",
        ),
        mesh(
            shading(4, RGB, "8 5", f"0 100 0 100 {U3}"),
            "0 0 0 31 0 0  0 255 0 0 31 0  0 0 255 0 0 31  1 255 255 31 31 31",
        ),
        mesh(
            shading(
                5,
                CMYK,
                "1 1",
                f"0 100 0 100 {U4}",
                "/VerticesPerRow 87382 /Filter /FlateDecode",
            ),
            [0, 0, 1, 0, 0, 1]
            + [1, 0, 0, 1, 0, 0] * 87381
            + [0, 1, 0, 0, 1, 0, 1, 1, 0, 0, 0, 1],
        ),
        mesh(
            shading(6, RGB, "16 8", f"0 200 0 100 {U3}"),
            """0  32768 6554 65535 24248 65535 41287 32768 58982 65535 58982 65535 58982
            32768 58982 65535 41287 65535 24248 32768 6554 65535 6554 65535 6554
            255 26 26  26 26 255  26 255 26  255 255 255""",
        ),
        mesh(
            shading(5, LAB, "8 8", LAB_DECODE, "/VerticesPerRow 3"),
            """0 0 102 188 158  128 0 153 78 178  255 0 128 158 68
            0 255 204 108 108  128 255 76 118 168  255 255 178 148 128""",
        ),
        mesh(
            shading(
                4, RGB, "16 8", f"0 100 0 100 {U3}", "/BitsPerFlag 8 /Function null"
            ),
            """0 0 0 255 51 0  0 65535 0 0 153 255
            0 0 65535 130 101 125  1 65535 65535 190 77 65""",
        ),
        mesh(
            shading(
                5, RGB, "16 8", "0 200 0 100 0 0.00000002 0 1 0 1", "/VerticesPerRow 6"
            ),
            grid(6, 2, 65535, lambda i, j: (20 * (6 * j + i), *[10 * (6 * j + i)] * 2)),
        ),
        mesh(
            shading(4, RGB, "16 8", f"0 300 0 100 {U3}"),
            """0 0 0 255 0 0  3 43690 0 0 255 0  3 0 65535 0 0 255
            1 43690 65535 255 255 0  2 65535 32768 255 255 255""",
        ),
        mesh(
            shading(6, RGB, "16 8", f"0 300 0 300 {U3}"),
            """
            0  21845 21845 21845 29127 21845 36408 21845 43690 29127 43690 36408 43690
            43690 43690 43690 36408 43690 29127 43690 21845 36408 21845 29127 21845
            255 0 0  0 255 0  0 0 255  255 255 0
            1  43690 47331 43690 50972 43690 54612 36408 54612 29127 54612 21845 54612
            21845 50972 21845 47331  255 0 255  0 255 255
            2  21845 50972 21845 47331 21845 43690 29127 43690 36408 43690 43690 43690
            43690 47331 43690 50972  255 255 255  0 0 0
            3  47331 54612 50972 54612 54612 54612 54612 50972 54612 47331 54612 43690
            50972 43690 47331 43690  255 128 0  0 128 255""",
        ),
        mesh(
            shading(
                4, "[/Separation /Ink /DeviceRGB 51 0 R]", "16 16", "0 200 0 100 0 1"
            ),
            "0 0 0 0  0 0 65535 0  0 65535 0 65535  1 65535 65535 65535",
        ),
    ]
    boxes = {10: "300 100", 13: "200 100", 14: "300 100", 15: "300 300", 16: "200 100"}
    kids = " ".join(f"{3 * k} 0 R" for k in range(1, 17))
    bodies: Bodies = [CATALOG, f"<< /Type /Pages /Kids [{kids}] /Count 16 >>"]
    for k, sheet in enumerate(meshes, 1):
        extra = DEFAULT_RGB if k in {10, 12, 13} else ""
        bodies += [
            page(boxes.get(k, "100 100"), f"/Sh0 {3 * k + 2} 0 R", 3 * k + 1, extra)
        ]
        bodies += [stream("<< ", b"/Sh0 sh"), sheet]
    program = (
        b"{ dup 0.55 gt 1 index 0.70 lt and { pop 0.2 0.2 0.2 } { dup dup } ifelse }"
    )
    return pdf([*bodies, function(1, 3, program, "")], "1.7")


def decode_refs() -> bytes:
    """Return gray-mesh-decode-refs.pdf: two meshes of Decode arrays with references."""
    decode = "3 0 R 4 0 R 0 4 0 R 3 0 R 5 0 R 0 1 3 0 R 1"
    free = "0 0 0 255 0 0  0 65535 0 0 255 0  0 0 65535 0 0 255"
    lat = "0 0 255 0 0  65535 0 0 255 0  0 65535 0 0 255  65535 65535 255 255 0"
    return pdf(
        [
            CATALOG,
            "<< /Type /Pages /Kids [8 0 R 11 0 R] /Count 2 >>",
            "0",
            "100",
            "1",
            mesh(shading(4, RGB, "16 8", decode), free),
            stream("<< ", b"/Sh0 sh"),
            page("100 100", "/Sh0 6 0 R", 7),
            mesh(shading(5, RGB, "16 8", decode, "/VerticesPerRow 2"), lat),
            stream("<< ", b"/Sh0 sh"),
            page("100 100", "/Sh0 9 0 R", 10),
        ],
        "1.7",
        "<< /Size {size} /Root 1 0 R >>",
    )


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    w3, w4 = f"0 200 0 100 {U3}", f"0 200 0 100 {U4}"
    two = "/S0 5 0 R /S1 6 0 R"
    ab = square("0 0", "255 0", "255 255", "0 255")
    mean = function(2, 1, b"{ " + SINES * 6000 + b"add 2 div }")
    wave = b"pop 720 mul sin 1 add 2 div }"
    squares = b"dup mul 3 1 roll " * 3
    clip = "0.6370 0.2627 0 0.1446 0.6780 0.0281 0.1689 0.0593 1.0610"
    gamma = "/Gamma [2.2 2.2 2.2] "
    coons_split = """
        0  49151 6554 3277 6554 3277 58982 49151 58982 49151 58982 49151 58982
        49151 58982 36044 45874 36044 19660 49151 6554 49151 6554 49151 6554
        51 51 51 0  0 0 0 51  204 204 204 255  255 255 255 204
    """
    devicen = (
        b"{ exch 0.515 sub abs 100 mul 1 exch sub dup 0 lt { pop 0 } if "
        b"0.6 mul 1 exch sub exch 0.3 mul 1 exch sub mul }"
    )
    junk = [v for k in range(4000) for v in (0 if k else 3, 0, 0, k % 256, k // 256, 0)]
    abc_rgb, abc_cmyk = ABC.format("RGB"), ABC.format("CMYK")
    many = mesh(shading(4, AB.format(5), "16 8", f"0 50 0 50 {U1} {U1}"), ab)
    tiles = " ".join(f"/S{k} {6 + k} 0 R" for k in range(16))
    places = "".join(
        f"q 1 0 0 1 {50 * (k % 4)} {50 * (k // 4)} cm /S{k} sh Q\n" for k in range(16)
    )
    tiny = mesh(
        shading(4, "6 0 R", "1 1", f"0 5 0 5 {U1} {U1}", "/BitsPerFlag 2"),
        "0 0 0 0 0  0 1 0 1 0  0 1 1 1 1  0 0 0 0 0  0 1 1 1 1  0 0 1 0 1",
    )
    thousand = " ".join(f"/S{k} {7 + k} 0 R" for k in range(1000))
    spots = "".join(
        f"q 1 0 0 1 {5 * (k % 40)} {5 * (k // 40)} cm /S{k} sh Q\n" for k in range(1000)
    )
    cases = {
        "bits": bits(),
        "costly-limits": one(
            "4 4",
            "<<  ",
            mesh(
                lattice(6, 64, "0 4 0 4"),
                grid(64, 64, 255, lambda i, j: (66 + 3 * i, 66 + 3 * j)),
            ),
            mean,
        ),
        "costly-then-cheap": one(
            "400 200",
            "<<  ",
            mesh(lattice(7, 64, "0 4 0 4"), ramp(64)),
            mesh(lattice(8, 64, "200 400 0 200"), ramp(64)),
            mean,
            function(2, 1, b"{ " + wave),
            shadings=two,
            content=b"/S0 sh /S1 sh",
        ),
        "decode-refs": decode_refs(),
        "fid-calrgb": one(
            "200 100",
            "<<  ",
            mesh(
                shading(4, CALRGB.format(MATRIX, gamma), "16 8", w3),
                square("0 0 0", "255 0 0", "0 0 255", "0 255 0"),
            ),
        ),
        "fid-clip-calrgb": one(
            "200 100",
            "<<  ",
            mesh(
                shading(4, CALRGB.format(clip, ""), "16 8", w3),
                square("255 0 0", "0 255 0", "0 255 255", "0 0 255"),
            ),
        ),
        "fid-clip-cmyk": one(
            "200 100",
            "<<  ",
            mesh(
                shading(4, CMYK, "16 8", w4),
                square("0 0 0 0", "255 255 255 0", "255 255 255 255", "0 0 0 255"),
            ),
        ),
        "fid-coons-split": one(
            "200 100", "<<  ", mesh(shading(6, CMYK, "16 8", w4), coons_split)
        ),
        "fid-devicen": one(
            "200 100",
            "<<  ",
            mesh(shading(4, AB.format(6), "16 8", f"0 200 0 100 {U1} {U1}"), ab),
            function(2, 1, devicen, ""),
        ),
        "fold-rounded": one(
            "200 100",
            "<<  ",
            mesh(
                shading(6, CMYK, "16 8", "0 200 0 100 0 2.5 0 2.5 0 2.5 0 2.5"),
                COONS + "20 20 20 0  0 0 0 47  100 100 100 100  90 90 90 100",
            ),
        ),
        "junk-limit": one(
            "20 20",
            "<< ",
            mesh(shading(4, abc_cmyk, "8 8", f"0 20 0 20 {U3}") + FLATE, junk),
            function(3, 4, b"{ " + SINES * 200 + squares + b"0 }"),
        ),
        "limit": one(
            "20 20",
            "<< ",
            mesh(
                shading(5, abc_rgb, "16 16", f"0 20 0 20 {U3}", "/VerticesPerRow 5")
                + FLATE,
                jitter(5),
            ),
            function(3, 3, b"{ " + POPS * 1300 + squares + b"}"),
        ),
        "line-fit": one(
            "200 100",
            "<< ",
            mesh(
                shading(
                    5,
                    CMYK,
                    "16 8",
                    "0 200 0 100 -1 2 -1 2 -1 2 -1 2",
                    "/VerticesPerRow 10",
                ),
                grid(10, 8, 65535, lambda i, j: [40 + 37 * (10 * j + i) % 176] * 4),
            ),
        ),
        # Colours on a line whose grey bends where Decode clamps at 1.
        "line-null": one(
            "100 100",
            "<< ",
            mesh(
                shading(
                    4,
                    RGB,
                    "8 8",
                    "0 100 0 100 0 2 0 2 0 2",
                    "/BitsPerFlag 8 /Function null",
                ),
                "0 0 0 0 0 0  0 255 0 255 255 255  0 0 255 128 128 128",
            ),
        ),
        "line-limit": one(
            "20 20",
            "<< ",
            mesh(
                shading(
                    4, "[/Separation /Spot /DeviceRGB 6 0 R]", "16 16", "0 20 0 20 0 1"
                ),
                "0 0 0 0  0 65535 0 65535  0 0 65535 0  1 65535 65535 65535",
            ),
            function(1, 3, b"{ " + POPS * 3600 + b"dup mul " * 4 + b"dup dup }"),
        ),
        "many-limits": one(
            "200 200",
            "<<  ",
            function(2, 1, b"{ " + POPS * 3000 + b"mul }"),
            *[many] * 16,
            shadings=tiles,
            content=places.encode(),
        ),
        "past-checks": one(
            "200 100",
            "<<  ",
            mesh(lattice(7, 32, "0 100 0 100"), ramp(32)),
            mesh(
                shading(4, AB.format(8), "8 8", f"0 100 0 100 {U1} {U1}"),
                "0 0 0 0 0  0 255 0 255 0  0 0 255 0 255",
            ),
            function(2, 1, b"{ pop 1080 mul sin 1 add 2 div }", ""),
            function(2, 1, b"{ pop }", ""),
            shadings=two,
            content=b"/S0 sh q 1 0 0 1 100 0 cm /S1 sh Q",
        ),
        "shared-colours": one(
            "30 30",
            "<<  ",
            mesh(lattice(6, 24, "0 30 0 30"), ramp(24)),
            function(2, 1, b"{ " + SINES * 250 + wave),
            shadings="/S0 5 0 R",
            content=b"/S0 sh",
        ),
        "size-coons-decode": one(
            "200 100",
            "<<  ",
            mesh(
                shading(6, CMYK, "16 8", w4),
                COONS + "51 51 51 0  0 0 0 51  204 204 204 255  255 255 255 204",
            ),
        ),
        "size-line": one(
            "200 100",
            "<<  ",
            mesh(
                shading(5, CMYK, "16 8", w4, "/VerticesPerRow 6"),
                grid(6, 4, 65535, lambda i, _: [51 * i] * 4),
            ),
        ),
        "size-split-cmyk": one(
            "200 100",
            "<<  ",
            mesh(
                shading(4, CMYK, "16 8", w4),
                square("0 0 0 0", "255 0 0 0", "255 0 0 255", "0 0 0 255"),
            ),
        ),
        "split-limit": one(
            "100 100",
            "<< ",
            mesh(
                shading(5, abc_rgb, "16 16", f"0 100 0 100 {U3}", "/VerticesPerRow 30")
                + FLATE,
                jitter(30),
            ),
            function(3, 3, b"{ " + POPS * 6 + squares + b"}"),
        ),
        "strict-flag": one(
            "200 100",
            "<< ",
            mesh(
                shading(4, RGB, "16 8", w3),
                """0 0 0 255 0 0  0 65535 0 0 255 0
                0 0 65535 0 0 255  3 65535 65535 255 255 0""",
            ),
        ),
        "strict-tint": one(
            "20 20",
            "<< ",
            mesh(
                shading(5, abc_cmyk, "16 8", f"0 20 0 20 {U3}", "/VerticesPerRow 2"),
                """0 0 64 64 128  65535 0 192 64 128
                0 65535 64 192 128  65535 65535 192 192 128""",
            ),
            function(3, 4, b"{ add 0.5 mul exch 0.7 mul exch 0 }", ""),
        ),
        "thousand-limits": one(
            "200 125",
            "<<  ",
            function(2, 1, b"{ " + POPS * 1000 + b"mul }"),
            AB.format(5).encode(),
            *[tiny] * 1000,
            shadings=thousand,
            content=spots.encode(),
        ),
        "vertex-limit": one(
            "20 20",
            "<< ",
            mesh(
                shading(5, abc_cmyk, "16 8", f"0 20 0 20 {U3}", "/VerticesPerRow 64")
                + FLATE,
                grid(64, 64, 65535, lambda i, j: (4 * i, 4 * j, 128)),
            ),
            function(3, 4, b"{ " + SINES * 200 + squares + b"0 }"),
        ),
    }
    return {f"optimize/gray-mesh-{name}.pdf": data for name, data in cases.items()}
