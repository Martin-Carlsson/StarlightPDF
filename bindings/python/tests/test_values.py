"""Value classes: equality, hashing and `repr`."""

import pathlib
import unittest

import starlightpdf

CORPUS = pathlib.Path(__file__).resolve().parents[3] / "tests" / "corpus"
FAULTS = CORPUS / "repair" / "two-faults.pdf"


def opened() -> starlightpdf.Document:
    """Open a file with warnings from its bytes."""
    return starlightpdf.Document.open(
        starlightpdf.Source.from_bytes(bytes=FAULTS.read_bytes())
    )


class Values(unittest.TestCase):
    """Value classes."""

    def test_equal_by_value(self) -> None:
        """Values read twice compare equal; ids differing in a field do not."""
        first, second = opened(), opened()
        _ = first.page_count, second.page_count
        pairs: list[tuple[object, object]] = [
            (first.catalog, second.catalog),
            (first.page(index=0).boundary(), second.page(index=0).boundary()),
            (first.encryption, second.encryption),
            (list(first.warnings), list(second.warnings)),
            (first.info_dictionary, second.info_dictionary),
            (
                first.save(starlightpdf.Sink.in_memory()),
                second.save(starlightpdf.Sink.in_memory()),
            ),
        ]
        for one, other in pairs:
            self.assertEqual(one, other)
        self.assertNotEqual(starlightpdf.ObjectId(1, 0), starlightpdf.ObjectId(1, 1))
        page = first.page(index=0)
        page.add_annotation(None, kind="Redact", x=1, y=2, width=3, height=4)
        infos = [annotation.info for annotation in page.annotations]
        self.assertEqual(infos[-1], next(iter(page.annotations)).info)

    def test_hashable_without_floats_or_lists(self) -> None:
        """Ids, deviations and information dictionaries hash by value; a rect not."""
        document = opened()
        ids = {starlightpdf.ObjectId(1, 0), starlightpdf.ObjectId(1, 0)}
        _ = document.page_count
        deviations = set(document.warnings) | set(document.warnings)
        infos = {document.info_dictionary, document.info_dictionary}
        self.assertEqual((len(ids), len(infos)), (1, 1))
        self.assertEqual(len(deviations), len(list(document.warnings)))
        with self.assertRaises(TypeError):
            hash(document.page(index=0).boundary())

    def test_repr_names_each_field(self) -> None:
        """`repr` gives the class and each field's `repr`."""
        found = opened().page(index=0).boundary()
        self.assertEqual(
            repr(starlightpdf.ObjectId(3, 1)), "ObjectId(number=3, generation=1)"
        )
        self.assertEqual(
            repr(found),
            f"Rect(x={found.x!r}, y={found.y!r}, width={found.width!r}, "
            f"height={found.height!r})",
        )
