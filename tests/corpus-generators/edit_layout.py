"""Corpus files of tests/corpus/edit: how edited text is laid out.

Unless noted, a 200 by 200 page shows paragraphs in 10 points, lines 14 apart, the first
baseline 30 from the top. Their letters are 5 wide and a space 3.
"""

from edit import lines, page

# 51, 61 and 15 wide.
ROWS = ("book on hub", "noon upon box", "hub")


def placed(*rows: tuple[float, float, str], turn: str = "1 0 0 1") -> bytes:
    """Return a text object of `rows` in F: x, baseline y and the items of a TJ.

    `turn` begins each one's text matrix.
    """
    shown = " ".join(f"{turn} {x:g} {y:g} Tm [{items}] TJ" for x, y, items in rows)
    return f"BT /F 10 Tf {shown} ET".encode()


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    book, noon, hub = (f"({row})" for row in ROWS)
    return {
        # Above a gray bar, and before a line at 120, 40 placed from its last.
        "edit/layout-start.pdf": page(
            b"0.5 g 20 105 61 5 re f 0 g "
            + lines(10, 20, 170, 14, *ROWS).removesuffix(b"ET")
            + b"100 -102 Td (book on hub) Tj ET"
        ),
        # Centered on 60; 70 below, ending at 100.
        "edit/layout-aligned.pdf": page(
            placed((34.5, 170, book), (29.5, 156, noon), (52.5, 142, hub))
            + b" "
            + placed((49, 100, book), (39, 86, noon), (85, 72, hub))
        ),
        # Each space but the last line's widened by 2, to 65.
        "edit/layout-justified.pdf": page(
            placed(
                (20, 170, "(on) -200 ( box) -200 ( no) -200 ( hub)"),
                (20, 156, "(noon) -200 ( upon) -200 ( box)"),
                (20, 142, "(hub knob no)"),
            )
        ),
        # The first line indented by 10.
        "edit/layout-indent.pdf": page(
            placed((30, 170, "(book on)"), (20, 156, noon), (20, 142, hub))
        ),
        # Both ending at 81, the second starting 0.4 after the first; 70 below, 0.6.
        "edit/layout-starts.pdf": page(
            placed((20, 170, noon), (20.4, 156, "(noon) 40 ( book box)"))
            + b" "
            + placed((20, 100, noon), (20.6, 86, "(noon) 60 ( book box)"))
        ),
        # The second ending 0.4 before the first, at 81; 70 below, 0.6.
        "edit/layout-ends.pdf": page(
            placed((20, 170, noon), (20, 156, "(noon book) 40 ( box)"), (20, 142, hub))
            + b" "
            + placed((20, 100, noon), (20, 86, "(noon book) 60 ( box)"), (20, 72, hub))
        ),
        # Some letters and a space widened, by 1 and 2.
        "edit/layout-spaced.pdf": page(
            placed(
                (20, 170, "(b) -100 (o) -100 (ok on hub)"),
                (20, 156, "(n) -100 (oon) -200 ( upon box)"),
                (20, 142, "(h) -100 (u) -100 (b)"),
            )
        ),
        # Its baseline towards 0.6, 0.8 from 60, 40.
        "edit/layout-turned.pdf": page(
            b"q 0.6 0.8 -0.8 0.6 60 40 cm " + lines(10, 0, 0, 14, *ROWS) + b" Q"
        ),
        # Its letters leaning by 0.2 of their height, its lines all from 20.
        "edit/layout-skewed.pdf": page(
            placed((20, 170, book), (20, 156, noon), (20, 142, hub), turn="1 0 0.2 1")
        ),
        # Upright on a page displayed turned, cropped and twice as large.
        "edit/layout-display.pdf": page(
            b"q 0 1 -1 0 40 40 cm " + lines(10, 0, 0, 14, *ROWS) + b" Q",
            entries="/MediaBox [0 0 200 200] /CropBox [10 20 170 190] /Rotate 90 "
            "/UserUnit 2",
        ),
    }
