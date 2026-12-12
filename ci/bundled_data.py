"""Writes core/data/ and core/THIRD-PARTY-NOTICES.txt from three downloaded sources.

Usage: python3 ci/bundled_data.py FOXIT CMAPS AFM

- FOXIT: PDFium chromium/8212 (commit 7febbd6a8148712538cee229965ec27e39a405ec),
  core/fxge/fontdata/chromefontdata/Foxit*.cpp and the root LICENSE as PDFIUM_LICENSE.
- CMAPS: Adobe CMap resources, tag 20231115, the archive's top directory
  (https://github.com/adobe-type-tools/cmap-resources, archive sha256
  a88c3beee8d2f139b47f9d7e932ec198be24991dd46fcaef2961b4b5ea855ea2).
- AFM: Adobe Core 14 AFM files, Core14_AFMs.zip unpacked
  (https://download.macromedia.com/pub/developer/opentype/tech-notes/Core14_AFMs.zip,
  sha256 8c892c3c49553cfd2d2a27c4495b4bb12e2875115be7fd127ed3876df19d8654).

PINS holds the sha256 of each source's files, concatenated in the order read.
"""

import hashlib
import pathlib
import re
import shutil
import sys
import zlib

ROOT = pathlib.Path(__file__).resolve().parents[1]
DATA = ROOT / "core/data"
PINS = {
    "foxit": "cce6bb3cc8a5c13fc16833326357d3aa5d7b67dcb12378d34f0234f06cc7be38",
    "cmaps": "14dee7ea1dd65c2d8cd2bf61c230dfca54ae9b80de8b2dd634468904f9e15f6d",
    "afm": "f59bd9f999ba9554aa5f66494f7c4710970471382693c47891ac52c72fd9814f",
}
FACES = [
    f"Foxit{family}{style}"
    for family in ("Fixed", "Sans", "Serif")
    for style in ("", "Bold", "BoldItalic", "Italic")
] + ["FoxitSymbol", "FoxitDingbats"]
# ISO 32000-2:2020, Table 116, without Identity-H and Identity-V.
CMAPS = [
    *("GB-EUC-H", "GB-EUC-V", "GBpc-EUC-H", "GBpc-EUC-V", "GBK-EUC-H", "GBK-EUC-V"),
    *("GBKp-EUC-H", "GBKp-EUC-V", "GBK2K-H", "GBK2K-V", "UniGB-UCS2-H"),
    *("UniGB-UCS2-V", "UniGB-UTF16-H", "UniGB-UTF16-V"),
    *("B5pc-H", "B5pc-V", "HKscs-B5-H", "HKscs-B5-V", "ETen-B5-H", "ETen-B5-V"),
    *("ETenms-B5-H", "ETenms-B5-V", "CNS-EUC-H", "CNS-EUC-V", "UniCNS-UCS2-H"),
    *("UniCNS-UCS2-V", "UniCNS-UTF16-H", "UniCNS-UTF16-V"),
    *("83pv-RKSJ-H", "90ms-RKSJ-H", "90ms-RKSJ-V", "90msp-RKSJ-H", "90msp-RKSJ-V"),
    *("90pv-RKSJ-H", "Add-RKSJ-H", "Add-RKSJ-V", "EUC-H", "EUC-V", "Ext-RKSJ-H"),
    *("Ext-RKSJ-V", "H", "V", "UniJIS-UCS2-H", "UniJIS-UCS2-V", "UniJIS-UCS2-HW-H"),
    *("UniJIS-UCS2-HW-V", "UniJIS-UTF16-H", "UniJIS-UTF16-V"),
    *("KSC-EUC-H", "KSC-EUC-V", "KSCms-UHC-H", "KSCms-UHC-V", "KSCms-UHC-HW-H"),
    *("KSCms-UHC-HW-V", "KSCpc-EUC-H", "UniKS-UCS2-H", "UniKS-UCS2-V"),
    *("UniKS-UTF16-H", "UniKS-UTF16-V"),
]
AFMS = [
    f"{family}{style}"
    for family, styles in (
        ("Courier", ("", "-Bold", "-BoldOblique", "-Oblique")),
        ("Helvetica", ("", "-Bold", "-BoldOblique", "-Oblique")),
        ("Times", ("-Roman", "-Bold", "-BoldItalic", "-Italic")),
    )
    for style in styles
] + ["Symbol", "ZapfDingbats"]
# Fonts whose built-in encoding the widths file keeps.
CODED = {"Symbol", "ZapfDingbats"}
NOTE = (
    "Modified from Adobe's Core 14 AFM files: kept only, per font, its FontName and"
    " FontBBox, then per glyph its name, width and, for Symbol and ZapfDingbats, code."
    " Their notices:"
)
HEAD = (
    "Third-party data built into the starlightpdf crate's rendering feature: each"
    " source, its version, the license it is used under, its notices and that"
    " license's text."
)


def pinned(source: str, files: list[pathlib.Path]) -> list[bytes]:
    """Return the bytes of `files`, or exit unless they hash to `source`'s pin."""
    contents = [f.read_bytes() for f in files]
    digest = hashlib.sha256(b"".join(contents)).hexdigest()
    if digest != PINS[source]:
        sys.exit(f"{source}: sha256 {digest}, not {PINS[source]}")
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


def widths(afms: list[bytes], notices: list[str]) -> str:
    """Return the widths file: a note, then per font its FontBBox and glyphs."""
    out = [NOTE, *notices]
    for afm in afms:
        lines = afm.decode("ascii").splitlines()
        fields = dict(line.split(" ", 1) for line in lines if " " in line)
        name = fields["FontName"]
        out += ["", f"{name} {' '.join(fields['FontBBox'].split())}"]
        for line in lines:
            metric = re.fullmatch(r"C (-?\d+) ; WX (\d+) ; N (\S+) ; .*", line)
            if metric:
                code: str = metric[1]
                width: str = metric[2]
                glyph: str = metric[3]
                keep = name in CODED and code != "-1"
                out.append(f"{glyph} {width}" + (f" {code}" if keep else ""))
    return "\n".join(out) + "\n"


def main() -> None:
    """Write the data and its notices."""
    match sys.argv:
        case [_, foxit_dir, cmaps_dir, afm_dir]:
            foxit, cmaps, afm = map(pathlib.Path, (foxit_dir, cmaps_dir, afm_dir))
        case _:
            sys.exit(__doc__)
    *cpps, pdfium = pinned(
        "foxit", [foxit / f"{f}.cpp" for f in FACES] + [foxit / "PDFIUM_LICENSE"]
    )
    paths = {p.name: p for p in cmaps.glob("Adobe-*/CMap/*") if p.name in CMAPS}
    if set(paths) != set(CMAPS):
        sys.exit(f"CMaps missing: {sorted(set(CMAPS) - set(paths))}")
    *programs, adobe = pinned(
        "cmaps", [paths[n] for n in CMAPS] + [cmaps / "LICENSE.md"]
    )
    *afms, readme = pinned(
        "afm", [afm / f"{n}.afm" for n in AFMS] + [afm / "MustRead.html"]
    )
    for name, program in zip(CMAPS, programs, strict=True):
        for used in groups(rb"/(\S+)\s+usecmap", program):
            if used.decode() not in CMAPS:
                sys.exit(f"{name} uses {used.decode()}, not bundled")
    paragraph = re.search(rb"This file and the 14 .*?AFM files\.", readme)
    if paragraph is None:
        sys.exit("MustRead.html lacks the license paragraph")

    if DATA.exists():
        shutil.rmtree(DATA)
    (DATA / "fonts").mkdir(parents=True)
    (DATA / "cmaps").mkdir()
    for name, cpp in zip(FACES, cpps, strict=True):
        (DATA / f"fonts/{name}.cff").write_bytes(face(cpp))
    for name, program in zip(CMAPS, programs, strict=True):
        (DATA / f"cmaps/{name}").write_bytes(zlib.compress(program, 9))
    unique: dict[str, None] = dict.fromkeys(
        line.removeprefix("Notice ")
        for a in afms
        for line in a.decode("ascii").splitlines()
        if line.startswith("Notice ")
    )
    notices = list(unique)
    (DATA / "widths.txt").write_text(
        widths(afms, notices), encoding="ascii", newline="\n"
    )

    # PDFium's LICENSE: the BSD-3-Clause text as // comments, then Apache-2.0's.
    bsd = pdfium.decode().split("\n\n\n", 1)[0]
    sections = [
        HEAD,
        "Foxit fonts, PDFium chromium/8212, in core/data/fonts: BSD-3-Clause\n"
        "Original code copyright 2014 Foxit Software Inc."
        " http://www.foxitsoftware.com\n\n"
        + "\n".join(s.removeprefix("//").removeprefix(" ") for s in bsd.splitlines()),
        "Adobe CMap resources 20231115, in core/data/cmaps, each deflated:"
        " BSD-3-Clause\n\n" + adobe.decode().strip(),
        "Adobe Core 14 AFM files, modified into core/data/widths.txt: APAFML\n"
        + "\n".join(notices)
        + "\n\n"
        + paragraph[0].decode("latin-1"),
    ]
    (ROOT / "core/THIRD-PARTY-NOTICES.txt").write_text(
        f"\n\n{'=' * 72}\n".join(sections) + "\n", encoding="utf-8", newline="\n"
    )


if __name__ == "__main__":
    main()
