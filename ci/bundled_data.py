"""Writes part of core/data/ and its section of core/THIRD-PARTY-NOTICES.txt.

Usage: python3 ci/bundled_data.py fonts FOXIT
       python3 ci/bundled_data.py scripts SCRIPTS

FOXIT: PDFium chromium/8212 (commit 7febbd6a8148712538cee229965ec27e39a405ec),
core/fxge/fontdata/chromefontdata/Foxit*.cpp and the root LICENSE as PDFIUM_LICENSE.
SCRIPTS: src/unicode_tables/script.rs of regex-syntax 0.8.12, in cargo's registry: the
Unicode Character Database 16.0's Scripts.txt as ucd-generate wrote it.

The pins hold the sha256 of these files, concatenated in the order read.
"""

import hashlib
import pathlib
import re
import shutil
import sys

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
HEAD = (
    "Third-party data built into the starlightpdf crate's rendering feature: each"
    " source, its version, the license it is used under, its notices and that"
    " license's text."
)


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


def notice(source: str, text: str) -> None:
    """Write the notices' section of `source`, `text` after its name."""
    old = NOTICES.read_text(encoding="utf-8").removesuffix("\n").split(RULE)[1:]
    kept = [section for section in old if not section.startswith(source)]
    NOTICES.write_text(
        RULE.join([HEAD, *sorted([*kept, source + text])]) + "\n",
        encoding="utf-8",
        newline="\n",
    )


def fonts(foxit: pathlib.Path) -> None:
    """Write core/data/fonts and its notices."""
    *cpps, pdfium = pinned(
        [foxit / f"{f}.cpp" for f in FACES] + [foxit / "PDFIUM_LICENSE"], FONTS_PIN
    )
    faces = [face(cpp) for cpp in cpps]
    if (DATA / "fonts").exists():
        shutil.rmtree(DATA / "fonts")
    (DATA / "fonts").mkdir(parents=True)
    for name, font in zip(FACES, faces, strict=True):
        (DATA / f"fonts/{name}.cff").write_bytes(font)

    # PDFium's LICENSE: the BSD-3-Clause text as // comments, then Apache-2.0's.
    bsd = pdfium.decode().split("\n\n\n", 1)[0]
    notice(
        "Foxit fonts",
        ", PDFium chromium/8212, in core/data/fonts: BSD-3-Clause\n"
        "Original code copyright 2014 Foxit Software Inc."
        " http://www.foxitsoftware.com\n\n"
        + "\n".join(s.removeprefix("//").removeprefix(" ") for s in bsd.splitlines()),
    )


def ranges(script: str, table: str) -> list[tuple[int, int]]:
    """Return the first and last code points of the ranges of `script`."""
    array = rf"pub const {script.upper()}: &'static \[\(char, char\)\] =\s*&\[(.*?)\];"
    match = re.search(array, table, re.DOTALL)
    if match is None:
        sys.exit(f"no script {script}")
    body: str = match[1]
    # Each end is the character itself or \u{HEX}.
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


def scripts(source: pathlib.Path) -> None:
    """Write core/data/scripts.bin and its notices.

    It holds where each run of REFUSED's characters starts and where it has ended, in
    order, each code point in three big-endian bytes.
    """
    [table] = pinned([source], SCRIPTS_PIN)
    edges: list[int] = []
    for first, last in sorted(r for s in REFUSED for r in ranges(s, table.decode())):
        if edges and edges[-1] == first:
            edges.pop()
        else:
            edges.append(first)
        edges.append(last + 1)
    DATA.mkdir(parents=True, exist_ok=True)
    (DATA / "scripts.bin").write_bytes(b"".join(e.to_bytes(3, "big") for e in edges))
    license_text = (ROOT / "LICENSES/Unicode-3.0.txt").read_text(encoding="utf-8")
    notice(
        "Unicode Character Database",
        " 16.0, Scripts.txt, in core/data/scripts.bin: Unicode-3.0\n"
        + license_text.rstrip("\n"),
    )


def main() -> None:
    """Write the part named."""
    match sys.argv:
        case [_, "fonts", foxit]:
            fonts(pathlib.Path(foxit))
        case [_, "scripts", source]:
            scripts(pathlib.Path(source))
        case _:
            sys.exit(__doc__)


if __name__ == "__main__":
    main()
