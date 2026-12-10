"""Corpus files of Gray's function shadings: optimize/gray-fn-*.pdf."""

import math
from collections.abc import Sequence
from decimal import Decimal, localcontext

from pdf import BINARY, document, flate, stream

Bodies = list[str | bytes]
NONLINEAR = (
    "/ColorSpace << /DefaultRGB [/CalRGB << /WhitePoint [0.9505 1 1.089] "
    "/Gamma [2.2 2.2 2.2] /Matrix [0.4124 0.2126 0.0193 0.3576 0.7152 0.1192 "
    "0.1805 0.0722 0.9505] >>] >> "
)
CMYK = "/Range [0 1 0 1 0 1 0 1]"
RGB = "/Range [0 1 0 1 0 1]"
SINES = b"sin " * 15_000


def pdf(bodies: Sequence[str | bytes]) -> bytes:
    """Return the file of objects 1 on, in this family's dialect."""
    header, trailer = b"%PDF-1.7\n" + BINARY, "<< /Size {size} /Root 1 0 R >>"
    return document(bodies, header=header, eol=b" \n", trailer=trailer)


def st(entries: str, data: bytes) -> bytes:
    """Return a stream of dictionary `entries`."""
    return stream(f"<< {entries} ", data)


def fn4(domain: str, code: bytes, ranges: str = CMYK) -> bytes:
    """Return a Type 4 function of `code`."""
    return st(f"/FunctionType 4 /Domain [{domain}] {ranges}", code)


def head(box: str, resources: str, content: bytes) -> Bodies:
    """Return the catalog, pages, page and content: objects 1 to 4."""
    page = f"/MediaBox [0 0 {box}] /Contents 4 0 R /Resources << {resources}>>"
    return [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        f"<< /Type /Page /Parent 2 0 R {page} >>",
        st("", content),
    ]


def t1(space: str, matrix: str, domain: str = "0 1 0 1") -> str:
    """Return a Type 1 shading's first entries."""
    return f"/ShadingType 1 /ColorSpace {space} /Domain [{domain}] /Matrix [{matrix}]"


def t2(space: str, coords: str) -> str:
    """Return an axial shading's first entries."""
    return f"/ShadingType 2 /ColorSpace {space} /Coords [{coords}]"


def t3(space: str, coords: str) -> str:
    """Return a radial shading's first entries."""
    return f"/ShadingType 3 /ColorSpace {space} /Coords [{coords}]"


def taylor(x: float, power: int) -> float:
    """Return sin `x` (power 1) or cos `x` (power 0), not by libm."""
    with localcontext(prec=40):
        t = Decimal(x)
        term = t if power else Decimal(1)
        total, n = term, power
        while abs(term) > Decimal("1e-30"):
            term = -term * t * t / ((n + 1) * (n + 2))
            total, n = total + term, n + 2
        return float(total)


def sin(x: float) -> float:
    """Return sin `x`."""
    return taylor(x, 1)


def cos(x: float) -> float:
    """Return cos `x`."""
    return taylor(x, 0)


def sampled(
    size: Sequence[int], outputs: int, values: Sequence[float], bits: int = 8
) -> bytes:
    """Return a Type 0 function of `values` over [0 1] each, packed high bit first."""
    top, acc, length = (1 << bits) - 1, 0, -(-len(values) * bits // 8)
    for v in values:
        acc = (acc << bits) | max(0, min(top, round(v * top)))
    data = (acc << (8 * length - len(values) * bits)).to_bytes(length, "big")
    domain, rng = " ".join(["0 1"] * len(size)), " ".join(["0 1"] * outputs)
    sizes = " ".join(map(str, size))
    entries = f"/Domain [{domain}] /Range [{rng}] /Size [{sizes}] /BitsPerSample {bits}"
    return st(f"/FunctionType 0 {entries}", data)


def axial(space: str, extra: str = "") -> str:
    """Return an axial shading across its strip."""
    return f"{t2(space, '0 Y0 100 Y0')} /Function FUNC /Extend [true true]{extra}"


def strips(
    shadings: Sequence[tuple[str, int]],
    functions: Sequence[str | bytes],
    resources: str = "",
    height: int = 0,
) -> bytes:
    """Return a page of shadings in strips 10 high, Y0 the bottom, FUNC function k."""
    n, first = len(shadings), 5 + len(functions)
    content = "\n".join(f"q 0 {10 * i} 100 10 re W n /S{i} sh Q" for i in range(n))
    names = " ".join(f"/S{i} {first + i} 0 R" for i in range(n))
    box, resources = f"100 {height or 10 * n}", f"{resources}/Shading << {names} >> "
    bodies = [*head(box, resources, content.encode()), *functions]
    for i, (entries, k) in enumerate(shadings):
        text = entries.replace("FUNC", f"{5 + k} 0 R").replace("Y0", str(10 * i))
        bodies.append(f"<< {text} >>")
    return pdf(bodies)


def row(space: str, functions: Sequence[bytes], resources: str = "") -> bytes:
    """Return a page of Type 1 shadings, 100 square side by side."""
    n = len(functions)
    content = "\n".join(f"q {100 * i} 0 100 100 re W n /Sh{i} sh Q" for i in range(n))
    names = " ".join(f"/Sh{i} {5 + 2 * i} 0 R" for i in range(n))
    bodies = head(
        f"{100 * n} 100", f"/Shading << {names} >> {resources}", content.encode()
    )
    for i, function in enumerate(functions):
        matrix = t1(space, f"100 0 0 100 {100 * i} 0")
        bodies += [f"<< {matrix} /Function {6 + 2 * i} 0 R >>", function]
    return pdf(bodies)


def two(space: str, axial_fn: bytes, type1_fn: bytes) -> bytes:
    """Return a page of an axial shading, left, and a Type 1 one, right."""
    content = b"q 0 0 100 100 re W n /Sh0 sh Q\nq 100 0 100 100 re W n /Sh1 sh Q"
    return pdf(
        [
            *head("200 100", "/Shading << /Sh0 5 0 R /Sh1 7 0 R >> ", content),
            f"<< {t2(space, '0 0 100 0')} /Function 6 0 R /Extend [true true] >>",
            axial_fn,
            f"<< {t1(space, '100 0 0 100 100 0')} /Function 8 0 R >>",
            type1_fn,
        ]
    )


def one(box: str, content: bytes, shading: str, function: bytes) -> bytes:
    """Return a page of one shading."""
    shading = f"<< {shading} /Function 6 0 R >>"
    return pdf([*head(box, "/Shading << /Sh0 5 0 R >> ", content), shading, function])


def type1(width: int, height: int, function: bytes) -> bytes:
    """Return a page of one Type 1 DeviceCMYK shading filling it."""
    shading = t1("/DeviceCMYK", f"{width} 0 0 {height} 0 0")
    return one(f"{width} {height}", b"/Sh0 sh", shading, function)


def ramp(space: str, function: bytes, content: bytes = b"/Sh0 sh") -> bytes:
    """Return a page of one axial shading across it."""
    return one("100 100", content, t2(space, "0 0 100 0"), function)


def grid(first: int, step: int, rest: Sequence[str | bytes]) -> bytes:
    """Return a page of 90 shadings in squares of 1 point, at `first` by `step`."""
    content = "\n".join(
        f"q {10 * (i % 10)} {10 * (i // 10)} 1 1 re W n /S{i} sh Q" for i in range(90)
    )
    names = " ".join(f"/S{i} {first + step * i} 0 R" for i in range(90))
    return pdf([*head("100 90", f"/Shading << {names} >> ", content.encode()), *rest])


def domain(i: int) -> str:
    """Return the Domain of a grid's shading `i`."""
    low = i / 100
    return f"{low:g} {low + 1:g}"


def circle(i: int) -> str:
    """Return the Coords of a grid's radial shading `i`, from its square's corner."""
    x, y = 10 * (i % 10), 10 * (i // 10)
    return f"{x} {y} 0 {x} {y} 10"


def span(i: int) -> str:
    """Return the Coords of a grid's axial shading `i`."""
    x = 10 * (i % 10)
    return f"{x} 0 {x + 10} 0"


def limits(
    space: str, code: bytes, ranges: str = CMYK, *, radial: bool = False
) -> bytes:
    """Return a grid of axial, or radial, shadings sharing one Type 4 function."""
    shading = [
        f"<< {t3('5 0 R', circle(i)) if radial else t2('5 0 R', span(i))} "
        f"/Domain [{domain(i)}] /Function 6 0 R >>"
        for i in range(90)
    ]
    return grid(7, 1, [space, fn4("0 2", code, ranges), *shading])


def limits_type1() -> bytes:
    """Return a grid of Type 1 shadings sharing one costly function failing past 1.5."""
    rest: Bodies = [
        fn4("0 2 0 2", b"{ pop dup 1.5 exch sub sqrt pop " + SINES + b"dup dup dup }")
    ]
    for i in range(90):
        matrix = f"10 0 0 10 {10 * (i % 10)} {10 * (i // 10)}"
        rest += [
            f"<< {t1('/DeviceCMYK', matrix, f'{domain(i)} 0 1')} /Function 5 0 R >>"
        ]
    return grid(6, 1, rest)


def limits_distinct() -> bytes:
    """Return a grid of axial shadings, each of its own function and black Range."""
    code = b"{ dup 1.5 exch sub sqrt pop " + b"sin " * 1000 + b"0 0 0.5 }"
    rest: Bodies = []
    for i in range(90):
        shading = f"{t2('/DeviceCMYK', span(i))} /Domain [{domain(i)}]"
        black = f"/Range [0 1 0 1 0 1 0 {0.9 + i / 1000:g}]"
        rest += [f"<< {shading} /Function {6 + 2 * i} 0 R >>", fn4("0 2", code, black)]
    return grid(5, 2, rest)


def grid_large() -> bytes:
    """Return a Type 1 shading of 1,025 x 512 RGB samples under the PNG predictor Up."""
    rows, before = bytearray(), bytes(1025 * 3)
    for j in range(512):
        green = round(255 * j / 511)
        line = bytes(
            v for i in range(1025) for v in (round(255 * i / 1024), green, 128)
        )
        rows += b"\x02" + bytes(
            (a - b) & 0xFF for a, b in zip(line, before, strict=True)
        )
        before = line
    entries = (
        "<< /FunctionType 0 /Domain [0 1 0 1] /Range [0 1 0 1 0 1] /Size [1025 512] "
        "/BitsPerSample 8 /Filter /FlateDecode "
        "/DecodeParms << /Predictor 12 /Colors 3 /Columns 1025 >> "
    )
    shading = t1("/DeviceRGB", "100 0 0 100 0 0")
    return one("100 100", b"/Sh0 sh", shading, flate(entries, bytes(rows)))


def dark(k: int) -> bytes:
    """Return a dark 16-sample RGB function of phase `k`."""
    values: list[float] = []
    for i in range(16):
        values += [
            0.2 + 0.18 * sin(i * 6 / 16 + k),
            0.2 + 0.18 * cos(i * 5 / 16 + k),
            0.02 + 0.36 * i / 15,
        ]
    return sampled([16], 3, values)


def oscillating(k: int) -> bytes:
    """Return a 64 x 64 RGB function oscillating slowly, of phase `k`."""
    values: list[float] = []
    for j in range(64):
        for i in range(64):
            values += [
                0.45 + 0.4 * sin(0.2 * (i * 1.3 + j * 0.7) + k),
                0.45 + 0.4 * sin(0.2 * (j * 1.1 - i * 0.5) + k),
                0.45 + 0.4 * cos(0.2 * (i + j) * 0.9),
            ]
    return sampled([64, 64], 3, values)


def low_bits(bits: int, n: int, seed: int) -> bytes:
    """Return an `n`-sample function of neutral colours of `bits` bits."""
    top = (1 << bits) - 1
    levels = [((i * 7 + seed) * 5 + (i * i) % 3) % (top + 1) / top for i in range(n)]
    return sampled([n], 3, [v for v in levels for _ in range(3)], bits)


def size_files() -> dict[str, bytes]:
    """Return the size-* files."""
    rgb, cmyk = [(axial("/DeviceRGB"), k) for k in range(8)], axial("/DeviceCMYK")
    sine = [
        v
        for j in range(3)
        for i in range(100)
        for v in (0.5 + 0.4 * sin(6 * math.pi * i / 99), j / 2, 0.3)
    ]
    whole = f"{t1('/DeviceRGB', '100 0 0 100 0 0')} /Function FUNC"
    strip = f"{t1('/DeviceRGB', '100 0 0 10 0 Y0')} /Function FUNC"
    codes = [
        b"{ dup dup }",
        b"{ dup 0.5 mul 1 index 0.5 mul 0.25 add }",
        b"{ 1 exch sub dup 0.8 mul 1 index }",
        b"{ 0.5 mul 0.2 add dup dup }",
    ]
    exponential = (
        "<< /FunctionType 2 /Domain [0 1] /C0 [{0} {0} {0}] /C1 [{1} {1} {1}] /N {2} >>"
    )
    a, b = [0.0, 1.0, 0.0, 1.0, 0.0], [1.0, 0.2, 1.0, 0.6, 0.2, 1.0, 0.2]
    inks = [
        sampled([5], 4, [v for x in a for v in (x, 0.2, 0.0, 0.5)]),
        sampled([7], 4, [v for x in b for v in (0.1, x, x, 0.4)]),
    ]
    shared = "<< /FunctionType 2 /Domain [0 1] /C0 [0 0 0 0.5] /C1 [1 1 1 0.5] /N 1 >>"
    return {
        "default": strips(rgb, [dark(k) for k in range(8)], NONLINEAR),
        "grid": strips([(whole, 0)], [sampled([100, 3], 3, sine)], NONLINEAR, 100),
        "oscillating": strips(
            [(strip, k) for k in range(4)],
            [oscillating(k) for k in range(4)],
            NONLINEAR,
        ),
        "program": strips(rgb[:4], [fn4("0 1", c, RGB) for c in codes]),
        "low-bits": strips(
            rgb[:3], [low_bits(1, 24, 1), low_bits(2, 20, 2), low_bits(4, 16, 3)]
        ),
        "exponential": strips(
            rgb[:2],
            [exponential.format(-0.5, 1.5, 1), exponential.format(-0.2, 1.3, 2)],
        ),
        "inks": strips([(cmyk, 0), (cmyk, 1)], inks),
        "shared": strips([(cmyk, 0), (cmyk, 0)], [shared]),
    }


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    pad, pops, clip = b"1 pop " * 800, b"1 pop " * 60, b"q 0 0 40 100 re W n /Sh0 sh Q"
    late1, late2 = (
        f"/FunctionType 4 {CMYK} /Domain [0 1]",
        f"/FunctionType 4 {CMYK} /Domain [0 1 0 1]",
    )
    low = "/FunctionType 4 /Range [0.5 1 0.5 1 0.5 1] /Domain"
    patterns = ["101", "01101", "1001011", "0110100111010"]
    cal = (
        "[/CalRGB << /WhitePoint [0.9642 1 0.8249] /Gamma [1.8 2.2 2.6] "
        "/Matrix [0.4361 0.2225 0.0139 0.3851 0.7169 0.0971 0.1431 0.0606 0.7141] >>]"
    )
    across, lucky, up = (
        [0.1, 0.9, 0.2, 0.8, 0.3],
        [0.5, 0.0, 1.0, 0.5],
        [0.0, 0.6, 0.3, 0.9],
    )
    out = {
        "bits-partial": strips(
            [(axial("/DeviceRGB"), k) for k in range(4)],
            [
                sampled([len(p)], 3, [float(c) for c in p for _ in range(3)], 1)
                for p in patterns
            ],
        ),
        "domain-defect": strips(
            [(axial("/DeviceRGB", " /Domain [0.5 1]"), 0)],
            ["<< /FunctionType 2 /Domain [0 1] /C0 [1 0 0] /C1 [0 0 1] /N -1 >>"],
        ),
        "grid-large": grid_large(),
        "limits": limits(
            "[/CalRGB << /WhitePoint [0.9505 1 1.089] /Gamma [1.8 1.8 1.8] >>]",
            b"{ " + b"sin " * 15_800 + b"dup dup }",
            RGB,
        ),
        "limits-cmyk": limits(
            "/DeviceCMYK", b"{ " + b"1 pop " * 10_000 + b"dup dup dup }"
        ),
        "limits-cmyk-sin": limits(
            "/DeviceCMYK", b"{ " + b"sin " * 16_000 + b"0 index 1 index 2 index }"
        ),
        "limits-cmyk-sqrt": limits(
            "/DeviceCMYK", b"{ dup sqrt pop " + SINES + b"dup dup dup }"
        ),
        "limits-cmyk-fails": limits(
            "/DeviceCMYK", b"{ dup 1.5 exch sub sqrt pop " + SINES + b"dup dup dup }"
        ),
        "limits-distinct": limits_distinct(),
        "limits-radial": limits(
            "/DeviceCMYK",
            b"{ " + b"sin " * 5_000 + b"0 index 1 index 2 index }",
            radial=True,
        ),
        "limits-rgb": limits("/DeviceRGB", b"{ " + b"sin " * 5_000 + b"dup dup }", RGB),
        "limits-type1": limits_type1(),
        "program-arms": type1(
            100, 100, st(late2, b"{ pop 0.5 gt { 0 0 0 1 } { 0 0 0 } ifelse }")
        ),
        "program-band": type1(
            200,
            100,
            fn4(
                "0 1 0 1",
                b"{ pop dup 0.35 sub 0.39 2 index sub mul neg sqrt pop pop 0 0 0 0.5 }",
            ),
        ),
        "program-between-clipped": ramp(
            "/DeviceCMYK",
            fn4(
                "0 1",
                b"{ "
                + pops
                + b"dup 0.501 sub 1 index 0.505 exch sub mul neg sqrt pop 0 0 0.5 }",
            ),
            clip,
        ),
        "program-calrgb": strips(
            [(axial(cal), 0)],
            [
                fn4(
                    "0 1",
                    b"{ "
                    + b"1 pop " * 40
                    + b"dup 0.8 exch sub sqrt pop dup 1 exch sub 0.5 }",
                    RGB,
                )
            ],
        ),
        "program-clipped": ramp(
            "/DeviceRGB",
            fn4("0 1", b"{ dup 0.5 exch sub sqrt pop dup dup }", RGB),
            clip,
        ),
        "program-fails-between": type1(
            100,
            100,
            st(
                late2,
                b"{ pop dup 0.503 sub 1 index 0.512 exch sub mul neg sqrt "
                b"pop 0 0 0.2 }",
            ),
        ),
        "program-fails-comb": ramp(
            "/DeviceCMYK",
            fn4(
                "0 1",
                b"{ dup 4095 mul 64 div dup round sub abs 0.25 exch sub sqrt "
                b"pop 0 0 0.5 }",
            ),
        ),
        "program-fails-costly": two(
            "/DeviceCMYK",
            st(late1, b"{ " + pad + b"dup 0.5 exch sub sqrt pop 0 0 0.2 }"),
            st(late2, b"{ " + pad + b"pop dup 0.5 exch sub sqrt pop 0 0 0.2 }"),
        ),
        "program-fails-tail": ramp(
            "/DeviceCMYK",
            fn4("0 1", b"{ " + pops + b"dup 0.99 exch sub sqrt pop 0 0 0.5 }"),
        ),
        "program-fails": two(
            "/DeviceCMYK",
            fn4("0 1", b"{ dup 0.5 exch sub sqrt pop 0 0 0.2 }"),
            fn4("0 1 0 1", b"{ exch dup 0.5 exch sub sqrt pop exch pop 0 0 0.2 }"),
        ),
        "program-rgb-low": two(
            "/DeviceRGB",
            st(f"{low} [0 1]", b"{ " + pad + b"dup dup }"),
            st(f"{low} [0 1 0 1]", b"{ " + pad + b"pop dup dup }"),
        ),
        "program-type1-waves": type1(
            200,
            200,
            fn4("0 1 0 1", b"{ pop dup sqrt pop 3600 mul sin 1 add 2 div 0 0 0 }"),
        ),
        "sampled-cmyk": row(
            "/DeviceCMYK",
            [
                sampled(
                    [5, 4], 4, [v for m in up for c in across for v in (c, m, 0.0, 0.5)]
                ),
                sampled(
                    [4, 2],
                    4,
                    [v for _ in range(2) for c in lucky for v in (c, c, 0.0, 0.5)],
                ),
            ],
        ),
        "sampled-default": row(
            "/DeviceRGB",
            [
                sampled(
                    [5, 4], 3, [v for g in up for r in across for v in (r, g, 0.5)]
                ),
                sampled(
                    [4, 2], 3, [v for _ in range(2) for r in lucky for v in (r, 0.3, r)]
                ),
            ],
            NONLINEAR,
        ),
    }
    out |= {f"size-{name}": data for name, data in size_files().items()}
    return {f"optimize/gray-fn-{name}.pdf": data for name, data in out.items()}
