r"""Seeds of fuzz target shape, tests/corpus/shape-seeds: fonts of tests/corpus/shape.

A line of the width lines wrap in, a space and their alignment, then one of the text,
\n breaking a line, then the font.
"""

import pathlib

import shape
from shape import ACUTE, CIRCUMFLEX, DOT

# The line of the text of each font, which its lookups shape, and that line's options.
TEXTS = {
    "apart": ("0.5 Start", " ".join(["x" + "\u0436" * 200 + "x"] * 90)),
    "cut": ("20 Start", "A AB"),
    "damaged-gdef": ("20 Start", f"EFE{ACUTE}F EF AV"),
    "damaged-glyph": ("15 End", "fix fix"),
    "damaged-gpos": ("20 Center", "fiAV fix"),
    "damaged-gsub": ("20 Justify", "fiAV AV EF"),
    "damaged-half": ("15 Start", "fix fix"),
    "damaged-kern": ("15 End", "AV AV"),
    "damaged-lookup": ("40 Center", "fixAVEF xEF"),
    "damaged-outline": ("20 End", "fix abx fi"),
    "features": ("40 Justify", r"abcdegh jklmj no\np st"),
    "flags": (
        "50 Start",
        (
            f"AbVA\ufb01V C\ufb01DCbD E{ACUTE}FEbF G{DOT}HG{ACUTE}H I{DOT}JI{ACUTE}J "
            f"bK LML{ACUTE}M N{ACUTE}O"
        ),
    ),
    "kern": ("30 Justify", r"AV AV A AV\nAVA"),
    "kern-both": ("15 Center", "AV AV"),
    "kern-table": ("22.5 End", "AVA AV AV"),
    "liga": ("24.5 Justify", r"x y x y x y fi\nfif fi"),
    "liga-cid": ("12 End", "fi fif x y"),
    "mark": ("20 Center", f"e{ACUTE}{CIRCUMFLEX}e e{DOT}{ACUTE} fi{ACUTE}"),
    "missing": ("20 Start", "a\u0436" * 1000),
    "nested-fan": ("20 Start", "a a"),
    "nested-long": ("20 Start", "a" * 256),
    "nested-self": ("20 Start", "a a"),
    "nested-self-position": ("20 Start", "a a"),
    "position": (
        "40 Justify",
        "aa bcb dddn fhgin jjjn kkkn lmln opon qrqn stutn vwxwn ABCBn Dn",
    ),
    "scripts": ("40 End", "!\u03b1!a! \u3042\u0e81 \u0561 \u0416 !"),
    "scripts-latin": ("15 Start", "a\u03b1 a"),
    "spaced": ("35 Start", "AV AV A AV"),
    "substitute": (
        "60 Justify",
        "abc fi j d gghgg mnn opor stu vzwxw ABCB DEFGF H IIJ",
    ),
}


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    found = {}
    for path, font in shape.files().items():
        name = pathlib.PurePath(path).stem
        options, text = TEXTS[name]
        found[f"shape-seeds/{name}.bin"] = f"{options}\n{text}\n".encode() + font
    return found
