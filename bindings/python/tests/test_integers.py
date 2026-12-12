"""Integer arguments the core's types cannot hold."""

import pathlib
import unittest
from collections.abc import Callable
from typing import cast

import starlightpdf

CORPUS = pathlib.Path(__file__).resolve().parents[3] / "tests" / "corpus"
BLANK = CORPUS / "render" / "output-blank.pdf"
# One more than a u32 holds.
PAST_U32 = 2**32


def opened() -> tuple[starlightpdf.Document, starlightpdf.Page]:
    """Open a one-page document; it and its page."""
    document = starlightpdf.Document.open(
        starlightpdf.Source.from_bytes(bytes=BLANK.read_bytes())
    )
    return document, document.page(index=0)


def failure(call: Callable[[], object]) -> tuple[str, str]:
    """Return the code and operation of the `PdfError` `call` raises."""
    try:
        call()
    except starlightpdf.PdfError as error:
        return error.code, error.operation
    return "none", "none"


class Integers(unittest.TestCase):
    """Integer arguments."""

    def test_out_of_range_fails_invalid_argument(self) -> None:
        """Negative or too large: `InvalidArgument` from the operation, as in JS."""
        document, page = opened()
        sink = starlightpdf.Sink.in_memory
        image = starlightpdf.Source.from_bytes(bytes=b"")
        calls: list[tuple[str, Callable[[], object]]] = [
            ("Page.render", lambda: page.render(sink(), quality=256)),
            ("Page.render", lambda: page.render(sink(), fit=-1)),
            ("Page.render", lambda: page.render(sink(), resolution=PAST_U32)),
            ("Document.save", lambda: document.save(sink(), image_resolution=-1)),
            ("Document.save", lambda: document.save(sink(), version=(256, 0))),
            ("Document.create", lambda: starlightpdf.Document.create(version=(1, -1))),
            ("Document.split", lambda: document.split(count=-1)),
            ("Document.split", lambda: document.split(starts=[PAST_U32])),
            (
                "Document.insert_blank_page",
                lambda: document.insert_blank_page(index=-1),
            ),
            ("Page.draw_image", lambda: page.draw_image(image, frame=-1)),
            (
                "Document.apply_redactions",
                lambda: document.apply_redactions(pages=[-1]),
            ),
            ("Document.page", lambda: document.page(index=-1)),
            ("ObjectId.new", lambda: starlightpdf.ObjectId(-1, 0)),
            ("ObjectId.new", lambda: starlightpdf.ObjectId(1, 65536)),
            (
                "ResourcePolicy.new",
                lambda: starlightpdf.ResourcePolicy(warning_limit=PAST_U32),
            ),
            ("ResourcePolicy.new", lambda: starlightpdf.ResourcePolicy(depth_limit=-1)),
        ]
        found = [failure(call) for _, call in calls]
        expected = [("InvalidArgument", name) for name, _ in calls]
        self.assertEqual(found, expected)

    def test_not_an_integer_is_a_type_error(self) -> None:
        """A float or a string where an integer goes raises `TypeError`."""
        document, page = opened()
        half = cast("int", 0.5)
        calls: list[Callable[[], object]] = [
            lambda: page.render(starlightpdf.Sink.in_memory(), quality=half),
            lambda: document.page(index=cast("int", "0")),
            lambda: document.split(starts=[half]),
            lambda: starlightpdf.ObjectId(half, 0),
        ]
        for call in calls:
            with self.assertRaises(TypeError):
                call()
