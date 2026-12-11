"""Closing with `with`."""

import pathlib
import unittest
from collections.abc import Callable

import starlightpdf

BLANK = (
    pathlib.Path(__file__).resolve().parents[3]
    / "tests"
    / "corpus"
    / "render"
    / "output-blank.pdf"
)


def code_of(call: Callable[[], object]) -> str:
    """Return the code of the `PdfError` that `call` raises, or `none`."""
    try:
        call()
    except starlightpdf.PdfError as error:
        return error.code
    return "none"


class Close(unittest.TestCase):
    """Closing with `with`."""

    def test_with_closes_and_lets_errors_through(self) -> None:
        """`with` gives the document, closes it after the block, suppresses nothing."""
        document = starlightpdf.Document.open(
            starlightpdf.Source.from_bytes(bytes=BLANK.read_bytes())
        )
        raised = ValueError("in the block")
        pages: list[starlightpdf.Page] = []
        with self.assertRaises(ValueError) as caught, document as entered:
            self.assertIs(entered, document)
            pages.append(document.page(index=0))
            raise raised
        self.assertIs(caught.exception, raised)
        codes = [
            code_of(lambda: document.page_count),
            code_of(lambda: pages[0].rotation),
        ]
        expected = ["DocumentClosed", "DocumentClosed"]
        self.assertEqual(codes, expected)
