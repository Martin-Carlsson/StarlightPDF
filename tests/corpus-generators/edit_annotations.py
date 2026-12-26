"""Corpus files of tests/corpus/edit: annotations the API cannot add, on edited text.

Each shows fox.pdf's paragraph once: The quick brown, over fox jumps, from 20, 170.
"""

from blocks import single
from edit import BOX, FOX, lines, simple
from pdf import stream


def annotated(annots: str, *rest: str | bytes) -> bytes:
    """Return the page with `annots`, object 8, and objects 9 on `rest`."""
    return single(
        f"{BOX} /Resources << /Font << /F 5 0 R >> >> /Annots 8 0 R",
        b"0 0 1 rg " + lines(10, 20, 170, 12, "The quick brown", "fox jumps"),
        *simple(FOX, 5),
        f"[{annots}]",
        *rest,
    )


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    return {
        # ISO 32000-2:2020, 12.5.6.5, 12.5.6.10, 12.5.6.14: a link, written directly, on
        # brown; a highlight, painted red by its own appearance, on quick, its Rect 2
        # wider on each side; its pop-up; an underline without appearance on fox.
        "edit/annotated.pdf": annotated(
            "<< /Type /Annot /Subtype /Link /P 3 0 R /Rect [62 168 87 178] /QuadPoints "
            "[62 178 87 178 62 168 87 168] /Border [0 0 2] /H /O "
            "/A << /S /URI /URI (https://example.invalid/) >> >> 9 0 R 10 0 R 11 0 R",
            "<< /Type /Annot /Subtype /Highlight /P 3 0 R /F 4 /Rect [36 166 61 180] "
            "/QuadPoints [38 178 59 178 38 168 59 168] /C [0 1 0] /CA 0.5 /T (Ada) "
            "/Contents (Look) /M (D:20260102030405Z) /Popup 10 0 R "
            "/AP << /N 12 0 R >> >>",
            "<< /Type /Annot /Subtype /Popup /P 3 0 R /Parent 9 0 R "
            "/Rect [120 20 180 60] >>",
            "<< /Type /Annot /Subtype /Underline /P 3 0 R /Rect [20 156 33 166] "
            "/QuadPoints [20 166 33 166 20 156 33 156] /C [1 0 0] >>",
            stream(
                "<< /Type /XObject /Subtype /Form /BBox [0 0 25 14] /Resources << >> ",
                b"1 0 0 rg 0 0 25 14 re f",
            ),
        ),
        # A highlight on brown whose QuadPoints lack their last number (12.5.6.10).
        "edit/annotated-damaged.pdf": annotated(
            "<< /Type /Annot /Subtype /Highlight /P 3 0 R /Rect [62 168 87 178] "
            "/QuadPoints [62 178 87 178 62 168 87] /C [0 1 0] >>",
        ),
    }
