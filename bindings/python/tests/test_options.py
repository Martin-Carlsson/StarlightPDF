"""Option records: the binding's one table per record against the core's fields."""

import ast
import pathlib
import re
import unittest

import starlightpdf

ROOT = pathlib.Path(__file__).resolve().parents[3]
BINDING = ROOT / "bindings" / "python" / "src" / "lib.rs"
STUB = ROOT / "bindings" / "python" / "starlightpdf" / "__init__.pyi"
# The name of `pub struct NameOptions;` or `pub struct NameOptions {` in the core.
CORE_RECORD = re.compile(r"(?<=^pub struct )\w+Options(?=\s*[;{])", re.MULTILINE)
# A core record's field.
CORE_FIELD = re.compile(r"(?<=^    pub )\w+(?=:)", re.MULTILINE)
# `record!(NameOptions {` or `keywords!(keywords, |given, key| NameOptions {`.
TABLE = re.compile(r"\b(?:record|keywords)!\([^{;]*?\b\w+Options \{")
# The name of a record built without a table.
DEFAULT = re.compile(r"\b\w+Options(?=::default\(\))")
# A field set by hand.
BY_HAND = re.compile(r"let mut \w+ = [\w:]*Options::default\(\)")
# A table entry's field: `name` of `name:` before its value.
FIELD = re.compile(r"\w+(?=:(?!:))")
# Core fields the binding does not take, each record's in the core's order.
NOT_TAKEN = {
    "OpenOptions": ["private_key"],
    "ResourcePolicyOptions": [
        "concurrency",
        "temporary_directory",
        "temporary_quota",
        "work_limit",
    ],
    "SplitOptions": ["level", "max_bytes"],
}


def closing(text: str, start: int) -> int:
    """Return the index of the bracket closing the one at `start`."""
    depth = 0
    for at in range(start, len(text)):
        if text[at] in "([{":
            depth += 1
        elif text[at] in ")]}":
            depth -= 1
            if depth == 0:
                return at
    msg = f"no bracket closes the one at {start}"
    raise ValueError(msg)


def fields(body: str) -> list[str]:
    """Return the field names of the table `body`, its braces' inside."""
    entries = [""]
    depth = 0
    for character in body:
        if character in "([{":
            depth += 1
        elif character in ")]}":
            depth -= 1
        if character == "," and depth == 0:
            entries.append("")
        else:
            entries[-1] += character
    matches = (FIELD.match(entry.strip()) for entry in entries)
    return [match.group(0) for match in matches if match]


def core_records() -> dict[str, list[str]]:
    """Return each core option record's fields."""
    records: dict[str, list[str]] = {}
    for path in sorted((ROOT / "core" / "src").rglob("*.rs")):
        text = path.read_text(encoding="utf-8")
        for found in CORE_RECORD.finditer(text):
            braced = text.startswith(" {", found.end())
            body = text[found.end() : closing(text, found.end() + 1)] if braced else ""
            records[found.group(0)] = [
                field.group(0) for field in CORE_FIELD.finditer(body)
            ]
    return records


def tables() -> list[tuple[str, str, list[str], int]]:
    """Return each table of the binding: macro, record, fields and offset."""
    text = BINDING.read_text(encoding="utf-8")
    found = []
    for table in TABLE.finditer(text):
        head = table.group(0)
        record = head.removesuffix(" {").rsplit("(", 1)[-1].split()[-1]
        opened = table.end() - 1
        body = text[opened + 1 : closing(text, opened)]
        found.append((head.split("!")[0], record, fields(body), table.start()))
    return found


def method(text: str, at: int) -> tuple[str, str]:
    """Return the class and method whose body holds offset `at` of `text`."""
    before = text[:at]
    classes = re.finditer(r"(?<=^impl )\w+(?= \{)", before, re.MULTILINE)
    methods = re.finditer(r"(?<=^    fn )\w+", before, re.MULTILINE)
    return [kind.group(0) for kind in classes][-1], [
        function.group(0) for function in methods
    ][-1]


class Options(unittest.TestCase):
    """Each option record the binding builds."""

    def test_each_record_takes_every_core_field_or_names_it(self) -> None:
        """A field the core adds fails here until the binding takes it or lists it."""
        core = core_records()
        text = BINDING.read_text(encoding="utf-8")
        self.assertIsNone(BY_HAND.search(text), "a record set by hand, not by table")
        built = {record: taken for _, record, taken, _ in tables()}
        self.assertEqual(len(built), len(tables()), "a record with two tables")
        defaults = (found.group(0) for found in DEFAULT.finditer(text))
        built.update({name: [] for name in defaults if name not in built})
        self.assertTrue(built)
        for record, taken in built.items():
            with self.subTest(record=record):
                listed = sorted(taken + NOT_TAKEN.get(record, []))
                expected = sorted(core[record])
                self.assertEqual(listed, expected)
        self.assertLessEqual(NOT_TAKEN.keys(), built.keys())

    def test_a_cache_limit_of_0_is_an_invalid_argument(self) -> None:
        """A policy may keep little, not nothing."""
        starlightpdf.ResourcePolicy(cache_limit=1)
        with self.assertRaises(starlightpdf.PdfError) as caught:
            starlightpdf.ResourcePolicy(cache_limit=0)
        self.assertEqual(caught.exception.code, "InvalidArgument")

    def test_stub_keywords_are_the_table(self) -> None:
        """A keyword table's fields are its method's keyword-only parameters."""
        text = BINDING.read_text(encoding="utf-8")
        stub = ast.parse(STUB.read_text(encoding="utf-8"))
        declared = {
            (kind.name, function.name): sorted(
                arg.arg for arg in function.args.kwonlyargs
            )
            for kind in stub.body
            if isinstance(kind, ast.ClassDef)
            for function in kind.body
            if isinstance(function, ast.FunctionDef)
        }
        keyword_tables = [entry for entry in tables() if entry[0] == "keywords"]
        self.assertTrue(keyword_tables)
        for _, record, taken, at in keyword_tables:
            with self.subTest(record=record):
                keywords = sorted(taken)
                self.assertEqual(declared[method(text, at)], keywords)
