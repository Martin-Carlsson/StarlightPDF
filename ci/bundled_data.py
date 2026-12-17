"""Writes core/data/ and core/THIRD-PARTY-NOTICES.txt from PDFium's Foxit fonts.

Usage: python3 ci/bundled_data.py FOXIT

FOXIT: PDFium chromium/8212 (commit 7febbd6a8148712538cee229965ec27e39a405ec),
core/fxge/fontdata/chromefontdata/Foxit*.cpp and the root LICENSE as PDFIUM_LICENSE.

PIN holds the sha256 of these files, concatenated in the order read.
"""

import hashlib
import pathlib
import re
import shutil
import sys

ROOT = pathlib.Path(__file__).resolve().parents[1]
DATA = ROOT / "core/data"
PIN = "cce6bb3cc8a5c13fc16833326357d3aa5d7b67dcb12378d34f0234f06cc7be38"
FACES = [
    f"Foxit{family}{style}"
    for family in ("Fixed", "Sans", "Serif")
    for style in ("", "Bold", "BoldItalic", "Italic")
] + ["FoxitSymbol", "FoxitDingbats"]
HEAD = (
    "Third-party data built into the starlightpdf crate's rendering feature: each"
    " source, its version, the license it is used under, its notices and that"
    " license's text."
)


def pinned(files: list[pathlib.Path]) -> list[bytes]:
    """Return the bytes of `files`, or exit unless they hash to PIN."""
    contents = [f.read_bytes() for f in files]
    digest = hashlib.sha256(b"".join(contents)).hexdigest()
    if digest != PIN:
        sys.exit(f"sha256 {digest}, not {PIN}")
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


def main() -> None:
    """Write the data and its notices."""
    match sys.argv:
        case [_, foxit_dir]:
            foxit = pathlib.Path(foxit_dir)
        case _:
            sys.exit(__doc__)
    *cpps, pdfium = pinned(
        [foxit / f"{f}.cpp" for f in FACES] + [foxit / "PDFIUM_LICENSE"]
    )

    if DATA.exists():
        shutil.rmtree(DATA)
    (DATA / "fonts").mkdir(parents=True)
    for name, cpp in zip(FACES, cpps, strict=True):
        (DATA / f"fonts/{name}.cff").write_bytes(face(cpp))

    # PDFium's LICENSE: the BSD-3-Clause text as // comments, then Apache-2.0's.
    bsd = pdfium.decode().split("\n\n\n", 1)[0]
    sections = [
        HEAD,
        "Foxit fonts, PDFium chromium/8212, in core/data/fonts: BSD-3-Clause\n"
        "Original code copyright 2014 Foxit Software Inc."
        " http://www.foxitsoftware.com\n\n"
        + "\n".join(s.removeprefix("//").removeprefix(" ") for s in bsd.splitlines()),
    ]
    (ROOT / "core/THIRD-PARTY-NOTICES.txt").write_text(
        f"\n\n{'=' * 72}\n".join(sections) + "\n", encoding="utf-8", newline="\n"
    )


if __name__ == "__main__":
    main()
