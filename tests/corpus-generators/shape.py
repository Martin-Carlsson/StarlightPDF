"""Corpus files of tests/corpus/shape, fonts whose layout tables shape text (`layout`).

A glyph is named by its character, or by several for one no character maps to. It is a
rectangle as `fonts` has them, 100 narrower than its advance and 700 high.
"""

from collections.abc import Mapping, Sequence
from dataclasses import dataclass

import layout
from fonts import Font, Tables, compact, file, truetype
from layout import (
    IGNORE_BASES,
    IGNORE_LIGATURES,
    IGNORE_MARKS,
    POSITIONING_EXTENSION,
    RIGHT_TO_LEFT,
    SUBSTITUTION_EXTENSION,
    X_ADVANCE,
    X_ADVANCE_DEVICE,
    X_PLACEMENT,
    Y_PLACEMENT,
    Features,
    Scripts,
    adjust,
    anchor,
    attach,
    chain,
    class_chain,
    class_context,
    class_pair,
    context,
    cover_chain,
    cover_context,
    cursive,
    extension,
    gdef,
    kern,
    ligature,
    lookup,
    pair,
    reverse,
    several,
    single,
    table,
)

ACUTE, CIRCUMFLEX, DOT = "\u0301", "\u0302", "\u0323"
# Of a subtable: past the end of its table.
PAST = 0x7FFF
# Substitutes, their advances 600, 700 and 800 where a letter's is 500.
ALTERNATES = {"alt": 600, "wide": 700, "big": 800}


@dataclass(frozen=True)
class Face:
    """A font's name and the advance of each glyph by its name."""

    name: str
    advances: Mapping[str, int]

    def __getitem__(self, name: str) -> int:
        """Return the number of the glyph `name`."""
        return 1 + list(self.advances).index(name)

    def of(self, names: Sequence[str]) -> list[int]:
        """Return the numbers of the glyphs `names`."""
        return [self[name] for name in names]

    def font(self) -> Font:
        """Return the font."""
        return Font(
            postscript=f"{self.name}-Regular",
            glyphs=[
                (
                    name if len(name) == 1 else "",
                    *((0, 0) if name == " " else (max(advance, 200) - 100, 700)),
                    advance,
                )
                for name, advance in self.advances.items()
            ],
        )

    def file(self, **tables: bytes) -> bytes:
        """Return its file with `tables`."""
        own: Tables = {tag.ljust(4).encode(): data for tag, data in tables.items()}
        return file(truetype(self.font()) | own)


def letters(names: str, advance: int = 500) -> dict[str, int]:
    """Return `advance` for each of `names`."""
    return dict.fromkeys(names, advance)


def latin(**features: Sequence[int]) -> Scripts:
    """Return the default language system of Latin, of `features`."""
    return {"latn": {"": features}}


def kerning() -> dict[str, bytes]:
    """Return fonts of A, V and a space that kern A V."""
    name, advances = "SLKern", {" ": 250, "A": 600, "V": 500}
    face = Face(name, advances)
    both = Face("SLKernBoth", advances)
    old = Face("SLKernTable", advances)
    av = (face["A"], face["V"])
    gpos = layout.layout(latin(kern=[0]), [lookup(2, pair(*av, -100))])
    return {
        "kern.ttf": face.file(GPOS=gpos),
        "kern-table.ttf": old.file(kern=kern({av: -100})),
        "kern-both.ttf": both.file(GPOS=gpos, kern=kern({av: -300})),
    }


def joining() -> dict[str, bytes]:
    """Return fonts that join f i, and x, a space and y."""
    advances = {" ": 250, "f": 300, "i": 200, "x": 500, "y": 500, "fi": 450, "x y": 700}
    face = Face("SLLiga", advances)
    compacted = Face("SLLigaCid", advances)
    gsub = layout.layout(
        latin(liga=[0, 1]),
        [
            lookup(4, ligature((face.of("fi"), face["fi"]))),
            lookup(4, ligature((face.of("x y"), face["x y"]))),
        ],
    )
    cids = range(10, 10 + 10 * len(advances), 10)
    return {
        "liga.ttf": face.file(GSUB=gsub),
        "liga-cid.otf": file(compact(compacted.font(), cids) | {b"GSUB": gsub}),
    }


def marking() -> bytes:
    """Return a font that places marks on e, on f i joined and on marks."""
    marks = ACUTE + CIRCUMFLEX + DOT
    face = Face(
        "SLMark", letters("e") | {"f": 300, "i": 200, "fi": 450} | letters(marks, 0)
    )
    acute, circumflex, dot = face.of(marks)
    above, below = anchor(40, 500), anchor(50, 680, 3)
    to_base = attach(
        {acute: (0, above), circumflex: (0, above), dot: (1, below)},
        {face["e"]: (anchor(260, 720), anchor(230, -20, 2))},
    )
    components = table(2, anchor(100, 700), anchor(400, 700))
    to_ligature = attach({acute: (0, above)}, {face["fi"]: [components]})
    to_mark = attach({circumflex: (0, above)}, {acute: [anchor(60, 760)]})
    return face.file(
        GDEF=gdef(
            dict.fromkeys(face.of("efi"), 1)
            | {face["fi"]: 2}
            | dict.fromkeys([acute, circumflex, dot], 3)
        ),
        GSUB=layout.layout(
            latin(liga=[0]), [lookup(4, ligature((face.of("fi"), face["fi"])))]
        ),
        GPOS=layout.layout(
            latin(mark=[0, 1], mkmk=[2]),
            [lookup(4, to_base), lookup(5, to_ligature), lookup(6, to_mark)],
        ),
    )


def featured() -> bytes:
    """Return a font of a letter for each feature, and of lookups in an order."""
    face = Face("SLFeatures", ALTERNATES | letters("abcdeghnopstjklm"))
    alt, wide, big = face.of(list(ALTERNATES))

    def of(letter: str, to: int) -> bytes:
        """Return a lookup that substitutes `letter`."""
        return lookup(1, single({face[letter]: to}))

    substituted: Features = {
        "calt": [5, 7, 10],
        "ccmp": [0, 8, 9],
        "clig": [4, 11],
        "dlig": [6],
        "liga": [3, 11],
        "locl": [1],
        "rlig": [2],
        "!rlig": [12],
    }
    # An x advance of 100 more.
    placed = [lookup(1, adjust(X_ADVANCE, {face[each]: [100]})) for each in "jklm"]
    return face.file(
        GSUB=layout.layout(
            {"latn": {"": substituted, "TRK ": {"liga": [13]}}},
            [
                *(of(letter, alt) for letter in "abcdegh"),
                *(of("n", alt), of("n", wide)),
                *(of("o", alt), of("o", wide)),
                lookup(1, single({face["p"]: wide, wide: big})),
                *(of("s", alt), of("t", alt)),
            ],
        ),
        GPOS=layout.layout(latin(kern=[0], mark=[1], mkmk=[2], cpsp=[3]), placed),
    )


def scripted() -> dict[str, bytes]:
    """Return fonts whose lookups differ by script."""
    letter = "!a\u03b1\u0416\u0561\u3042\u0e81"
    advances = ALTERNATES | {"kana": 900, "lao": 1000} | letters(letter)
    face = Face("SLScript", advances)
    alone = Face("SLLatin", advances)

    def of(names: str, to: str) -> bytes:
        """Return a lookup that substitutes each of `names`."""
        return lookup(1, single(dict.fromkeys(face.of(names), face[to])))

    lookups = [
        of(letter, "alt"),
        of("!a\u03b1", "wide"),
        of("!a\u03b1", "big"),
        of("\u3042", "kana"),
        of("\u0e81", "lao"),
        of("\u0416", "wide"),
    ]
    scripts: Scripts = {
        "DFLT": {"": {"liga": [0]}},
        # No default language system.
        "cyrl": {"SRB ": {"liga": [5]}},
        "grek": {"": {"liga": [2]}},
        "kana": {"": {"liga": [3]}},
        "lao ": {"": {"liga": [4]}},
        "latn": {"": {"liga": [1]}},
    }
    return {
        "scripts.ttf": face.file(GSUB=layout.layout(scripts, lookups)),
        "scripts-latin.ttf": alone.file(
            GSUB=layout.layout({"latn": scripts["latn"]}, lookups)
        ),
    }


def substituting() -> bytes:
    """Return a font of GSUB's lookup types and formats, each for letters of its own."""
    names = "abcdfghijklmnopqrstuvwxyzABCDEFGHIJ"
    joined = {"fi": 900, "ggh": 1000, "gg": 1100}
    face = Face("SLSubstitute", ALTERNATES | joined | letters(names))
    of = face.of
    alt, wide = of(["alt", "wide"])
    # Only contexts apply the first two.
    lookups = [
        lookup(1, single(dict.fromkeys(of("npswBF"), alt))),
        lookup(1, single({face["u"]: wide})),
        lookup(1, single({face["a"]: alt})),
        lookup(1, single({face["b"]: alt, face["c"]: wide}, ranged=True)),
        lookup(4, ligature((of("fi"), face["fi"]))),
        lookup(2, several(face["fi"], alt, wide)),
        lookup(2, several(face["j"], alt, wide)),
        lookup(3, several(face["d"], alt, wide)),
        lookup(4, ligature((of("ggh"), face["ggh"]), (of("gg"), face["gg"]))),
        lookup(5, context(of("mn"), [(1, 0)])),
        lookup(5, class_context(of("op"), [(1, 0)])),
        lookup(5, cover_context(of("stu"), [(0, 0), (2, 1)])),
        lookup(6, chain((of("vz"), of("w"), of("x")), [(0, 0)])),
        lookup(6, class_chain((of("A"), of("B"), of("C")), [(0, 0)])),
        lookup(6, cover_chain((of("DE"), of("F"), of("G")), [(0, 0)])),
        extension(SUBSTITUTION_EXTENSION, 1, single({face["H"]: alt})),
        lookup(8, reverse(face["I"], [face["J"], alt], alt)),
    ]
    return face.file(GSUB=layout.layout(latin(liga=range(2, len(lookups))), lookups))


def positioning() -> bytes:
    """Return a font of GPOS's lookup types but marks', each for letters of its own."""
    face = Face("SLPosition", letters("abcdefghijklmnopqrstuvwxABCD"))
    of = face.of
    shifted = X_PLACEMENT | Y_PLACEMENT | X_ADVANCE
    entry, leaving = anchor(50, 0), anchor(450, 100)
    # Only contexts apply the first, an x advance of 100 more.
    lookups = [
        lookup(1, adjust(X_ADVANCE, {glyph: [100] for glyph in of("loqtwB")})),
        lookup(1, adjust(shifted, {face["a"]: [50, 100, 200]})),
        lookup(
            1,
            adjust(
                X_ADVANCE | X_ADVANCE_DEVICE,
                {face["b"]: [100, 0], face["c"]: [-100, 0]},
                each=True,
            ),
        ),
        lookup(2, pair(face["d"], face["d"], -100, -50)),
        lookup(
            2,
            class_pair(
                {face["f"]: 0, face["g"]: 1},
                {face["h"]: 1, face["i"]: 2},
                [[0, -100, 0], [0, 0, 100]],
            ),
        ),
        lookup(3, cursive(face["j"], entry, leaving)),
        lookup(3, cursive(face["k"], entry, leaving), flags=RIGHT_TO_LEFT),
        lookup(7, context(of("lm"), [(0, 0)])),
        lookup(7, class_context(of("op"), [(0, 0)])),
        lookup(7, cover_context(of("qr"), [(0, 0)])),
        lookup(8, chain((of("s"), of("t"), of("u")), [(0, 0)])),
        lookup(8, class_chain((of("v"), of("w"), of("x")), [(0, 0)])),
        lookup(8, cover_chain((of("A"), of("B"), of("C")), [(0, 0)])),
        extension(POSITIONING_EXTENSION, 1, adjust(X_ADVANCE, {face["D"]: [100]})),
    ]
    return face.file(GPOS=layout.layout(latin(kern=range(1, len(lookups))), lookups))


def flagged() -> bytes:
    """Return a font of lookups that skip glyphs by lookup flag and GDEF."""
    marks = ACUTE + DOT
    face = Face(
        "SLFlags",
        ALTERNATES
        | letters("bACDEFGHIJKLMNOV")
        # A ligature a character maps to.
        | letters("\ufb01")
        | letters(marks, 0),
    )
    acute, dot = face.of(marks)

    def pairs(names: str, flags: int = 0, marks: int | None = None) -> bytes:
        """Return a lookup that kerns `names` by -100."""
        first, second = face.of(names)
        return lookup(2, pair(first, second, -100), flags=flags, marks=marks)

    return face.file(
        GDEF=gdef(
            {face["b"]: 1, face["\ufb01"]: 2, acute: 3, dot: 3},
            {acute: 1, dot: 2},
            [[dot], [acute]],
        ),
        GSUB=layout.layout(
            latin(liga=[0, 1, 2]),
            [
                lookup(
                    1,
                    single(dict.fromkeys(face.of("bK"), face["alt"])),
                    flags=IGNORE_BASES,
                ),
                lookup(4, ligature((face.of("LM"), face["wide"])), flags=IGNORE_MARKS),
                lookup(5, context(face.of("NO"), [(1, 3)]), flags=IGNORE_MARKS),
                # Only the one above applies it.
                lookup(1, single({face["O"]: face["alt"]})),
            ],
        ),
        GPOS=layout.layout(
            latin(kern=range(5)),
            [
                pairs("AV", IGNORE_BASES),
                pairs("CD", IGNORE_LIGATURES),
                pairs("EF", IGNORE_MARKS),
                # The marks of attachment class 1 stay.
                pairs("GH", 0x0100),
                pairs("IJ", marks=1),
            ],
        ),
    )


def damaged() -> dict[str, bytes]:
    """Return fonts of a damaged table or lookup beside sound ones."""
    advances = ALTERNATES | {"f": 300, "i": 200, "fi": 450, "A": 600}
    face = Face("SLDamaged", advances | letters("VEFx") | letters(ACUTE, 0))
    joined = ligature((face.of("fi"), face["fi"]))
    joins = lookup(4, joined)
    swaps = lookup(1, single({face["x"]: face["alt"]}))
    kerns = lookup(2, pair(face["A"], face["V"], -100))
    skips = lookup(2, pair(face["E"], face["F"], -100), flags=IGNORE_MARKS)

    def substitution(*lookups: bytes) -> bytes:
        """Return a GSUB of `lookups`."""
        return layout.layout(latin(liga=range(len(lookups))), lookups)

    def position(*lookups: bytes) -> bytes:
        """Return a GPOS of `lookups`."""
        return layout.layout(latin(kern=range(len(lookups))), lookups)

    # Its lists start past the table.
    past = table(1, 0, PAST, PAST, PAST)
    gsub, gpos = substitution(joins, swaps), position(kerns, skips)
    classed = gdef({face[ACUTE]: 3})
    return {
        "damaged-gdef.ttf": face.file(GDEF=table(1, 0, PAST, 0, 0, 0), GPOS=gpos),
        "damaged-gpos.ttf": face.file(GDEF=classed, GPOS=past, GSUB=gsub),
        "damaged-gsub.ttf": face.file(GDEF=classed, GPOS=gpos, GSUB=past),
        # Of a glyph the font lacks.
        "damaged-glyph.ttf": face.file(
            GSUB=substitution(lookup(4, ligature((face.of("fi"), 0xFFF0))), swaps)
        ),
        # One subtable is sound.
        "damaged-half.ttf": face.file(
            GSUB=substitution(table(4, 0, 2, joined, PAST), swaps)
        ),
        # More pairs than it has.
        "damaged-kern.ttf": face.file(kern=kern({(face["A"], face["V"]): -100}, 999)),
        "damaged-lookup.ttf": face.file(
            GDEF=classed,
            GPOS=position(table(2, 0, 1, PAST), skips),
            GSUB=substitution(table(4, 0, 1, PAST), swaps),
        ),
        "damaged-outline.ttf": outlined(),
    }


def cut(face: Face, itself: str = "", **tables: bytes) -> bytes:
    """Return the file of `face` with `tables`, its last glyph's outline ending early.

    The glyph `itself` is made of itself.
    """
    own = truetype(face.font())
    glyf, loca = own[b"glyf"][:-8], own[b"loca"]
    if itself:
        start = int.from_bytes(loca[4 * face[itself] :][:4])
        # Of no contours but one component, ARGS_ARE_XY_VALUES.
        composite = table(-1, 0, 0, 400, 700, 2, face[itself], 0)
        glyf = glyf[:start] + composite + glyf[start + len(composite) :]
    return face.file(glyf=glyf, loca=loca[:-4] + len(glyf).to_bytes(4), **tables)


def outlined() -> bytes:
    """Return a font of lookups that give a glyph cut short, for x a sound one.

    For y they give one made of itself.
    """
    advances = {"f": 300, "i": 200, "itself": 500, "fi": 450}
    face = Face("SLOutline", ALTERNATES | letters("abxy") | advances)
    damage = face["fi"]
    lookups = [
        lookup(4, ligature((face.of("fi"), damage))),
        lookup(1, single({face["a"]: damage})),
        lookup(2, several(face["b"], damage)),
        lookup(1, single({face["x"]: face["alt"], face["y"]: face["itself"]})),
    ]
    gsub = layout.layout(latin(liga=range(len(lookups))), lookups)
    return cut(face, "itself", GSUB=gsub)


def wrapping() -> dict[str, bytes]:
    """Return fonts that kern letters with the space after them."""
    spaced = Face("SLSpaced", {" ": 250, "A": 600, "V": 500})
    after = pair(spaced["V"], spaced[" "], 1000)
    # Of two scripts, one without lookups.
    apart = Face("SLApart", {" ": 20, "x": 20000, "\u0436": 0})
    back = pair(apart["x"], apart[" "], -20000)
    return {
        "spaced.ttf": spaced.file(
            GPOS=layout.layout(latin(kern=[0]), [lookup(2, after)])
        ),
        "apart.ttf": apart.file(GPOS=layout.layout(latin(kern=[0]), [lookup(2, back)])),
    }


def nested() -> dict[str, bytes]:
    """Return fonts of lookups for a that nest past the work limit."""
    face = Face("SLNested", ALTERNATES | letters("a"))
    a = [face["a"]]
    # Five deep, each applying the next 200 times: 200^5 in all.
    fan = [
        *(lookup(5, cover_context(a, [(0, at)] * 200)) for at in range(1, 6)),
        lookup(1, single({face["a"]: face["a"]})),
    ]
    itself = cover_context(a, [(0, 0)])
    # The most characters a glyph shows, then substituted 2,000 x 2,000 times.
    joined = [face["alt"]]
    long = [
        lookup(4, ligature((a * 256, face["alt"]))),
        lookup(5, cover_context(joined, [(0, 2)] * 2000)),
        lookup(5, cover_context(joined, [(0, 3)] * 2000)),
        lookup(1, single({face["alt"]: face["alt"]})),
    ]
    return {
        "nested-fan.ttf": face.file(GSUB=layout.layout(latin(calt=[0]), fan)),
        "nested-self.ttf": face.file(
            GSUB=layout.layout(latin(calt=[0]), [lookup(5, itself)])
        ),
        "nested-self-position.ttf": face.file(
            GPOS=layout.layout(latin(kern=[0]), [lookup(7, itself)])
        ),
        "nested-long.ttf": face.file(GSUB=layout.layout(latin(liga=[0, 1]), long)),
    }


def bidirectional() -> bytes:
    """Return a font of letters, digits and marks, each of an advance of its own."""
    advances = {
        " ": 250,
        "!": 150,
        "(": 600,
        ")": 700,
        "1": 350,
        "2": 450,
        "3": 550,
        "a": 300,
        "b": 400,
        "c": 500,
        "\u05d5": 200,
        "\u05dc": 900,
        "\u05dd": 1000,
        "\u05e9": 800,
        # Of Samaritan.
        "\u0800": 500,
        # Of class AN.
        "\u0661": 650,
        "\u0662": 750,
        # Of Thaana.
        "\u0780": 1100,
        "\u0781": 1200,
    }
    return Face("SLBidi", advances).file()


def arabic() -> bytes:
    """Return a font of an advance for each form of beh, alef and lam.

    Of letters of its own for each other feature.
    """
    alef, beh, dal, hamza, lam = "\u0627\u0628\u062f\u0621\u0644"
    reh, waw, zain = "\u0631\u0648\u0632"
    fatha, shadda = "\u064e\u0651"
    forms = {
        "fina": {alef: 400, beh: 900, lam: 650},
        "init": {beh: 700, lam: 450},
        "isol": {alef: 350, beh: 600, lam: 1200},
        "medi": {beh: 800, lam: 550},
    }
    face = Face(
        "SLArabic",
        {
            " ": 250,
            alef: 300,
            beh: 500,
            lam: 1100,
            hamza: 150,
            dal: 650,
            reh: 500,
            waw: 450,
            zain: 500,
            **{
                f"{letter}.{form}": advance
                for form, given in forms.items()
                for letter, advance in given.items()
            },
            "lam alef": 1000,
            "dal dal": 950,
            "waw.calt": 550,
            **letters(fatha + shadda, 0),
            # ZERO WIDTH NON-JOINER and ZERO WIDTH JOINER.
            **letters("\u200c\u200d", 0),
        },
    )
    lam_alef = (face.of([f"{lam}.init", f"{alef}.fina"]), face["lam alef"])
    substitutions = [
        # Before the forms it joins.
        lookup(4, ligature(lam_alef)),
        *(
            lookup(1, single({face[of]: face[f"{of}.{form}"] for of in given}))
            for form, given in forms.items()
        ),
        lookup(1, single({face[waw]: face["waw.calt"]})),
        lookup(4, ligature((face.of([dal, dal]), face["dal dal"]))),
    ]
    entry, leaving = anchor(450, 0), anchor(50, 100)
    over, own = anchor(300, 700), (0, anchor(100, 500))
    marks = face.of([fatha, shadda])
    to_mark = attach({face[fatha]: own}, {face[shadda]: [anchor(250, 700)]})
    positions = [
        lookup(3, cursive(face[reh], entry, leaving)),
        lookup(3, cursive(face[zain], entry, leaving), flags=RIGHT_TO_LEFT),
        lookup(2, pair(face[f"{alef}.isol"], face[hamza], -100, leftward=True)),
        lookup(4, attach(dict.fromkeys(marks, own), {face[f"{beh}.isol"]: [over]})),
        lookup(6, to_mark),
    ]
    used = {
        "rlig": [0],
        "calt": [5],
        "liga": [6],
        **{form: [at] for at, form in enumerate(forms, 1)},
    }
    placed = {"curs": [0, 1], "kern": [2], "mark": [3], "mkmk": [4]}
    return face.file(
        GDEF=gdef({face[f"{beh}.isol"]: 1} | dict.fromkeys(marks, 3)),
        GSUB=layout.layout({"arab": {"": used}}, substitutions),
        GPOS=layout.layout({"arab": {"": placed}}, positions),
    )


def missing() -> bytes:
    """Return a font of a feature that lists 65,535 lookups, none of which it has."""
    face = Face("SLMissing", letters("a\u0436"))
    scripts: Scripts = {"DFLT": {"": {"liga": range(0xFFFF)}}}
    return face.file(GSUB=layout.layout(scripts, []))


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    found = {
        **kerning(),
        **joining(),
        "mark.ttf": marking(),
        "features.ttf": featured(),
        **scripted(),
        "substitute.ttf": substituting(),
        "position.ttf": positioning(),
        "flags.ttf": flagged(),
        "cut.ttf": cut(Face("SLCut", letters("AB"))),
        **damaged(),
        **nested(),
        **wrapping(),
        "missing.ttf": missing(),
        "bidi.ttf": bidirectional(),
        "arabic.ttf": arabic(),
    }
    return {f"shape/{at}": data for at, data in found.items()}
