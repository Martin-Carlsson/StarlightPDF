"""Layout tables of a font: GDEF, GPOS, GSUB and kern (OpenType 1.9.1).

Glyphs are numbers. A sequence is its glyphs in text order, or a set of them for each.
"""

import struct
from collections.abc import Mapping, Sequence

# Lookup flags.
RIGHT_TO_LEFT = 0x0001
IGNORE_BASES = 0x0002
IGNORE_LIGATURES = 0x0004
IGNORE_MARKS = 0x0008
FILTERING_SET = 0x0010
# Value formats.
X_PLACEMENT = 0x0001
Y_PLACEMENT = 0x0002
X_ADVANCE = 0x0004
X_ADVANCE_DEVICE = 0x0040
# The lookup types of an extension.
SUBSTITUTION_EXTENSION = 7
POSITIONING_EXTENSION = 9
NO_FEATURE = 0xFFFF

# A sequence index and the lookup applied there, each.
Records = Sequence[tuple[int, int]]
# Each feature of a language system and its lookups; one after ! is the required one.
Features = Mapping[str, Sequence[int]]
# Each script's language systems, the default one named "".
Scripts = Mapping[str, Mapping[str, Features]]


def table(*fields: int | bytes) -> bytes:
    """Return a table of 16-bit numbers and of tables after them, each an Offset16.

    An empty one is a null offset.
    """
    size = 2 * len(fields)
    head, body = b"", b""
    for field in fields:
        value = field
        if not isinstance(value, int):
            value = size + len(body) if value else 0
        head += (value % 0x10000).to_bytes(2)
        if not isinstance(field, int):
            body += field
    return head + body


def tag(name: str) -> tuple[int, int]:
    """Return a tag as two fields of `table`."""
    data = name.encode()
    return int.from_bytes(data[:2]), int.from_bytes(data[2:])


def coverage(glyphs: Sequence[int], *, ranged: bool = False) -> bytes:
    """Return a Coverage table of ascending `glyphs`, of format 1 or, `ranged`, 2."""
    if not ranged:
        return table(1, len(glyphs), *glyphs)
    # A range each: the first and last glyph, and the first's coverage index.
    ranges = [value for at, glyph in enumerate(glyphs) for value in (glyph, glyph, at)]
    return table(2, len(glyphs), *ranges)


def classes(given: Mapping[int, int], *, ranged: bool = False) -> bytes:
    """Return a ClassDef table of each glyph's class, of format 1 or, `ranged`, 2."""
    if ranged:
        ranges = [
            value
            for glyph, number in sorted(given.items())
            for value in (glyph, glyph, number)
        ]
        return table(2, len(given), *ranges)
    first, last = min(given), max(given)
    values = [given.get(glyph, 0) for glyph in range(first, last + 1)]
    return table(1, first, len(values), *values)


def lookup(
    kind: int, *subtables: bytes, flags: int = 0, marks: int | None = None
) -> bytes:
    """Return a lookup of type `kind`, filtering marks by GDEF's set `marks`."""
    filtering = () if marks is None else (marks,)
    flags |= 0 if marks is None else FILTERING_SET
    return table(kind, flags, len(subtables), *subtables, *filtering)


def extension(outer: int, kind: int, subtable: bytes) -> bytes:
    """Return a lookup of type `outer` that extends to `subtable` of type `kind`."""
    return lookup(outer, struct.pack(">2HI", 1, kind, 8) + subtable)


def layout(scripts: Scripts, lookups: Sequence[bytes]) -> bytes:
    """Return a GSUB or GPOS table, version 1.0."""
    # Sorted by tag.
    listed = sorted(
        (name.removeprefix("!"), script, language, name)
        for script, languages in scripts.items()
        for language, features in languages.items()
        for name in features
    )
    records: list[int | bytes] = []
    for name, script, language, key in listed:
        used = scripts[script][language][key]
        records += [*tag(name), table(0, len(used), *used)]

    def system(script: str, language: str) -> bytes:
        """Return a LangSys table."""
        own = [
            (at, key)
            for at, (_, of, within, key) in enumerate(listed)
            if (of, within) == (script, language)
        ]
        needed = [at for at, key in own if key.startswith("!")]
        others = [at for at, key in own if not key.startswith("!")]
        return table(0, *(needed or [NO_FEATURE]), len(others), *others)

    systems: list[int | bytes] = []
    for script, languages in sorted(scripts.items()):
        others: list[int | bytes] = []
        for language in sorted(filter(None, languages)):
            others += [*tag(language), system(script, language)]
        default = system(script, "") if "" in languages else b""
        systems += [*tag(script), table(default, len(others) // 3, *others)]
    return table(
        *(1, 0, table(len(scripts), *systems), table(len(listed), *records)),
        table(len(lookups), *lookups),
    )


def gdef(
    glyphs: Mapping[int, int],
    attached: Mapping[int, int] | None = None,
    sets: Sequence[Sequence[int]] = (),
) -> bytes:
    """Return a GDEF table, version 1.2, of glyph and mark attachment classes and sets.

    Glyph classes are 1 base, 2 ligature and 3 mark.
    """
    # MarkGlyphSets holds an Offset32 each.
    offsets, body = b"", b""
    for marks in sets:
        offsets += struct.pack(">I", 4 + 4 * len(sets) + len(body))
        body += coverage(marks)
    return table(
        *(1, 2, classes(glyphs, ranged=True), 0, 0),
        classes(attached) if attached else b"",
        struct.pack(">2H", 1, len(sets)) + offsets + body if sets else b"",
    )


def kern(pairs: Mapping[tuple[int, int], int], count: int | None = None) -> bytes:
    """Return a kern table, version 0, of a horizontal format 0 subtable of `pairs`.

    It says it has `count` pairs, those it has if None.
    """
    size = len(pairs) if count is None else count
    power = 1 << (size.bit_length() - 1)
    body = b"".join(
        struct.pack(">2Hh", *pair, value) for pair, value in sorted(pairs.items())
    )
    search = (6 * power, power.bit_length() - 1, 6 * (size - power))
    return struct.pack(">9H", 0, 1, 0, 14 + 6 * size, 1, size, *search) + body


def single(given: Mapping[int, int], *, ranged: bool = False) -> bytes:
    """Return a SingleSubst of format 2, or of 1 for one glyph."""
    if len(given) == 1:
        ((glyph, to),) = given.items()
        return table(1, coverage([glyph]), to - glyph)
    glyphs = sorted(given)
    values = [given[glyph] for glyph in glyphs]
    return table(2, coverage(glyphs, ranged=ranged), len(values), *values)


def several(glyph: int, *to: int) -> bytes:
    """Return a MultipleSubst or AlternateSubst of `glyph` by `to`."""
    return table(1, coverage([glyph]), 1, table(len(to), *to))


def ligature(*given: tuple[Sequence[int], int]) -> bytes:
    """Return a LigatureSubst of sequences of one first glyph, in order of choice."""
    ligatures = [table(to, len(glyphs), *glyphs[1:]) for glyphs, to in given]
    (first,) = {glyphs[0] for glyphs, _ in given}
    return table(1, coverage([first]), 1, table(len(ligatures), *ligatures))


def reverse(glyph: int, after: Sequence[int], to: int) -> bytes:
    """Return a ReverseChainSingleSubst of `glyph` before any glyph of `after`."""
    return table(1, coverage([glyph]), 0, 1, coverage(sorted(after)), 1, to)


def flat(records: Records) -> list[int]:
    """Return the fields of `records`."""
    return [value for record in records for value in record]


def context(sequence: Sequence[int], records: Records) -> bytes:
    """Return a SequenceContext of format 1."""
    first, *rest = sequence
    rule = table(len(sequence), len(records), *rest, *flat(records))
    return table(1, coverage([first]), 1, table(1, rule))


def class_context(sequence: Sequence[int], records: Records) -> bytes:
    """Return a SequenceContext of format 2, each glyph a class, from 1."""
    given = {glyph: number for number, glyph in enumerate(sequence, 1)}
    rest = range(2, len(sequence) + 1)
    rule = table(len(sequence), len(records), *rest, *flat(records))
    # No rules of class 0.
    covered = coverage(sequence[:1])
    return table(2, covered, classes(given), 2, b"", table(1, rule))


def cover_context(sequence: Sequence[int], records: Records) -> bytes:
    """Return a SequenceContext of format 3."""
    covered = [coverage([glyph]) for glyph in sequence]
    return table(3, len(sequence), len(records), *covered, *flat(records))


# A chained one's glyphs before, its input and the glyphs after.
Chain = tuple[Sequence[int], Sequence[int], Sequence[int]]


def chain(sequence: Chain, records: Records) -> bytes:
    """Return a ChainedSequenceContext of format 1."""
    before, (first, *rest), after = sequence
    rule = table(
        *(len(before), *reversed(before), len(rest) + 1, *rest),
        *(len(after), *after, len(records), *flat(records)),
    )
    return table(1, coverage([first]), 1, table(1, rule))


def class_chain(sequence: Chain, records: Records) -> bytes:
    """Return a ChainedSequenceContext of format 2, each glyph a class, from 1."""
    given = [
        {glyph: number for number, glyph in enumerate(part, 1)} for part in sequence
    ]
    before, inside, after = [list(part.values()) for part in given]
    rule = table(
        *(len(before), *reversed(before), len(inside), *inside[1:]),
        *(len(after), *after, len(records), *flat(records)),
    )
    defined = [classes(part, ranged=True) for part in given]
    # No rules of class 0.
    covered = coverage(sequence[1][:1])
    return table(2, covered, *defined, 2, b"", table(1, rule))


def cover_chain(sequence: Chain, records: Records) -> bytes:
    """Return a ChainedSequenceContext of format 3."""
    before, inside, after = sequence
    fields: list[int | bytes] = []
    for part in (before[::-1], inside, after):
        fields += [len(part), *(coverage([glyph]) for glyph in part)]
    return table(3, *fields, len(records), *flat(records))


def adjust(
    kind: int, values: Mapping[int, Sequence[int]], *, each: bool = False
) -> bytes:
    """Return a SinglePos of value format `kind`: each glyph's fields.

    Of format 2 where `each` has its own, else 1, all as the first.
    """
    glyphs = sorted(values)
    if each:
        fields = [field for glyph in glyphs for field in values[glyph]]
        return table(2, coverage(glyphs), kind, len(glyphs), *fields)
    return table(1, coverage(glyphs), kind, *values[glyphs[0]])


def pair(
    first: int,
    second: int,
    value: int,
    other: int | None = None,
    *,
    leftward: bool = False,
) -> bytes:
    """Return a PairPos of format 1: the x advance of `first`, `other` of `second`.

    `leftward`: the x placement of `first` too, as right-to-left text needs.
    """
    if leftward:
        placed = table(1, second, value, value)
        formats = (X_PLACEMENT | X_ADVANCE, 0)
        return table(1, coverage([first]), *formats, 1, placed)
    formats = (X_ADVANCE, 0 if other is None else X_ADVANCE)
    values = (value,) if other is None else (value, other)
    return table(1, coverage([first]), *formats, 1, table(1, second, *values))


def class_pair(
    firsts: Mapping[int, int],
    seconds: Mapping[int, int],
    values: Sequence[Sequence[int]],
) -> bytes:
    """Return a PairPos of format 2: the x advance by class of each glyph."""
    return table(
        *(2, coverage(sorted(firsts)), X_ADVANCE, 0),
        *(classes(firsts), classes(seconds), len(values), len(values[0])),
        *(value for row in values for value in row),
    )


def anchor(x: int, y: int, kind: int = 1) -> bytes:
    """Return an Anchor of format `kind`: 2 with contour point 1, 3 with no devices."""
    return table(kind, x, y, *{1: (), 2: (1,), 3: (0, 0)}[kind])


def cursive(glyph: int, entry: bytes, leaving: bytes) -> bytes:
    """Return a CursivePos of the entry and exit anchors of `glyph`."""
    return table(1, coverage([glyph]), 1, entry, leaving)


def attach(
    marks: Mapping[int, tuple[int, bytes]], to: Mapping[int, Sequence[bytes]]
) -> bytes:
    """Return a MarkBasePos or MarkMarkPos.

    `marks` gives each mark's class and anchor, `to` each other glyph's anchor for each
    class. A MarkLigPos of one class too, each anchor a `table` of its components'.
    """
    given: list[int | bytes] = []
    for _, (number, at) in sorted(marks.items()):
        given += [number, at]
    anchors = [at for _, own in sorted(to.items()) for at in own]
    return table(
        *(1, coverage(sorted(marks)), coverage(sorted(to))),
        1 + max(number for number, _ in marks.values()),
        *(table(len(marks), *given), table(len(to), *anchors)),
    )
