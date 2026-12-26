"""Corpus files of tests/corpus/edit: annotations the library does not make, on text.

A 200 by 200 page shows The quick brown over fox jumps in 10 points, black, from 20,
172, 12 apart.
"""

from blocks import single
from edit import BOX, FOX, lines, page, simple


def annotated(*annotations: str) -> bytes:
    """Return the page with `annotations`, each the entries of one, objects 8 on."""
    listed = " ".join(f"{8 + at} 0 R" for at in range(len(annotations)))
    return single(
        f"{BOX} /Resources << /Font << /F 5 0 R >> >> /Annots [{listed}]",
        lines(10, 20, 172, 12, "The quick brown", "fox jumps"),
        *simple(FOX, 5),
        *(f"<< /Type /Annot {entries} >>" for entries in annotations),
    )


def link(entries: str, target: str, left: int = 38) -> str:
    """Return the entries of a link to `target` from `left` to 87, with `entries`."""
    return (
        f"/Subtype /Link /Rect [{left} 170 87 180] {entries}/Border [0 0 0] "
        f"/A << /S /URI /URI (https://example.invalid/{target}) >>"
    )


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    return {
        # Over quick brown, the first link with QuadPoints, the second without.
        "edit/annotations-links.pdf": annotated(
            link("/QuadPoints [38 180 87 180 38 170 87 170] ", "a"), link("", "b")
        ),
        # A link over brown whose QuadPoints are over quick, outside its Rect.
        "edit/annotations-outside.pdf": annotated(
            link("/QuadPoints [38 180 59 180 38 170 59 170] ", "a", 62)
        ),
        # A highlight over brown and its pop-up.
        "edit/annotations-popup.pdf": annotated(
            "/Subtype /Highlight /Rect [62 170 87 180] "
            "/QuadPoints [62 180 87 180 62 170 87 170] /C [0 1 0] /CA 0.5 /T (Ada) "
            "/Contents (Look here) /Popup 9 0 R",
            "/Subtype /Popup /Rect [87 60 187 180] /Parent 8 0 R",
        ),
        # A highlight over brown whose QuadPoints are six numbers.
        "edit/annotations-odd.pdf": annotated(
            "/Subtype /Highlight /Rect [62 170 87 180] "
            "/QuadPoints [62 180 87 180 62 170]"
        ),
        # The nij in their place, leaning by 0.3 of its height, without annotations.
        "edit/annotations-slanted.pdf": page(
            b"BT /F 10 Tf 1 0 0.3 1 20 172 Tm (The nij) Tj ET"
        ),
    }
