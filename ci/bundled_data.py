"""Writes part of core/data/ and its section of core/THIRD-PARTY-NOTICES.txt.

Usage: python3 ci/bundled_data.py fonts FOXIT
       python3 ci/bundled_data.py scripts SCRIPTS
       python3 ci/bundled_data.py --unicode

--unicode: unicode/, each code point's Bidi_Class, from Python's unicodedata.

FOXIT: fonts/, from PDFium
chromium/8212 (commit 7febbd6a8148712538cee229965ec27e39a405ec),
core/fxge/fontdata/chromefontdata/Foxit*.cpp and the root LICENSE as PDFIUM_LICENSE.
SCRIPTS: src/unicode_tables/script.rs of regex-syntax 0.8.12, in cargo's registry: the
Unicode Character Database 16.0's Scripts.txt as ucd-generate wrote it.

The pins hold the sha256 of these files, concatenated in the order read.
"""

import hashlib
import itertools
import pathlib
import re
import shutil
import sys
import unicodedata

ROOT = pathlib.Path(__file__).resolve().parents[1]
DATA = ROOT / "core/data"
NOTICES = ROOT / "core/THIRD-PARTY-NOTICES.txt"
RULE = f"\n\n{'=' * 72}\n"
FONTS_PIN = "cce6bb3cc8a5c13fc16833326357d3aa5d7b67dcb12378d34f0234f06cc7be38"
SCRIPTS_PIN = "41bd424f1e3a03290cf4995ced678dcf24c94b38c905c62f6819bf67e098a2ec"
FACES = [
    f"Foxit{family}{style}"
    for family in ("Fixed", "Sans", "Serif")
    for style in ("", "Bold", "BoldItalic", "Italic")
] + ["FoxitSymbol", "FoxitDingbats"]
# Scripts that need a shaping engine beyond the default one, by Script property value
# (Microsoft Typography, script development specifications).
REFUSED = [
    # With an engine of their own.
    "Arabic",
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
    "Third-party data built into the starlightpdf crate's rendering feature: each"
    " source, its version, the license it is used under, its notices and that"
    " license's text."
)
UNICODE = "16.0.0"
# In the order of `CLASSES` in core/src/render/bidi.rs.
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


def groups(pattern: bytes, data: bytes) -> list[bytes]:
    """Return what `pattern`'s one group matches in `data`, in order."""
    found: list[bytes] = re.findall(pattern, data)
    return found


def face(cpp: bytes) -> bytes:
    """Return the font bytes of a chromefontdata .cpp file."""
    array = rb"std::array<uint8_t, (\d+)> \w+ = \{\{(.*?)\}\};"
    match = re.search(array, cpp, re.DOTALL)
    if match is None:
        sys.exit("no font array")
    body: bytes = match[2]
    length: bytes = match[1]
    font = bytes(int(b, 16) for b in groups(rb"0x([0-9a-fA-F]+)", body))
    if len(font) != int(length) or not font.startswith(b"\x01\x00\x04"):
        sys.exit("not a bare CFF font of the declared length")
    return font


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


def write_fonts(foxit: pathlib.Path) -> None:
    """Write the Foxit fonts in `foxit` and their notice."""
    *cpps, pdfium = pinned(
        [foxit / f"{f}.cpp" for f in FACES] + [foxit / "PDFIUM_LICENSE"], FONTS_PIN
    )

    fonts = DATA / "fonts"
    if fonts.exists():
        shutil.rmtree(fonts)
    fonts.mkdir(parents=True)
    for name, cpp in zip(FACES, cpps, strict=True):
        (fonts / f"{name}.cff").write_bytes(face(cpp))

    # PDFium's LICENSE: the BSD-3-Clause text as // comments, then Apache-2.0's.
    bsd = pdfium.decode().split("\n\n\n", 1)[0]
    write_notice(
        "Foxit fonts, PDFium chromium/8212, in core/data/fonts: BSD-3-Clause\n"
        "Original code copyright 2014 Foxit Software Inc."
        " http://www.foxitsoftware.com\n\n"
        + "\n".join(s.removeprefix("//").removeprefix(" ") for s in bsd.splitlines())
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


def write_unicode() -> None:
    """Write the Bidi_Class table and its notice."""
    if unicodedata.unidata_version != UNICODE:
        sys.exit(f"Python has Unicode {unicodedata.unidata_version}, not {UNICODE}")
    # The layout: `TABLE` in core/src/render/bidi.rs.
    table = b"".join(
        next(run).to_bytes(3, "big") + bytes([CLASSES.index(name)])
        for name, run in itertools.groupby(range(sys.maxunicode + 1), bidi_class)
    )
    folder = DATA / "unicode"
    folder.mkdir(parents=True, exist_ok=True)
    (folder / "bidi-class.bin").write_bytes(table)
    text = (ROOT / "LICENSES/Unicode-3.0.txt").read_text(encoding="utf-8")
    write_notice(
        f"Unicode Character Database, {UNICODE}, Bidi_Class in core/data/unicode:"
        f" Unicode-3.0\n\n{text.strip()}"
    )


def main() -> None:
    """Write the part named."""
    match sys.argv:
        case [_, "fonts", foxit]:
            write_fonts(pathlib.Path(foxit))
        case [_, "scripts", source]:
            write_scripts(pathlib.Path(source))
        case [_, "--unicode"]:
            write_unicode()
        case _:
            sys.exit(__doc__)


if __name__ == "__main__":
    main()
