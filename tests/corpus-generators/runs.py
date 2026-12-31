"""Corpus files of runs of 1 to 200 pixels: render/painted-runs*.pdf."""

import itertools
from collections.abc import Iterator, Sequence

from pdf import flate, write

LENGTHS = range(1, 201)
# A cell's, in pixels.
WIDTH = 215
SIZE = "440 420"
CELLS = ((5, 5), (225, 5), (5, 215), (225, 215))
# Pages, from 0, drawn in a group.
ISOLATED, NESTED = 8, 9
ALPHAS = (0.004, 0.1, 0.25, 0.5, 0.7, 0.9, 0.996)
FORM = "<< /Type /XObject /Subtype /Form /Filter /FlateDecode "
# Clips, in a cell.
INSET = "13 9 171 183 re W n"
UNEVEN = "13.3 9.6 171.5 182.7 re W n"
TRIANGLE = "3 0 m 4 0 l 204 200 l 3 200 l h W n"
HATCH = (
    " ".join(
        f"{x} 0 m {x + 9} 0 l {x + 49} 200 l {x + 40} 200 l h"
        for x in range(-40, 216, 14)
    )
    + " W* n"
)
ELLIPSE = (
    "210 100 m 210 155 163 200 105 200 c 47 200 0 155 0 100 c "
    "0 45 47 0 105 0 c 163 0 210 45 210 100 c h W n"
)


def noise(seed: int) -> Iterator[int]:
    """Yield bytes by a linear congruential generator from `seed`."""
    while True:
        seed = (seed * 1103515245 + 12345) % 2**31
        yield seed >> 16 & 255


def colours(seed: int) -> Iterator[str]:
    """Yield operators that set a fill colour, none grey."""
    values = noise(seed)
    while True:
        red, green = next(values), next(values)
        blue = (red + 128) % 256
        yield f"{red / 255:.3f} {green / 255:.3f} {blue / 255:.3f} rg"


def add(bodies: list[str | bytes], body: str | bytes) -> int:
    """Append object `body`; return its number."""
    bodies.append(body)
    return len(bodies)


def form(bodies: list[str | bytes], keys: str, content: str, box: str = SIZE) -> int:
    """Append a form XObject from 0 0 to `box`; return its number."""
    start = f"{FORM}/BBox [0 0 {box}] {keys} "
    return add(bodies, flate(start, content.encode()))


def shading(space: str, stops: Sequence[str]) -> str:
    """Return a shading across the page through colours `stops`."""
    ends = itertools.pairwise(stops)
    functions = " ".join(
        f"<< /FunctionType 2 /Domain [0 1] /N 1 /C0 [{a}] /C1 [{b}] >>" for a, b in ends
    )
    count = len(stops) - 1
    bounds = " ".join(f"{i / count:.3f}" for i in range(1, count))
    return (
        f"<< /ShadingType 2 /ColorSpace /{space} /Coords [0 0 {SIZE}] "
        f"/Function << /FunctionType 3 /Domain [0 1] /Functions [{functions}] "
        f"/Bounds [{bounds}] /Encode [{' '.join(['0 1'] * count)}] >> >>"
    )


def backdrop(bodies: list[str | bytes]) -> int:
    """Append a form of an oblique gradient under coloured bars; return its number."""
    stops = ("1 .9 .1", "0 .3 .8", ".9 .2 .4", ".1 .8 .5", ".3 0 .6", "1 1 .7")
    bars = " ".join(
        f"{colour} {x} 0 2 420 re f"
        for x, colour in zip(range(0, 440, 5), colours(1), strict=False)
    )
    keys = f"/Resources << /Shading << /S {shading('DeviceRGB', stops)} >> >>"
    return form(bodies, keys, f"/S sh {bars}")


def whole(n: int) -> str:
    """Return a run of `n` whole pixels."""
    return f"{n * 5 % 11} {n - 1} {n} 1 re"


def ends(n: int) -> str:
    """Return a run of `n` pixels, its first and last partly covered."""
    left, right = (n % 4 + 1) / 10, (n % 5 + 1) / 10
    return f"{n * 5 % 11 + left:.1f} {n - 1} {n - left - right:.1f} 1 re"


def thin(n: int) -> str:
    """Return a run of `n` pixels, each covered in part of its height."""
    return f"{n * 5 % 11} {n - 0.9:.1f} {n} {(n % 8 + 1) / 10} re"


def slanted(n: int) -> str:
    """Return a run of `n` pixels and its slanted edges."""
    x, y = n * 5 % 11, n - 1
    return f"{x} {y} m {x + n} {y} l {x + n + 3} {n} l {x + 3} {n} l"


def segments() -> str:
    """Return paths of 5 rows, each of many runs and gaps."""
    values, paint = noise(7), colours(8)
    out: list[str] = []
    for first in range(0, 200, 10):
        for y in range(first, first + 10, 2):
            x = next(values) % 8 / 4
            while (width := next(values) % 40 + 1) + x < WIDTH:
                out.append(f"{x} {y} {width - y % 3 / 4} 1 re")
                x += width + next(values) % 6
        out.append(f"{next(paint)} f")
    return " ".join(out)


def clipped() -> str:
    """Return a fill per length, clipped to a rectangle of it, every other uneven."""
    rows = zip(LENGTHS, colours(9), strict=False)
    return " ".join(
        f"q {n % 7 + n % 2 * 0.3:.1f} {n - 1} {n} 1 re W n "
        f"{colour} 0 {n - 1} {WIDTH} 1 re f Q"
        for n, colour in rows
    )


def bands() -> str:
    """Return fills of 20 rows across a cell."""
    rows = zip(range(0, 200, 20), colours(10), strict=False)
    return " ".join(f"{colour} 0 {y} {WIDTH} 20 re f" for y, colour in rows)


def under() -> str:
    """Return bars across each cell, every other translucent."""
    bars = zip(range(8, 440, 24), colours(11), strict=False)
    return " ".join(
        f"/A{x // 24 % 2 * 3 + 3} gs {colour} {x} 0 12 420 re f" for x, colour in bars
    )


def mask(
    bodies: list[str | bytes], kind: str, content: str, box: str, more: str
) -> str:
    """Append a soft mask's group, up to `box`; return its ExtGState."""
    keys = f"/Resources 3 0 R /Group << /S /Transparency {more} >>"
    group = form(bodies, keys, content, box)
    black = "/BC [0.3] " if box != SIZE else ""
    return f"<< /SMask << /Type /Mask /S /{kind} {black}/G {group} 0 R >> >>"


def masks(bodies: list[str | bytes]) -> dict[str, str]:
    """Append three soft masks; return their ExtGStates by name.

    /L is a gradient under bars, /O the opacity of bars, and /P a gradient over a part
    of the page.
    """
    values = noise(12)
    greys = " ".join(
        f"{next(values) / 255:.3f} g {x} 0 3 420 re f" for x in range(0, 440, 11)
    )
    bars = " ".join(f"/A{x // 9 % 7} gs {x} 0 8 420 re f" for x in range(0, 440, 9))
    space = "/CS /DeviceGray"
    lit = mask(bodies, "Luminosity", f"/G sh {greys}", SIZE, space)
    opacity = mask(bodies, "Alpha", bars, SIZE, "")
    part = mask(bodies, "Luminosity", "/G sh", "350.5 330.5", space)
    return {"/L": lit, "/O": opacity, "/P": part}


def contents() -> list[tuple[str, ...]]:
    """Return what each page draws in its cells.

    W, E, T and S are runs whole, with partly covered ends, partly covered throughout
    and with slanted edges, each opaque (0) or of an alpha per path (1).
    """
    return [
        ("/W0 Do", "/E0 Do", "/T0 Do", "/S0 Do"),
        ("/W1 Do", "/E1 Do", "/T1 Do", "/S1 Do"),
        (f"{INSET} /W0 Do", "/C Do", f"{TRIANGLE} /B Do", f"{HATCH} /S0 Do"),
        (
            f"{UNEVEN} /W1 Do",
            "/A3 gs /C Do",
            f"{ELLIPSE} /E1 Do",
            f"{HATCH} /T1 Do",
        ),
        ("/L gs /W0 Do", "/L gs /E0 Do", "/L gs /T0 Do", "/L gs /S0 Do"),
        ("/L gs /W1 Do", "/O gs /W0 Do", "/P gs /S1 Do", "/P gs /W0 Do"),
        (
            f"/L gs {HATCH} /W0 Do",
            f"/L gs {ELLIPSE} /E1 Do",
            "/O gs /A4 gs /C Do",
            f"/P gs {TRIANGLE} /B Do",
        ),
        ("/M Do", "/A2 gs /M Do", f"{HATCH} /M Do", "/L gs /M Do"),
        ("/W0 Do", "/E1 Do", f"{HATCH} /T1 Do", "/L gs /S0 Do"),
        ("/W1 Do", f"{HATCH} /S0 Do", "/L gs /E0 Do", "/M Do"),
    ]


def cells(drawn: Sequence[str]) -> str:
    """Return bars, then `drawn` by cell.

    A soft mask is set in the page's space, the rest in the cell's.
    """
    out = ["q /U Do Q"]
    for item, (x, y) in zip(drawn, CELLS, strict=True):
        first, _, rest = item.partition(" gs ")
        masked = first in {"/L", "/O", "/P"}
        state, drawing = (f"{first} gs ", rest) if masked else ("", item)
        out.append(f"q {state}1 0 0 1 {x} {y} cm {drawing} Q")
    return " ".join(out)


def resources(content: str, *kinds: tuple[str, dict[str, str]]) -> str:
    """Return the resources `content` names, of `kinds`: each a key and its entries."""
    words = set(content.split())
    out: list[str] = []
    for key, entries in kinds:
        named = " ".join(f"{name} {entries[name]}" for name in entries if name in words)
        out.append(f"{key} << {named} >>")
    return f"/Resources << {' '.join(out)} >>"


def drawings(bodies: list[str | bytes]) -> tuple[dict[str, str], dict[str, str]]:
    """Append what the pages draw; return the ExtGStates and the forms by name."""
    states = {f"/A{i}": f"<< /ca {alpha} >>" for i, alpha in enumerate(ALPHAS)}
    grey = shading("DeviceGray", ("0.1", "1", "0.4", "0", "0.8"))
    entries = " ".join(f"{name} {state}" for name, state in states.items())
    bodies[2] = f"<< /ExtGState << {entries} >> /Shading << /G {grey} >> >>"
    forms = {"D": backdrop(bodies)}
    shapes = {"W": whole, "E": ends, "T": thin, "S": slanted}
    for seed, (name, shape) in enumerate(shapes.items(), 2):
        # Paths of 5 runs: a fuzz target must save the file in under 1 s.
        paths = [
            f"{colour} {' '.join(map(shape, LENGTHS[first : first + 5]))} f"
            for first, colour in zip(range(0, 200, 5), colours(seed), strict=False)
        ]
        clear = " ".join(f"/A{i % 7} gs {path}" for i, path in enumerate(paths))
        forms[f"{name}0"] = form(bodies, "", " ".join(paths))
        forms[f"{name}1"] = form(bodies, "/Resources 3 0 R", clear)
    for name, content in (("M", segments()), ("C", clipped()), ("B", bands())):
        forms[name] = form(bodies, "", content)
    forms["U"] = form(bodies, "/Resources 3 0 R", under())
    named = {f"/{name}": f"{number} 0 R" for name, number in forms.items()}
    return states | masks(bodies), named


def painted(*, knockout: bool) -> bytes:
    """Return the file: 8 pages of runs, then 2 of runs in a group.

    With `knockout` the 8 are each in a knockout group, the ninth's group, which is
    isolated, is one, and the tenth's is nested in one.
    """
    bodies: list[str | bytes] = ["<< /Type /Catalog /Pages 2 0 R >>", "", ""]
    states, forms = drawings(bodies)

    def used(content: str, inner: str) -> str:
        """Return the resources of `content`, its /X the form `inner`."""
        entries = forms | {"/X": inner}
        return resources(content, ("/ExtGState", states), ("/XObject", entries))

    def group(content: str, keys: str, inner: str = "") -> str:
        """Append a group; return a reference to it."""
        keys = f"/Group << /S /Transparency {keys} >> {used(content, inner)}"
        return f"{form(bodies, keys, content)} 0 R"

    kids: list[int] = []
    for index, drawn in enumerate(contents()):
        content, inner = cells(drawn), ""
        if index == ISOLATED:
            inner = group(content, f"/I true /K {str(knockout).lower()}")
            content = "/X Do"
        elif index == NESTED:
            inner = group(content, "")
            content = "/A4 gs /X Do"
            if knockout:
                outer = f"q 1 0 0 1 7 0 cm /U Do Q {content}"
                inner, content = group(outer, "/K true", inner), "/X Do"
        elif knockout:
            inner, content = group(content, "/K true"), "/X Do"
        content = f"q /D Do Q {content}"
        start = "<< /Filter /FlateDecode "
        stream = add(bodies, flate(start, content.encode()))
        page = f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {SIZE}] "
        page += f"/Contents {stream} 0 R {used(content, inner)} >>"
        kids.append(add(bodies, page))
    refs = " ".join(f"{kid} 0 R" for kid in kids)
    bodies[1] = f"<< /Type /Pages /Kids [{refs}] /Count {len(kids)} >>"
    return write(bodies)


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    return {
        "render/painted-runs.pdf": painted(knockout=False),
        "render/painted-runs-knockout.pdf": painted(knockout=True),
    }
