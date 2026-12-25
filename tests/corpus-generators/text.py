"""Corpus files of tests/corpus/text: text in spans of one font, size and color.

Unless noted, a 200 by 200 page shows text in 10 points, each code 500 wide and its
font 0.8 em above the baseline and 0.2 em below, so each character is 5 wide and 10
high.
"""

from blocks import descriptor, shown, single
from redact import SANS

# ISO 32000-2:2020, 9.8: a descriptor's metrics, 0.8 em up and 0.2 em down.
METRICS = "/FontBBox [0 -200 1000 800] /Ascent 800 /Descent -200"


def named(base: str, at: int) -> str:
    """Return a Type 1 font `base` not embedded, A to F 500 wide, descriptor `at`."""
    return (
        f"<< /Type /Font /Subtype /Type1 /BaseFont /{base} /FirstChar 65 "
        f"/LastChar 70 /Widths [500 500 500 500 500 500] /FontDescriptor {at} 0 R >>"
    )


def pair(first: str, second: str, data: bytes) -> bytes:
    """Return a page showing `data` in F1, font `first`, and F2, font `second`."""
    return single(
        "/MediaBox [0 0 200 200] /Resources << /Font << /F1 5 0 R /F2 6 0 R >> >>",
        data,
        named(first, 7),
        named(second, 8),
        descriptor(first, 32, METRICS),
        descriptor(second, 32, METRICS),
    )


def pattern() -> bytes:
    """Return a page showing AB filled with an axial shading pattern (8.7.4.5.3)."""
    return single(
        "/MediaBox [0 0 200 200] /Resources << /Font << /F 5 0 R >> "
        "/Pattern << /P 7 0 R >> >>",
        b"/Pattern cs /P scn BT /F 10 Tf 20 100 Td (AB) Tj ET",
        named("SLSans", 6),
        SANS,
        (
            "<< /PatternType 2 /Shading << /ShadingType 2 /ColorSpace /DeviceRGB "
            "/Coords [0 0 200 0] /Function << /FunctionType 2 /Domain [0 1] "
            "/C0 [1 0 0] /C1 [0 0 1] /N 1 >> >> >>"
        ),
    )


def opacity() -> bytes:
    """Return a page showing AB filled, then CD only stroked, under ca 0.5, CA 0.25."""
    return single(
        "/MediaBox [0 0 200 200] /Resources << /Font << /F 5 0 R >> "
        "/ExtGState << /G << /Type /ExtGState /ca 0.5 /CA 0.25 >> >> >>",
        b"/G gs BT /F 10 Tf 20 100 Td (AB) Tj 1 Tr 0 -50 Td (CD) Tj ET",
        named("SLSans", 6),
        SANS,
    )


def many(fill: bytes) -> bytes:
    """Return a page of 64 lines of 64 A in 2 points, 3 apart, `fill` after every other.

    Black after the rest; uncompressed, so that any `fill` gives content as long.
    """
    glyphs = b"(A) Tj " + fill + b" (A) Tj 0 g "
    data = b"BT /F 2 Tf 3 TL 10 195 Td" + (b" T* " + glyphs * 32) * 64 + b"ET"
    return shown(data)


def files() -> dict[str, bytes]:
    """Return each file's path under tests/corpus and its bytes."""
    return {
        # AB in Helvetica then CD in Times-Bold, 12 points; ABCD in Helvetica below.
        "text/fonts.pdf": pair(
            "Helvetica",
            "Times-Bold",
            b"BT /F1 12 Tf 20 100 Td (AB) Tj /F2 12 Tf (CD) Tj ET "
            b"BT /F1 12 Tf 20 50 Td (ABCD) Tj ET",
        ),
        # AB in SLSans, then CD in SLSerif 5 after.
        "text/words.pdf": pair(
            "SLSans",
            "SLSerif",
            b"BT /F1 10 Tf 20 100 Td (AB) Tj ET BT /F2 10 Tf 35 100 Td (CD) Tj ET",
        ),
        "text/subset.pdf": single(
            "/MediaBox [0 0 200 200] /Resources << /Font << /F 5 0 R >> >>",
            b"BT /F 10 Tf 20 100 Td (AB) Tj ET",
            named("ABCDEF+SLSans", 6),
            SANS,
        ),
        "text/scaled.pdf": shown(b"BT /F 10 Tf 2 0 0 2 20 100 Tm (AB) Tj ET"),
        "text/cmyk.pdf": shown(b"BT /F 10 Tf 20 100 Td 0 1 1 0 k (AB) Tj ET"),
        "text/colour-change.pdf": shown(
            b"BT /F 10 Tf 20 100 Td 1 0 0 rg (AB) Tj 0 0 1 rg (CD) Tj ET"
        ),
        # Fill red, stroke blue: AB only stroked, CD 50 lower invisible.
        "text/stroked.pdf": shown(
            b"1 0 0 rg 0 0 1 RG BT /F 10 Tf 1 Tr 20 100 Td (AB) Tj "
            b"3 Tr 0 -50 Td (CD) Tj ET"
        ),
        "text/pattern.pdf": pattern(),
        "text/opacity.pdf": opacity(),
        "text/many-one-colour.pdf": many(b"0 g"),
        "text/many-two-colours.pdf": many(b"1 g"),
    }
