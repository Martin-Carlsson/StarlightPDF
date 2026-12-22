"""Iterating `Document.pages`."""

import pathlib
import unittest

import starlightpdf

# Three pages rotated 0, 90 and 180 degrees (ISO 32000-2:2020, 7.7.3.4).
INHERITED = (
    pathlib.Path(__file__).resolve().parents[3]
    / "tests"
    / "corpus"
    / "insert"
    / "inherited.pdf"
)


class Pages(unittest.TestCase):
    """Iterating `Document.pages`."""

    def test_pages_in_order(self) -> None:
        """Each page once, in order."""
        source = starlightpdf.Source.from_file(INHERITED)
        with starlightpdf.Document.open(source) as document:
            rotations = [page.rotation for page in document.pages]
        expected: list[int] = [0, 90, 180]
        self.assertEqual(rotations, expected)

    def test_pages_iterate_as_a_list(self) -> None:
        """A page inserted ahead is reached; once done, done."""
        source = starlightpdf.Source.from_file(INHERITED)
        with starlightpdf.Document.open(source) as document:
            pages = document.pages
            next(pages)
            document.insert_blank_page()
            rotations = [page.rotation for page in pages]
            document.insert_blank_page()
            self.assertIsNone(next(pages, None))
        expected: list[int] = [90, 180, 0]
        self.assertEqual(rotations, expected)
