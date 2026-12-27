"""Corpus files of tests/corpus/edit: right-to-left text to edit.

Each page, 200 by 200, shows text in 10 points in an embedded subset font, its codes
glyph numbers and each line's shown from left to right, lines 14 apart, the first
baseline 30 from the top.
"""

from collections.abc import Mapping, Sequence

from blocks import CATALOG, OLAM, SHALOM, to_unicode
from edit import BOX, glyphs, simple
from edit_fonts import INFO
from fonts import Font
from pdf import stream, write
from redact import content, refs

ALEF, PATAH = "\u05d0", "\u05b7"
WIDE_ALEF, PATAH_ALEF = "\ufb21", "\ufb2e"
HEBREW = Font(
    postscript="SLHebrew-Regular",
    glyphs=[
        *glyphs(
            {
                200: "\u05d9",
                250: "(",
                300: " \u05d5",
                350: ")",
                400: "123abcde",
                500: "\u05dc\u05d8\u05d1",
                600: "\u05dd\u05e2",
                700: "\u05e9",
            }
        ),
        # An empty outline; then two that show U+05D0.
        (ALEF, 0, 0, 900),
        (WIDE_ALEF, 700, 700, 800),
        (PATAH_ALEF, 750, 700, 850),
    ],
)
# Each presentation form's advance and letters: isolated dal, alef, reh and beh;
# initial, medial and final beh; final alef; lam-alef isolated and final; initial lam.
FORMS = {
    "\ufea9": (500, "\u062f"),
    "\ufe8d": (200, "\u0627"),
    "\ufead": (400, "\u0631"),
    "\ufe8f": (650, "\u0628"),
    "\ufe91": (350, "\u0628"),
    "\ufe92": (450, "\u0628"),
    "\ufe90": (550, "\u0628"),
    "\ufe8e": (250, "\u0627"),
    "\ufefb": (750, "\u0644\u0627"),
    "\ufefc": (850, "\u0644\u0627"),
    "\ufedf": (300, "\u0644"),
}
ARABIC = Font(
    postscript="SLForms-Regular",
    glyphs=[
        *glyphs({300: " "}),
        *((form, wide - 100, 700, wide) for form, (wide, _) in FORMS.items()),
    ],
)
TOV, YOM = "\u05d8\u05d5\u05d1", "\u05d9\u05d5\u05dd"
# A line's x and the items of its TJ, a string or a move.
Row = tuple[float, Sequence[str | float]]

# Lines 60, 51 and 20 wide, as shown.
FIRST, SECOND, LAST = (
    " ".join(words)[::-1]
    for words in ((SHALOM, OLAM, TOV), (YOM, TOV, SHALOM), (OLAM,))
)
# To the right edge, 120.
RIGHT: Sequence[Row] = [(60, [FIRST]), (69, [SECOND]), (100, [LAST])]
# The second's spaces 4.5 wider.
JUSTIFIED: Sequence[Row] = [
    (60, [FIRST]),
    (60, [f"{SHALOM[::-1]} ", -450, f"{TOV[::-1]} ", -450, YOM[::-1]]),
    (100, [LAST]),
]


def shown(texts: Sequence[str], rows: Sequence[Row]) -> bytes:
    """Return a text object of `rows`, each character by the first of `texts` it is."""

    def item(given: str | float) -> str:
        if isinstance(given, str):
            codes = (texts.index(character) + 1 for character in given)
            return f"<{''.join(f'{code:04X}' for code in codes)}>"
        return f"{given:g}"

    lines = " ".join(
        f"1 0 0 1 {x:g} {170 - 14 * number} Tm [{' '.join(map(item, items))}] TJ"
        for number, (x, items) in enumerate(rows)
    )
    return f"BT /F 10 Tf {lines} ET".encode()


def document(font: Font, *pages: tuple[Sequence[str], Sequence[Row]]) -> bytes:
    """Return a page of each of `pages`: the text of `font`'s codes 1 on, and lines."""
    name = f"/ABCDEF+{font.postscript}"
    widths = " ".join(str(advance) for _, _, _, advance in font.glyphs)
    kids = range(6, 6 + 4 * len(pages), 4)
    bodies = [
        CATALOG,
        f"<< /Type /Pages /Kids [{refs(kids)}] /Count {len(pages)} >>",
        (
            f"<< /Type /Font /Subtype /CIDFontType2 /BaseFont {name} {INFO} "
            f"/FontDescriptor 4 0 R /CIDToGIDMap /Identity /W [1 [{widths}]] >>"
        ),
        *simple(font, 3)[1:],
    ]
    for at, (texts, rows) in zip(kids, pages, strict=True):
        pairs = (
            f"<{code:04X}> <{text.encode('utf-16-be').hex()}>"
            for code, text in enumerate(texts, 1)
            if text
        )
        bodies += [
            (
                f"<< /Type /Page /Parent 2 0 R {BOX} /Contents {at + 1} 0 R "
                f"/Resources << /Font << /F {at + 2} 0 R >> >> >>"
            ),
            stream("<< ", shown(texts, rows)),
            (
                f"<< /Type /Font /Subtype /Type0 /BaseFont {name} /Encoding /Identity-H"
                f" /DescendantFonts [3 0 R] /ToUnicode {at + 3} 0 R >>"
            ),
            content(to_unicode(*pairs)),
        ]
    return write(bodies)


def hebrew(*pages: Sequence[Row]) -> bytes:
    """Return `pages` in HEBREW, its last code read as two characters."""
    texts = [character for character, _, _, _ in HEBREW.glyphs]
    return document(HEBREW, *(([*texts[:-1], ALEF + PATAH], rows) for rows in pages))


def arabic(*pages: Mapping[str, str], joined: bool = False) -> bytes:
    """Return a page of isolated dal, alef and reh for each of `pages`.

    Each gives the text of the forms ARABIC has, nothing for one not read. Where
    `joined`, one more shows initial and final beh.
    """
    two = [([" ", *FORMS], [(111, ["\ufe90\ufe91"])])] if joined else []
    return document(
        ARABIC,
        *(
            (
                [" ", *(texts.get(form, "") for form in FORMS)],
                [(109, [texts[form] for form in "\ufead\ufe8d\ufea9"])],
            )
            for texts in pages
        ),
        *two,
    )


def aligned() -> bytes:
    """Return Hebrew of one line, of three to each edge and justified; then Latin.

    The Latin has a Hebrew word and a number, a Hebrew word in two lines, and none.
    """
    word = SHALOM[::-1]
    return hebrew(
        [(76, [f"{OLAM[::-1]} {word}"])],
        RIGHT,
        [(60, [line]) for line in (FIRST, SECOND, LAST)],
        JUSTIFIED,
        [(20, [f"abcde abcde 123 {word}"])],
        [(20, [f"abcde abcd {word}"]), (20, ["abcde abcd"])],
        [(20, ["abcde abcde"])],
    )


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    every = {form: form for form in FORMS}
    # Medial beh and lam-alef.
    missing = {"\ufe92", "\ufefb", "\ufefc"}
    return {
        "edit/bidi-arabic.pdf": arabic(
            every,
            {form: form for form in FORMS if form not in missing},
            {form: letters for form, (_, letters) in FORMS.items()},
            joined=True,
        ),
        "edit/bidi-hebrew.pdf": aligned(),
    }
