"""Enum values by name."""

import pathlib
import re
import unittest
from typing import Literal, cast

import starlightpdf

ROOT = pathlib.Path(__file__).resolve().parents[3]
BLANK = ROOT / "tests" / "corpus" / "render" / "output-blank.pdf"
STUB = ROOT / "bindings" / "python" / "starlightpdf" / "__init__.pyi"
# `names!(Kind { A, B })` or `names! { Kind { A, B } ... }` in the core.
CORE_NAMES = re.compile(r"names!\s*[({]\s*\w+\s*\{[^}]*\}")
# `_Kind: TypeAlias = Literal["A", "B"]` in the stub.
STUB_NAMES = re.compile(r"^_\w+: TypeAlias = Literal\[[^\]]*\]", re.MULTILINE)
# The core's name lists the binding takes or gives.
TYPED = {
    "Align",
    "Anchor",
    "AnnotationKind",
    "BlendMode",
    "BlockUnit",
    "Boundary",
    "Capability",
    "ChangeStatus",
    "Cipher",
    "ColorSpace",
    "Digest",
    "ErrorCode",
    "FieldKind",
    "FillRule",
    "FontKind",
    "ImageFormat",
    "Imposition",
    "LineEnding",
    "Optimization",
    "OutputFormat",
    "Permission",
    "RasterFormat",
    "RenderUsage",
    "Revocation",
    "SaveMode",
    "SignatureKind",
    "SplitBy",
    "Standard",
    "TextDirection",
}


class Names(unittest.TestCase):
    """Enum values by name."""

    def test_unknown_name_raises_value_error(self) -> None:
        """An unknown name, or a known one in the wrong case, raises `ValueError`."""
        source = starlightpdf.Source.from_bytes(bytes=BLANK.read_bytes())
        page = starlightpdf.Document.open(source).page(index=0)
        with self.assertRaises(ValueError):
            page.render(
                starlightpdf.Sink.in_memory(), format=cast("Literal['Png']", "Gif")
            )
        with self.assertRaises(ValueError):
            page.boundary(kind=cast("Literal['Crop']", "crop"))

    def test_stub_literals_list_each_core_name(self) -> None:
        """Each `Literal` alias of the stub lists its core `names!` list, in order."""
        core: dict[str, list[str]] = {}
        for path in sorted((ROOT / "core" / "src").rglob("*.rs")):
            for found in CORE_NAMES.finditer(path.read_text(encoding="utf-8")):
                opened = found.group(0).removeprefix("names!").lstrip()
                kind, _, body = opened[1:].partition("{")
                core[kind.strip()] = body.rstrip("}").replace(",", " ").split()
        stub: dict[str, list[str]] = {}
        for found in STUB_NAMES.finditer(STUB.read_text(encoding="utf-8")):
            kind, _, body = found.group(0).partition(": TypeAlias = Literal[")
            names = body.rstrip("]").replace(",", " ").replace('"', " ").split()
            stub[kind.removeprefix("_")] = names
        expected = {kind: core[kind] for kind in TYPED}
        self.assertEqual(stub, expected)
