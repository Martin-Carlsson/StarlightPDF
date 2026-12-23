"""Corpus files whose pages are imposed on sheets.

ISO 32000-2:2020, 7.7.3.3, 8.10, 11.4.7 and 11.6.6.
"""

from pdf import stream, write

CATALOG = "<< /Type /Catalog /Pages 2 0 R >>"
# Opaque fills of 100 by 100: red, green, blue, yellow and magenta.
COLOURS = ("1 0 0", "0 1 0", "0 0 1", "1 1 0", "1 0 1")
SQUARE = "/MediaBox [0 0 100 100]"
# Multiply and Difference (11.3.5.2).
BLENDS = (
    "/Resources << /ExtGState << /M << /BM /Multiply >> /D << /BM /Difference >> >> >>"
)


def pages(*bodies: str) -> list[str | bytes]:
    """Return a catalog, a root and a page of each body, its contents to follow."""
    count = len(bodies)
    kids = " ".join(f"{number} 0 R" for number in range(3, count + 3))
    return [
        CATALOG,
        f"<< /Type /Pages /Kids [{kids}] /Count {count} >>",
        *(
            f"<< /Type /Page /Parent 2 0 R {body} /Contents {at + count + 3} 0 R >>"
            for at, body in enumerate(bodies)
        ),
    ]


def five() -> bytes:
    """Return five pages of 100 by 100, each filled with its colour of COLOURS."""
    fills = [f"{colour} rg 0 0 100 100 re f".encode() for colour in COLOURS]
    return write(
        pages(*[f"{SQUARE} /Resources << >>"] * 5)
        + [stream("<< ", fill) for fill in fills]
    )


def fit() -> bytes:
    """Return a page of 200 by 100, red then blue, and one of 25 by 50, green."""
    return write(
        [
            *pages(
                "/MediaBox [0 0 200 100] /Resources << >>",
                "/MediaBox [0 0 25 50] /Resources << >>",
            ),
            stream("<< ", b"1 0 0 rg 0 0 100 100 re f 0 0 1 rg 100 0 100 100 re f"),
            stream("<< ", b"0 1 0 rg 0 0 25 50 re f"),
        ]
    )


def group() -> bytes:
    """Return two pages of 100 by 100, each a transparency group (11.4.7).

    The first, in DeviceRGB, fills its top half 0.4 0.4 0.8, then 20 60 60 30
    0.4 1 0.2 by Multiply and 0 0 50 40 red by Difference, over nothing. The
    second, a knockout group, fills it all 0.4 0.4 0.8, then 20 20 60 60
    0.4 1 0.2 by Multiply.
    """
    return write(
        [
            *pages(
                f"{SQUARE} /Group << /S /Transparency /CS /DeviceRGB >> {BLENDS}",
                f"{SQUARE} /Group << /S /Transparency /K true >> {BLENDS}",
            ),
            stream(
                "<< ",
                b"0.4 0.4 0.8 rg 0 50 100 50 re f /M gs 0.4 1 0.2 rg 20 60 60 30 re f"
                b" /D gs 1 0 0 rg 0 0 50 40 re f",
            ),
            stream(
                "<< ",
                b"0.4 0.4 0.8 rg 0 0 100 100 re f /M gs 0.4 1 0.2 rg 20 20 60 60 re f",
            ),
        ]
    )


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    return {
        "impose/fit.pdf": fit(),
        "impose/five.pdf": five(),
        "impose/group.pdf": group(),
    }
