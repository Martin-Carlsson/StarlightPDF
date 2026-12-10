"""Enum values by name."""

import pathlib
import unittest

import starlightpdf

BLANK = (
    pathlib.Path(__file__).resolve().parents[3]
    / "tests"
    / "corpus"
    / "render"
    / "output-blank.pdf"
)


class Names(unittest.TestCase):
    """Enum values by name."""

    def test_unknown_name_raises_value_error(self) -> None:
        """An unknown name, or a known one in the wrong case, raises `ValueError`."""
        source = starlightpdf.Source.from_bytes(bytes=BLANK.read_bytes())
        page = starlightpdf.Document.open(source).page(index=0)
        with self.assertRaises(ValueError):
            page.render(starlightpdf.Sink.in_memory(), format="Gif")
        with self.assertRaises(ValueError):
            page.boundary(kind="crop")
