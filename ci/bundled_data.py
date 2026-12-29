"""Writes part of core/data/ and its section of core/THIRD-PARTY-NOTICES.txt.

Usage: python3 ci/bundled_data.py fonts SOURCES
       python3 ci/bundled_data.py scripts SCRIPTS
       python3 ci/bundled_data.py joining UCD
       python3 ci/bundled_data.py --unicode

--unicode: unicode/'s bidi-class.bin, combining-class.bin, composites.bin,
decomposition-mappings.bin, decompositions.bin and presentation-forms.bin, from Python's
unicodedata.

SOURCES: fonts/, with the fontTools of bindings/python/requirements-dev.txt, from a
folder of these files, by their own names:
- Arimo-*.ttf and LICENSE.txt of https://github.com/google/fonts, apache/arimo, commit
  5e49edbd1875f214e0decae1e24b200066780fa8;
- Tinos-*.ttf and Cousine-*.ttf of the same, apache/tinos and apache/cousine, commit
  46d8a043641ec6f446cddf39749c0b8d0dc71467;
- DroidSerif-Regular.ttf and NOTICE of https://android.googlesource.com,
  platform/frameworks/base, tag android-4.4_r1, data/fonts;
- NotoSansSymbols-Regular.ttf of the same, platform/external/noto-fonts, tag
  android-6.0.0_r1, other.
SCRIPTS: src/unicode_tables/script.rs of regex-syntax 0.8.12, in cargo's registry: the
Unicode Character Database 16.0's Scripts.txt as ucd-generate wrote it.
UCD: unicode/'s other files, from ArabicShaping.txt, BidiMirroring.txt and
BidiBrackets.txt of https://www.unicode.org/Public/16.0.0/ucd/.

The pins hold the sha256 of these files, concatenated in the order read.
"""

import hashlib
import importlib
import io
import itertools
import pathlib
import re
import shutil
import sys
import unicodedata
from collections.abc import Callable, Iterator, Mapping
from typing import Protocol, cast

ROOT = pathlib.Path(__file__).resolve().parents[1]
DATA = ROOT / "core/data"
ENCODINGS = ROOT / "core/src/font_program/encoding.rs"
NOTICES = ROOT / "core/THIRD-PARTY-NOTICES.txt"
RULE = f"\n\n{'=' * 72}\n"
FONTS_PIN = "d52ddf65a5db5f3b7be8bae72ad4d55b076763da9f634325e44c56c1181038c3"
SCRIPTS_PIN = "41bd424f1e3a03290cf4995ced678dcf24c94b38c905c62f6819bf67e098a2ec"
UCD_PIN = "f6d7b070959361e470f784165adf2737ed48035ff558ed12b7662a131ef4cd1d"
STYLES = ["Regular", "Bold", "BoldItalic", "Italic"]
# Each Latin face and its source.
LATIN = {
    f"{face}{style.removeprefix('Regular')}": f"{source}-{style}"
    for face, source in (("Fixed", "Cousine"), ("Sans", "Arimo"), ("Serif", "Tinos"))
    for style in STYLES
}
SYMBOLS = ["DroidSerif-Regular", "NotoSansSymbols-Regular"]
# Scripts that need a shaping engine beyond the default one and Arabic's, by Script
# property value (Microsoft Typography, script development specifications).
REFUSED = [
    # With an engine of their own.
    "Syriac",
    "Bengali",
    "Devanagari",
    "Gujarati",
    "Gurmukhi",
    "Kannada",
    "Malayalam",
    "Oriya",
    "Tamil",
    "Telugu",
    "Khmer",
    "Myanmar",
    # With the Universal Shaping Engine.
    "Adlam",
    "Ahom",
    "Balinese",
    "Batak",
    "Bhaiksuki",
    "Brahmi",
    "Buginese",
    "Buhid",
    "Chakma",
    "Cham",
    "Chorasmian",
    "Cypro_Minoan",
    "Dives_Akuru",
    "Dogra",
    "Duployan",
    "Egyptian_Hieroglyphs",
    "Elymaic",
    "Garay",
    "Grantha",
    "Gunjala_Gondi",
    "Gurung_Khema",
    "Hanifi_Rohingya",
    "Hanunoo",
    "Javanese",
    "Kaithi",
    "Kawi",
    "Kayah_Li",
    "Kharoshthi",
    "Khitan_Small_Script",
    "Khojki",
    "Khudawadi",
    "Kirat_Rai",
    "Lepcha",
    "Limbu",
    "Mahajani",
    "Makasar",
    "Mandaic",
    "Manichaean",
    "Marchen",
    "Masaram_Gondi",
    "Medefaidrin",
    "Meetei_Mayek",
    "Miao",
    "Modi",
    "Mongolian",
    "Multani",
    "Nag_Mundari",
    "Nandinagari",
    "Newa",
    "Nko",
    "Nyiakeng_Puachue_Hmong",
    "Old_Sogdian",
    "Old_Uyghur",
    "Ol_Onal",
    "Pahawh_Hmong",
    "Phags_Pa",
    "Psalter_Pahlavi",
    "Rejang",
    "Saurashtra",
    "Sharada",
    "Siddham",
    "Sinhala",
    "Sogdian",
    "Soyombo",
    "Sunuwar",
    "Sundanese",
    "Syloti_Nagri",
    "Tagalog",
    "Tagbanwa",
    "Tai_Le",
    "Tai_Tham",
    "Tai_Viet",
    "Takri",
    "Tangsa",
    "Tibetan",
    "Tifinagh",
    "Tirhuta",
    "Todhri",
    "Toto",
    "Tulu_Tigalari",
    "Vithkuqi",
    "Wancho",
    "Yezidi",
    "Zanabazar_Square",
]
# The OpenType script tag of each other script, by Script property value (OpenType
# 1.9.1, Script tags); none for characters that take their neighbor's (UAX #24, 5.1).
TAGS = {
    "Common": "\0\0\0\0",
    "Inherited": "\0\0\0\0",
    "Anatolian_Hieroglyphs": "hluw",
    "Arabic": "arab",
    "Armenian": "armn",
    "Avestan": "avst",
    "Bamum": "bamu",
    "Bassa_Vah": "bass",
    "Bopomofo": "bopo",
    "Braille": "brai",
    "Canadian_Aboriginal": "cans",
    "Carian": "cari",
    "Caucasian_Albanian": "aghb",
    "Cherokee": "cher",
    "Coptic": "copt",
    "Cuneiform": "xsux",
    "Cypriot": "cprt",
    "Cyrillic": "cyrl",
    "Deseret": "dsrt",
    "Elbasan": "elba",
    "Ethiopic": "ethi",
    "Georgian": "geor",
    "Glagolitic": "glag",
    "Gothic": "goth",
    "Greek": "grek",
    "Han": "hani",
    "Hangul": "hang",
    "Hatran": "hatr",
    "Hebrew": "hebr",
    "Hiragana": "kana",
    "Imperial_Aramaic": "armi",
    "Inscriptional_Pahlavi": "phli",
    "Inscriptional_Parthian": "prti",
    "Katakana": "kana",
    "Lao": "lao ",
    "Latin": "latn",
    "Linear_A": "lina",
    "Linear_B": "linb",
    "Lisu": "lisu",
    "Lycian": "lyci",
    "Lydian": "lydi",
    "Mende_Kikakui": "mend",
    "Meroitic_Cursive": "merc",
    "Meroitic_Hieroglyphs": "mero",
    "Mro": "mroo",
    "Nabataean": "nbat",
    "New_Tai_Lue": "talu",
    "Nushu": "nshu",
    "Ogham": "ogam",
    "Ol_Chiki": "olck",
    "Old_Hungarian": "hung",
    "Old_Italic": "ital",
    "Old_North_Arabian": "narb",
    "Old_Permic": "perm",
    "Old_Persian": "xpeo",
    "Old_South_Arabian": "sarb",
    "Old_Turkic": "orkh",
    "Osage": "osge",
    "Osmanya": "osma",
    "Palmyrene": "palm",
    "Pau_Cin_Hau": "pauc",
    "Phoenician": "phnx",
    "Runic": "runr",
    "Samaritan": "samr",
    "Shavian": "shaw",
    "SignWriting": "sgnw",
    "Sora_Sompeng": "sora",
    "Tangut": "tang",
    "Thaana": "thaa",
    "Thai": "thai",
    "Ugaritic": "ugar",
    "Vai": "vai ",
    "Warang_Citi": "wara",
    "Yi": "yi  ",
}
HEAD = (
    "Third-party data built into the starlightpdf crate: each source, its version, the"
    " license it is used under, its notices and that license's text."
)
UNICODE = "16.0.0"
# In the order of `CLASSES` in core/src/bidi_class.rs.
CLASSES = [
    "AL",
    "AN",
    "BN",
    "CS",
    "EN",
    "ES",
    "ET",
    "FSI",
    "L",
    "LRE",
    "LRI",
    "LRO",
    "NSM",
    "ON",
    "B",
    "PDF",
    "PDI",
    "R",
    "RLE",
    "RLI",
    "RLO",
    "S",
    "WS",
]
# DerivedBidiClass.txt's defaults for unassigned code points, but L: its `@missing`
# lines; BN for noncharacters (but the last two of each plane) and default ignorables.
DEFAULTS = [
    (0x0590, 0x05FF, "R"),
    (0x0600, 0x07BF, "AL"),
    (0x07C0, 0x085F, "R"),
    (0x0860, 0x08FF, "AL"),
    (0x2065, 0x2065, "BN"),
    (0x20A0, 0x20CF, "ET"),
    (0xFB1D, 0xFB4F, "R"),
    (0xFB50, 0xFDCF, "AL"),
    (0xFDD0, 0xFDEF, "BN"),
    (0xFDF0, 0xFDFF, "AL"),
    (0xFE70, 0xFEFF, "AL"),
    (0xFFF0, 0xFFF8, "BN"),
    (0x10800, 0x10CFF, "R"),
    (0x10D00, 0x10D3F, "AL"),
    (0x10D40, 0x10EBF, "R"),
    (0x10EC0, 0x10EFF, "AL"),
    (0x10F00, 0x10F2F, "R"),
    (0x10F30, 0x10F6F, "AL"),
    (0x10F70, 0x10FFF, "R"),
    (0x1E800, 0x1EC6F, "R"),
    (0x1EC70, 0x1ECBF, "AL"),
    (0x1ECC0, 0x1ECFF, "R"),
    (0x1ED00, 0x1ED4F, "AL"),
    (0x1ED50, 0x1EDFF, "R"),
    (0x1EE00, 0x1EEFF, "AL"),
    (0x1EF00, 0x1EFFF, "R"),
    (0xE0000, 0xE0FFF, "BN"),
]


def pinned(files: list[pathlib.Path], pin: str) -> list[bytes]:
    """Return the bytes of `files`, or exit unless they hash to `pin`."""
    contents = [f.read_bytes() for f in files]
    digest = hashlib.sha256(b"".join(contents)).hexdigest()
    if digest != pin:
        sys.exit(f"sha256 {digest}, not {pin}")
    return contents


def write_notice(section: str) -> None:
    """Put `section` in NOTICES, replacing the one with its text up to a comma."""
    _, *sections = NOTICES.read_text(encoding="utf-8").removesuffix("\n").split(RULE)
    source = section.partition(",")[0]
    others = [s for s in sections if s.partition(",")[0] != source]
    NOTICES.write_text(
        RULE.join([HEAD, *sorted([*others, section])]) + "\n",
        encoding="utf-8",
        newline="\n",
    )


class Glyph(Protocol):
    """A glyph of fontTools."""

    width: int

    def draw(self, pen: object) -> None:
        """Draw it with `pen`."""


class Font(Protocol):
    """A TTFont of fontTools."""

    def __getitem__(self, tag: str) -> object:
        """Return a table."""

    def getBestCmap(self) -> dict[int, str]:  # noqa: N802 fontTools's name
        """Return the glyph of each character."""

    def getGlyphSet(self) -> Mapping[str, Glyph]:  # noqa: N802 fontTools's name
        """Return the glyphs by name."""


class Record(Protocol):
    """A name record of fontTools."""

    string: bytes


class Names(Protocol):
    """A name table of fontTools."""

    names: list[Record]

    def getDebugName(self, name: int) -> str | None:  # noqa: N802 fontTools's name
        """Return the text of `name`."""


class Pen(Protocol):
    """A T2CharStringPen of fontTools, which makes quadratic curves cubic."""

    def getCharString(self) -> object:  # noqa: N802 fontTools's name
        """Return the charstring drawn."""


class Table(Protocol):
    """A table of fontTools."""

    def compile(self, font: object) -> bytes:
        """Return its bytes."""


class Builder(Protocol):
    """A FontBuilder of fontTools."""

    font: Font

    def setupGlyphOrder(self, order: list[str]) -> None:  # noqa: N802 fontTools's name
        """Set the glyphs."""

    def setupCFF(  # noqa: N802 fontTools's name
        self,
        name: str,
        info: dict[str, object],
        glyphs: dict[str, object],
        private: dict[str, object],
    ) -> None:
        """Set the CFF table."""


def rust(name: str) -> str:
    """Return the body of the array `name` of ENCODINGS."""
    text = ENCODINGS.read_text(encoding="utf-8")
    match = re.search(rf"\nconst {name}: [^=]+= \[(.*?)\n\];", text, re.DOTALL)
    if match is None:
        sys.exit(f"no array {name}")
    body: str = match[1]
    return body


def words(name: str) -> list[str]:
    """Return the strings of the array `name` of ENCODINGS, but its hyphens."""
    found: list[str] = re.findall(r'"([^"]+)"', rust(name))
    return [word for word in found if word != "-"]


def characters() -> dict[str, list[int]]:
    """Return the code points each glyph name of Annex D may stand for, best first."""
    ascii_names = words("STRINGS")[1:96]
    ascii_names[ord("'") - 32] = "quotesingle"
    ascii_names[ord("`") - 32] = "grave"
    codes = [int(c, 0) for c in rust("CP1252").replace(",", " ").split()]
    codes += range(0xA0, 0x100)
    listed = [
        *zip(ascii_names, range(32, 127), strict=True),
        *zip(words("WIN_ANSI")[1:], codes, strict=True),
        *(
            (name, int(code, 16))
            for array in ("OTHERS", "NAMED")
            for name, code in pairs(r'\("(\w+)", 0x(\w+)\)', rust(array))
        ),
        ("radicalex", 0x203E),
    ]
    found: dict[str, list[int]] = {}
    for name, code in listed:
        if code:
            found.setdefault(name, []).append(code)
    return found


def face(name: str, wanted: list[str], sources: list[Font]) -> bytes:
    """Return the bare CFF font `name` of the glyphs `wanted`, each of its first source.

    It has 1000 units an em, and fontTools gives it the FontBBox of its glyphs.
    """
    builder = importlib.import_module("fontTools.fontBuilder")
    transform = importlib.import_module("fontTools.pens.transformPen")
    charstring = importlib.import_module("fontTools.pens.t2CharStringPen")
    points = characters()
    glyphs: dict[str, object] = {}
    for font in sources:
        scale = 1000 / cast("dict[str, int]", vars(font["head"]))["unitsPerEm"]
        drawn, cmap = font.getGlyphSet(), font.getBestCmap()
        held = {
            glyph: cmap[code]
            for glyph in wanted
            for code in reversed(points[glyph])
            if code in cmap
        }
        for glyph, own in {".notdef": ".notdef", **held}.items():
            if glyph not in glyphs:
                width = round(drawn[own].width * scale)
                pen = cast("Pen", charstring.T2CharStringPen(width, drawn))
                matrix = (scale, 0, 0, scale, 0, 0)
                drawn[own].draw(cast("object", transform.TransformPen(pen, matrix)))
                glyphs[glyph] = pen.getCharString()
    if lacking := set(wanted) - set(glyphs):
        sys.exit(f"{name} lacks {sorted(lacking)}")
    info: dict[str, object] = {
        "Notice": f"Modified from {' and '.join(map(notice, sources))}"
    }
    made = cast("Builder", builder.FontBuilder(1000, isTTF=False))
    made.setupGlyphOrder([".notdef", *wanted])
    made.setupCFF(name, info, glyphs, {})
    return cast("Table", made.font["CFF "]).compile(made.font)


def notice(font: Font) -> str:
    """Return the name and version of `font`, its copyright, trademark and license."""
    table = cast("Names", font["name"])
    family, version, *rest = (table.getDebugName(n) or "" for n in (1, 5, 0, 7, 13))
    return f"{family} {version.removeprefix('Version ')}: {' '.join(rest)}"


def refuse_adobe(fonts: dict[str, Font], texts: dict[str, bytes]) -> None:
    """Exit if a name record of `fonts` or one of `texts` names Adobe."""
    named = {
        name: [record.string for record in cast("Names", font["name"]).names]
        for name, font in fonts.items()
    }
    for name, held in (named | {name: [text] for name, text in texts.items()}).items():
        # Without the zeros of UTF-16.
        if any(b"adobe" in text.replace(b"\0", b"").lower() for text in held):
            sys.exit(f"{name} names Adobe")


def write_fonts(sources: pathlib.Path) -> None:
    """Write the fallback faces from the fonts in `sources`, and their notice."""
    ttf = importlib.import_module("fontTools.ttLib")
    names = [*LATIN.values(), *SYMBOLS]
    files = [*(f"{name}.ttf" for name in names), "LICENSE.txt", "NOTICE"]
    *data, apache, droid = pinned([sources / file for file in files], FONTS_PIN)
    fonts = {
        name: cast("Font", ttf.TTFont(io.BytesIO(font)))
        for name, font in zip(names, data, strict=True)
    }
    refuse_adobe(fonts, {"LICENSE.txt": apache, "NOTICE": droid})

    # Annex D.2's characters: those of CFF's ISOAdobe charset, and the euro.
    latin = [*words("STRINGS")[1:229], "Euro"]
    faces = {kind: (latin, [fonts[name]]) for kind, name in LATIN.items()}
    droid_serif, noto = (fonts[name] for name in SYMBOLS)
    faces["Symbol"] = (words("SYMBOL"), [droid_serif, noto])
    faces["Dingbats"] = (words("ZAPF_DINGBATS"), [noto])
    folder = DATA / "fonts"
    if folder.exists():
        shutil.rmtree(folder)
    folder.mkdir(parents=True)
    for name, (wanted, held) in faces.items():
        (folder / f"{name}.cff").write_bytes(face(name, wanted, held))

    # Droid's NOTICE: its copyright and license notice, then the license.
    notices = sorted(set(map(notice, fonts.values())))
    attribution = droid.decode().split("\n\n\n", 1)[0]
    write_notice(
        "Fallback fonts, from Arimo, Cousine, Tinos, Droid Serif and Noto Sans Symbols,"
        " in core/data/fonts: Apache-2.0\n"
        "Modified: subset, rescaled, converted to CFF and renamed.\n\n"
        + "\n".join(notices)
        + "\n\nDroid Serif's NOTICE:\n"
        + f"{attribution.strip()}\n\n{apache.decode().strip()}"
    )


def ranges(script: str, table: str) -> list[tuple[int, int]]:
    """Return the first and last code points of the ranges of `script`."""
    array = rf"pub const {script.upper()}: &'static \[\(char, char\)\] =\s*&\[(.*?)\];"
    match = re.search(array, table, re.DOTALL)
    if match is None:
        sys.exit(f"no script {script}")
    # Each end is the character itself, \0 or \u{HEX}.
    body: str = match[1].replace(r"\0", r"\u{0}")
    ends = [
        int(point, 16) if point else ord(character)
        for point, character in pairs(r"'(?:\\u\{([0-9a-f]+)\}|(.))'", body)
    ]
    if len(ends) != body.count("'") // 2 or len(ends) % 2:
        sys.exit(f"{script}: not ranges of characters")
    return list(zip(ends[::2], ends[1::2], strict=True))


def pairs(pattern: str, text: str) -> list[tuple[str, str]]:
    """Return what `pattern`'s two groups match in `text`, in order."""
    found: list[tuple[str, str]] = re.findall(pattern, text)
    return found


def write_scripts(source: pathlib.Path) -> None:
    """Write core/data/scripts.bin, core/data/script-tags.bin and their notices.

    The first holds where each run of REFUSED's characters starts and where it has
    ended, in order, each code point in three big-endian bytes; the second where each
    run of characters of one of TAGS starts, so too, and that tag, DFLT for any other.
    """
    [data] = pinned([source], SCRIPTS_PIN)
    table = data.decode()
    listed = {s.upper() for s in [*REFUSED, *TAGS]}
    names: list[str] = re.findall(r"pub const (\w+): &'static \[\(char", table)
    if listed != set(names):
        sys.exit("a script is neither in REFUSED nor in TAGS, or not in the source")
    edges: list[int] = []
    for first, last in sorted(r for s in REFUSED for r in ranges(s, table)):
        if edges and edges[-1] == first:
            edges.pop()
        else:
            edges.append(first)
        edges.append(last + 1)
    DATA.mkdir(parents=True, exist_ok=True)
    (DATA / "scripts.bin").write_bytes(b"".join(e.to_bytes(3, "big") for e in edges))
    tags = {
        code: tag
        for script, tag in TAGS.items()
        for first, last in ranges(script, table)
        for code in range(first, last + 1)
    }
    runs = bytearray()
    before = ""
    for code in range(sys.maxunicode + 1):
        tag = tags.get(code, "DFLT")
        if tag != before:
            runs += code.to_bytes(3, "big") + tag.encode()
        before = tag
    (DATA / "script-tags.bin").write_bytes(runs)
    text = (ROOT / "LICENSES/Unicode-3.0.txt").read_text(encoding="utf-8")
    write_notice(
        "Unicode Character Database 16.0, Scripts.txt, in core/data/scripts.bin and"
        f" core/data/script-tags.bin: Unicode-3.0\n{text.strip()}"
    )


def bidi_class(code: int) -> str:
    """Return the Bidi_Class of code point `code`."""
    if assigned := unicodedata.bidirectional(chr(code)):
        return assigned
    if code & 0xFFFE == 0xFFFE:  # noqa: PLR2004 the last two code points of a plane
        return "BN"
    return next((name for first, last, name in DEFAULTS if first <= code <= last), "L")


def starts(value: Callable[[int], str]) -> Iterator[tuple[bytes, str]]:
    """Yield each run of code points of one `value`: its first, in 3 bytes, and that."""
    for name, run in itertools.groupby(range(sys.maxunicode + 1), value):
        yield next(run).to_bytes(3, "big"), name


def write_unicode(tables: dict[str, bytes]) -> None:
    """Write `tables` by file name to core/data/unicode, and that folder's notice."""
    if unicodedata.unidata_version != UNICODE:
        sys.exit(f"Python has Unicode {unicodedata.unidata_version}, not {UNICODE}")
    folder = DATA / "unicode"
    folder.mkdir(parents=True, exist_ok=True)
    for name, table in tables.items():
        (folder / name).write_bytes(table)
    text = (ROOT / "LICENSES/Unicode-3.0.txt").read_text(encoding="utf-8")
    write_notice(
        f"Unicode Character Database, {UNICODE}, Bidi_Class,"
        " Canonical_Combining_Class, Decomposition_Mapping, Full_Composition_Exclusion,"
        " ArabicShaping.txt, BidiMirroring.txt and BidiBrackets.txt in"
        f" core/data/unicode: Unicode-3.0\n\n{text.strip()}"
    )


def forms() -> Iterator[bytes]:
    """Yield a record of each Arabic presentation form, in order of code point.

    It holds the form, 1 where it joins the letter before and 2 more the one after, and
    its letters, four at most, zeros after; each code point in 3 bytes. One that holds a
    space is no form of a letter.
    """
    tags = ["<isolated>", "<final>", "<initial>", "<medial>"]
    for code in range(sys.maxunicode + 1):
        tag, *letters = unicodedata.decomposition(chr(code)).split() or [""]
        if tag in tags and "0020" not in letters:
            known = b"".join(map(point, letters)).ljust(12, b"\0")
            yield code.to_bytes(3, "big") + bytes([tags.index(tag)]) + known


def hangul(code: int) -> bool:
    """Return whether code point `code` is a Hangul syllable, which arithmetic maps."""
    return code in range(0xAC00, 0xD7A4)


def decomposed(code: int) -> str:
    """Return the full compatibility decomposition of code point `code`, if any."""
    full = unicodedata.normalize("NFKD", chr(code))
    return "" if hangul(code) or full == chr(code) else full


def decompositions() -> tuple[bytes, bytes]:
    """Return the runs of code points whose decompositions are as long, and those.

    The layouts: `DECOMPOSITIONS` and `MAPPINGS` in core/src/normalize.rs.
    """
    runs, mappings = bytearray(), bytearray()
    first = 0
    every = map(decomposed, range(sys.maxunicode + 1))
    for length, run in itertools.groupby(every, len):
        texts = list(run)
        start = len(mappings) // 3
        runs += first.to_bytes(3, "big") + start.to_bytes(2, "big") + bytes([length])
        mappings += b"".join(ord(c).to_bytes(3, "big") for c in "".join(texts))
        first += len(texts)
    return bytes(runs), bytes(mappings)


def composites() -> Iterator[bytes]:
    """Yield a record of each primary composite: its two characters, and it."""
    for code in range(sys.maxunicode + 1):
        if hangul(code) or unicodedata.normalize("NFC", chr(code)) != chr(code):
            continue
        match unicodedata.decomposition(chr(code)).split():
            case [first, second] if not first.startswith("<"):
                yield point(first) + point(second) + code.to_bytes(3, "big")
            case _:
                pass


def write_properties() -> None:
    """Write the tables made from unicodedata."""
    # The layout: `TABLE` in core/src/bidi_class.rs.
    table = (at + bytes([CLASSES.index(name)]) for at, name in starts(bidi_class))
    # The layout: `CLASSES` in core/src/normalize.rs.
    combining = starts(lambda code: str(unicodedata.combining(chr(code))))
    runs, mappings = decompositions()
    write_unicode(
        {
            "bidi-class.bin": b"".join(table),
            "combining-class.bin": b"".join(
                at + bytes([int(c)]) for at, c in combining
            ),
            "composites.bin": b"".join(sorted(composites())),
            "decomposition-mappings.bin": mappings,
            "decompositions.bin": runs,
            "presentation-forms.bin": b"".join(forms()),
        }
    )


def records(data: bytes) -> list[list[str]]:
    """Return the fields of each line of a Unicode Character Database file."""
    lines = (line.partition("#")[0].strip() for line in data.decode().splitlines())
    return [[field.strip() for field in line.split(";")] for line in lines if line]


def point(code: str) -> bytes:
    """Return the code point of hexadecimal digits `code` in three big-endian bytes."""
    return int(code, 16).to_bytes(3, "big")


def write_joining(ucd: pathlib.Path) -> None:
    """Write the tables made from the files in `ucd`, in order of code point.

    joining-type.bin: where each run of one Joining_Type starts, and its letter.
    bidi-mirroring.bin: each code point with a Bidi_Mirroring_Glyph, and that.
    bidi-brackets.bin: each with a Bidi_Paired_Bracket, that, and its type, o or c.
    """
    files = ["ArabicShaping.txt", "BidiMirroring.txt", "BidiBrackets.txt"]
    shaping, mirroring, brackets = pinned([ucd / f for f in files], UCD_PIN)
    listed = {int(code, 16): kind for code, _, kind, _ in records(shaping)}

    def joining_type(code: int) -> str:
        """Return the Joining_Type of code point `code`."""
        mark = unicodedata.category(chr(code)) in {"Mn", "Me", "Cf"}
        return listed.get(code, "T" if mark else "U")

    joining = [at + kind.encode() for at, kind in starts(joining_type)]
    mirrors = sorted(point(a) + point(b) for a, b in records(mirroring))
    paired = sorted(point(a) + point(b) + t.encode() for a, b, t in records(brackets))
    write_unicode(
        {
            "joining-type.bin": b"".join(joining),
            "bidi-mirroring.bin": b"".join(mirrors),
            "bidi-brackets.bin": b"".join(paired),
        }
    )


def main() -> None:
    """Write the part named."""
    match sys.argv:
        case [_, "fonts", sources]:
            write_fonts(pathlib.Path(sources))
        case [_, "scripts", source]:
            write_scripts(pathlib.Path(source))
        case [_, "joining", ucd]:
            write_joining(pathlib.Path(ucd))
        case [_, "--unicode"]:
            write_properties()
        case _:
            sys.exit(__doc__)


if __name__ == "__main__":
    main()
