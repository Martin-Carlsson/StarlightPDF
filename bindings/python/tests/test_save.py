"""Saving."""

import pathlib
import tempfile
import unittest
from typing import cast

import starlightpdf

NESTED = (
    pathlib.Path(__file__).resolve().parents[3]
    / "tests"
    / "corpus"
    / "page-count"
    / "nested-tree.pdf"
)


class Save(unittest.TestCase):
    """Saving."""

    def test_sinks_receive_the_same_bytes(self) -> None:
        """Memory, append and file sinks get the same bytes of one document."""
        document = starlightpdf.Document.open(
            starlightpdf.Source.from_bytes(bytes=NESTED.read_bytes())
        )
        memory = starlightpdf.Sink.in_memory()
        document.save(memory)
        expected = memory.take_bytes()
        chunks: list[bytes] = []
        document.save(starlightpdf.Sink.from_append(chunks.append))
        with tempfile.TemporaryDirectory() as directory:
            path = pathlib.Path(directory) / "saved.pdf"
            document.save(starlightpdf.Sink.from_file(path))
            written = path.read_bytes()
        self.assertTrue(expected.startswith(b"%PDF-"))
        self.assertEqual((b"".join(chunks), written), (expected, expected))

    def test_save_reraises_what_a_callback_raises(self) -> None:
        """Save re-raises the exception a progress callback raised."""
        document = starlightpdf.Document.open(
            starlightpdf.Source.from_bytes(bytes=NESTED.read_bytes())
        )
        raised = ValueError("progress")

        def progress(_done: int, _total: int) -> bool:
            raise raised

        with self.assertRaises(ValueError) as caught:
            document.save(starlightpdf.Sink.in_memory(), progress)
        self.assertIs(caught.exception, raised)

    def test_progress_answering_other_than_true_cancels(self) -> None:
        """Only `True` goes on; `None`, `1` or `"yes"` cancels, as in JavaScript."""
        document = starlightpdf.Document.open(
            starlightpdf.Source.from_bytes(bytes=NESTED.read_bytes())
        )
        codes: list[str] = []
        for answer in (None, 1, "yes"):

            def progress(_done: int, _total: int, answer: object = answer) -> bool:
                return cast("bool", answer)

            with self.assertRaises(starlightpdf.PdfError) as caught:
                document.save(starlightpdf.Sink.in_memory(), progress)
            codes.append(caught.exception.code)
        expected = ["Cancelled"] * 3
        self.assertEqual(codes, expected)

    def test_image_quality_out_of_range(self) -> None:
        """An `image_quality` out of 1 to 100, 256 or -1, fails `InvalidArgument`."""
        document = starlightpdf.Document.open(
            starlightpdf.Source.from_bytes(bytes=NESTED.read_bytes())
        )
        codes: list[str] = []
        for quality in (256, -1):
            with self.assertRaises(starlightpdf.PdfError) as caught:
                document.save(starlightpdf.Sink.in_memory(), image_quality=quality)
            codes.append(caught.exception.code)
        expected = ["InvalidArgument", "InvalidArgument"]
        self.assertEqual(codes, expected)
