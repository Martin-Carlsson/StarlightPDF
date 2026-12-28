"""Seeds of fuzz target replace-text, tests/corpus/replace-seeds.

A line of options, a space and the query; the replacement; then a whole file or the
content of two pages, as edit_seeds.py says of one. Options are `-` or letters: c
case_sensitive, w whole_words, r regex, s a progress callback that cancels at its
second call, f fallback fonts, then `=` and a comma list of pages if any.
"""

from blocks import CATALOG, sans
from edit_seeds import LINE, PARAGRAPH, sealed, tagged, vertical
from pdf import stream, write
from redact import SANS
from search import ligature

# 64 lines of 64 A in 2 points, each line a word.
MANY = b"BT /F 2 Tf 3 TL 10 195 Td" + (b" (" + b"A" * 64 + b") '") * 64 + b" ET"


def seed(asked: str, replacement: str, rest: bytes = PARAGRAPH) -> bytes:
    """Return a seed of the options and query `asked`, the `replacement` and `rest`."""
    return f"{asked}\n{replacement}\n".encode() + rest


def patterns() -> dict[str, bytes]:
    """Return seeds of queries, options and replacements."""
    return {
        "plain": seed("- fox", "box"),
        "grow": seed("- quick", "quicker and quicker"),
        "remove": seed("w the", ""),
        "once": seed("- a", "aa", LINE),
        "case": seed("c The", "A"),
        "lines": seed("- brown fox", "box"),
        "break": seed("- brown", r"red\nand brown"),
        "groups": seed(r"r (\w+) (\w+)", "$2 $1"),
        "named": seed("r (?P<first>quick)|fox", "${first}$$$0$x"),
        "pages": seed("r=1,0,1 o.", "e"),
        "no-pages": seed("= fox", "box"),
        "fallback": seed("f fox", "\u03a9 fox"),
        "cancelled": seed("s fox", "box"),
        "invalid": seed("r (", "box"),
        "empty-match": seed("r x*", "box"),
        "text-controls": seed("- fox", "A\td\ra\0\x7f\u0085\u2028"),
        "text-right-to-left": seed("f fox", "\u05e9\u05dc\u05d5\u05dd"),
    }


def shared_annotations() -> bytes:
    """Return 50 pages listing the same 1,000 highlights over their text."""
    kids = " ".join(f"{number} 0 R" for number in range(7, 57))
    listed = " ".join(f"{number} 0 R" for number in range(57, 1057))
    page = (
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] "
        "/Resources << /Font << /F 4 0 R >> >> /Contents 3 0 R /Annots 6 0 R >>"
    )
    highlight = (
        "<< /Type /Annot /Subtype /Highlight /Rect [20 158 115 168] "
        "/QuadPoints [20 168 115 168 20 158 115 158] >>"
    )
    return write(
        [
            CATALOG,
            f"<< /Type /Pages /Kids [{kids}] /Count 50 >>",
            stream("<< ", b"BT /F 10 Tf 20 160 Td (The quick brown fox) Tj ET"),
            sans(32, 126, "/Encoding /WinAnsiEncoding ", descriptor=5),
            SANS,
            f"[{listed}]",
            *[page] * 50,
            *[highlight] * 1000,
        ]
    )


def costly() -> dict[str, bytes]:
    """Return seeds of much to match or write."""
    return {
        "costly-size": seed("r .{2000}Z", "A", MANY),
        "costly-words": seed("rw (?:A| )+Z|A", "A", MANY),
        "costly-shared-annotations": seed(
            "- quick", "very quick", shared_annotations()
        ),
        "costly-groups": seed("r (A)", "$1" * 2000, MANY),
        "costly-whole": seed("r .+", "$0" * 2000, MANY),
        "many": seed("r A+", "AA", MANY),
        # More groups than are allowed.
        "groups-many": seed("r " + "()" * 2000, "A"),
    }


def contents() -> dict[str, bytes]:
    """Return seeds of the fonts, content and files around text."""
    drawn = b"q 1 0 0 1 20 150 cm /X Do Q 1 0 0 rg 1 0 0 1 20 80 cm /X Do"
    mixed = (
        b"BT /F 10 Tf 20 160 Td (The qu) Tj 1 0 0 rg 0.5 Tc 90 Tz (ick) Tj 0 g 3 Ts "
        b"( fox) Tj ET"
    )
    return {
        "form": seed("- brown", "red", drawn),
        "mixed": seed("- quick", "slow", mixed),
        "marked": seed(
            "- Ada", "Eva", b"/Span << /ActualText (Ada) >> BDC " + LINE + b" EMC"
        ),
        "streams": seed(
            "- the fox",
            "a fox",
            b"BT /F 10 Tf 20 160 Td (The)\x0cTj 12 TL T*\x0c(fox) Tj ET",
        ),
        # The quick / fox, two bytes a glyph.
        "type0": seed(
            "- quick",
            "brown",
            b"BT /G 10 Tf 12 TL 20 160 Td <0012000A00070003000F001000010006000B> Tj T* "
            b"<0004000D0011> Tj ET",
        ),
        "type3": seed("- B", "CC", b"BT /H 10 Tf 20 160 Td (ABC) Tj ET"),
        "ligature": seed("- fi", "ce", ligature()),
        "ligature-part": seed("- f", "c", ligature()),
        "vertical": seed("- A", "B", vertical()),
        "tagged": seed("- Ada", "Adam", tagged()),
        "encrypted": seed("f Ada", "fox", sealed()),
    }


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    seeds = patterns() | costly() | contents()
    return {f"replace-seeds/{name}.bin": data for name, data in seeds.items()}
