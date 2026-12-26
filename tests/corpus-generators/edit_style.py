"""Corpus files of tests/corpus/edit: how edited text looks.

Each shows one line from 20, 100, unless noted.
"""

from blocks import single
from edit import BOX, FOX, glyphs, page, simple
from fonts import Font

# FOX's characters, each 600 wide.
BOLD = Font(
    postscript="SLFox-Bold",
    glyphs=glyphs({600: "".join(character for character, _, _, _ in FOX.glyphs)}),
)
# ISO 32000-2:2020, 8.7.4.5.3: red at both ends.
SHADING = (
    "<< /PatternType 2 /Shading << /ShadingType 2 /ColorSpace /DeviceRGB "
    "/Coords [0 0 200 0] /Function << /FunctionType 2 /Domain [0 1] "
    "/C0 [1 0 0] /C1 [1 0 0] /N 1 >> >> >>"
)


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    return {
        # Displayed in 10, 12 and 10 points.
        "edit/style-bold.pdf": single(
            f"{BOX} /Resources << /Font << /F 5 0 R /B 8 0 R >> >>",
            b"2 0 0 2 0 0 cm BT /F 5 Tf 10 50 Td (The ) Tj 1 0 0 rg /B 6 Tf (quick) Tj "
            b"0 g /F 5 Tf ( brown) Tj ET",
            *simple(FOX, 5),
            *simple(BOLD, 8),
        ),
        # All in one string.
        "edit/style-pattern.pdf": single(
            f"{BOX} /Resources << /Font << /F 5 0 R >> /Pattern << /P 8 0 R >> >>",
            b"/Pattern cs /P scn BT /F 10 Tf 20 100 Td (The quick brown) Tj ET",
            *simple(FOX, 5),
            SHADING,
        ),
        # In size 0, 6 apart, then in 10 points, on its line and 30 below.
        "edit/style-size.pdf": page(
            b"BT /F 0 Tf 6 Tc 20 100 Td (fox) Tj 0 Tc /F 10 Tf (jumps) Tj "
            b"0 -30 Td (box) Tj ET"
        ),
        # Its font set by gs alone; another line 30 below.
        "edit/style-set.pdf": single(
            f"{BOX} /Resources << /ExtGState << /G << /Font [5 0 R 10] >> >> >>",
            b"/G gs BT 20 100 Td (The quick brown) Tj 0 -30 Td (jumps) Tj ET",
            *simple(FOX, 5),
        ),
        "edit/style-state.pdf": page(
            b"0 0 1 rg 1 0 0 RG 2 w BT /F 10 Tf 20 100 Td (The ) Tj "
            b"1 Tc 2 Tw 150 Tz 2 Ts 1 Tr (quick ) Tj "
            b"0 Tc 0 Tw 100 Tz 0 Ts 0 Tr (fox) Tj 1 Tc 50 Tz ( jumps) Tj ET"
        ),
    }
