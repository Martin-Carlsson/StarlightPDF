"""Runs the conformance suite in tests/conformance/*.tsv through the binding."""

from __future__ import annotations

import concurrent.futures
import contextlib
import functools
import io
import os
import re
import sys
import unittest
from typing import TYPE_CHECKING

import starlightpdf
from conformance import (
    EDITS,
    IMAGE_READS,
    IMPOSE,
    IMPOSE_KIND,
    IMPOSED,
    INFO,
    OPEN,
    READS,
    ROOT,
    SAVE,
    SPLIT,
    SUITE_DIR,
    after,
    boxes,
    combine,
    created,
    decode,
    header_version,
    imposed,
    inserted,
    integer,
    one_of,
    open_document,
    parse,
    picked,
    reopen,
    save,
    set_info,
    source,
    split,
    turned,
    twice,
)
from conformance.annotation import annotation
from conformance.bookmarks import bookmarks
from conformance.convert import convert_to
from conformance.draw import draw, drawn, stamped
from conformance.edit import edit_text
from conformance.fonts import add_font
from conformance.forms import fields
from conformance.insert import insert_pages
from conformance.optimize import layout, size, update
from conformance.redact import annotate, redact
from conformance.render import page_faults, render, within_render
from conformance.replace import replace_text
from conformance.search import search
from conformance.sign import sign
from conformance.signatures import signatures

if TYPE_CHECKING:
    from collections.abc import Callable

    # The stub's names of each kind.


def family_given(family: str, options: list[str]) -> dict[str, str]:
    """Return the keys and values of `options` that `family` takes."""
    if family == "save":
        reads = {"read": one_of({"layout", "size", "update", "warnings"})}
        edits = EDITS | {f"set_{key}" for key in INFO}
        return parse(options, OPEN | SAVE | edits | {"closed", "read"}, set(), reads)
    if family == "split":
        return parse(options, OPEN | SPLIT | {"closed"}, set())
    if family == "impose":
        return parse(options, OPEN | IMPOSE | {"cancel"}, set(), IMPOSE_KIND)
    takes, needs, _ = READS[family]
    reads = {"read": one_of(IMAGE_READS | {"warnings"})} | IMPOSE_KIND
    given = parse(
        options,
        OPEN | takes | {"saved", "part"} | SAVE | SPLIT | IMPOSED,
        needs,
        reads,
    )
    combine(given)
    return given


def perform(family: str, kind: str, args: list[str], expected: str = "") -> str:
    """Open the path first in `args` with the options after it; read as `family`.

    A save's `read=size` and `read=warnings` compare as `expected` says.
    """
    path, *options = args
    given = family_given(family, options)
    made = source(kind, path)
    document = open_document(made, given)
    set_info(document, given)
    turned(document, options)
    if family in {"save", "split"} and "closed" in given:
        document.close()
    if family == "save" and "read" in given:
        return save_read(document, given, expected, (made, path))
    if family == "save":
        report = save(document, starlightpdf.Sink.in_memory(), given)
        return ",".join(report.broken_signatures) or "ok"
    if family == "split":
        counts = [str(part.page_count) for part in split(document, given)]
        return " ".join(counts) or "none"
    if family == "impose":
        progress = after(integer(given["cancel"] or "0")) if "cancel" in given else None
        return boxes(imposed(document, given, progress))
    read = derived(document, given)

    def close() -> None:
        if "closed" in given:
            read.close()

    return READS[family][2](read, given, close)


def derived(
    document: starlightpdf.Document, given: dict[str, str]
) -> starlightpdf.Document:
    """`document` as `saved`, `part=` or `imposed` says, saved and reopened."""
    if "saved" in given:
        return reopen(twice(document, given), given)
    if "part" in given:
        # There allow_loss is the split's.
        saving = {key: value for key, value in given.items() if key != "allow_loss"}
        return reopen(twice(picked(document, given), saving), given)
    if "imposed" in given:
        return imposed(document, given)
    return document


def save_read(
    document: starlightpdf.Document,
    given: dict[str, str],
    expected: str,
    origin: tuple[starlightpdf.Source, str],
) -> str:
    """Read what a save with `given` does as `read=` says, of the source and path."""
    made, path = origin
    if given["read"] == "size":
        return size(document, given, expected)
    if given["read"] == "layout":
        return layout(twice(document, given))
    if given["read"] == "update":
        return update((ROOT / path).read_bytes(), twice(document, given))
    if given["read"] == "warnings":
        return within_render(document, open_document(made, given), given, expected)
    msg = f"save cannot read {given['read']}"
    raise ValueError(msg)


OPERATIONS: dict[str, Callable[[list[str]], str]] = {
    "header_version": lambda args: header_version(*args),
    "insert_blank_page": inserted,
    "create": created,
    **{
        f"annotate_{kind}": functools.partial(annotate, kind)
        for kind in ("bytes", "file")
    },
    **{
        f"bookmarks_{kind}": functools.partial(bookmarks, kind)
        for kind in ("bytes", "file")
    },
    **{
        f"insert_pages_{kind}": functools.partial(insert_pages, kind)
        for kind in ("bytes", "file")
    },
    **{f"search_{kind}": functools.partial(search, kind) for kind in ("bytes", "file")},
    **{f"sign_{kind}": functools.partial(sign, kind) for kind in ("bytes", "file")},
    **{
        f"signatures_{kind}": functools.partial(signatures, kind)
        for kind in ("bytes", "file")
    },
    **{
        f"{family}_{kind}": functools.partial(perform, family, kind)
        for family in (*READS, "save", "split", "impose")
        for kind in ("bytes", "file")
    },
}

# A render takes what it expects: the pixels to look at.
RENDERS = {"render_bytes": "bytes", "render_file": "file"}
# So does a save, whose read=size and read=warnings compare as it says.
SAVES = {"save_bytes": "bytes", "save_file": "file"}
# So does a redaction, whose read=render looks at pixels too.
REDACTIONS = {"redact_bytes": "bytes", "redact_file": "file"}
# So does an annotation case, whose read=render looks at pixels too.
ANNOTATIONS = {"annotation_bytes": "bytes", "annotation_file": "file"}
# So do the fields cases, whose render= looks at pixels too.
FIELDS = {"fields_bytes": "bytes", "fields_file": "file"}
# Each operation above, its run and its kind.
EXPECTING: dict[str, tuple[Callable[[str, list[str], str], str], str]] = {
    name: (run, kind)
    for table, run in (
        (RENDERS, render),
        (REDACTIONS, redact),
        (ANNOTATIONS, annotation),
        (FIELDS, fields),
    )
    for name, kind in table.items()
}
# So does a draw, edit, replacement or stamp: its read=render, and an error leaving
# the document unchanged.
DRAWS: dict[str, Callable[[list[str], str], str]] = {
    "add_font": add_font,
    "draw_image": drawn,
    "draw_path": functools.partial(draw, "draw_path"),
    "draw_text": functools.partial(draw, "draw_text"),
    "edit_text": edit_text,
    "replace_text": replace_text,
    "stamp": stamped,
    # And a conversion, whose output is escaped text.
    **{
        f"convert_to_{kind}": functools.partial(convert_to, kind)
        for kind in ("bytes", "file")
    },
}


class SuiteError(Exception):
    """A case failed."""


def failed(error: starlightpdf.PdfError, expected: str) -> str:
    """`error`'s code, then its known object number and offset if `expected` has any."""
    if not re.match(r"\S+ (?:object|offset)=", expected):
        return error.code
    details = (("object", error.object_number), ("offset", error.offset))
    return error.code + "".join(
        f" {key}={value}" for key, value in details if value is not None
    )


def check(operation: str, args: list[str], expected: str) -> str | None:
    """Return why `operation` on `args` does not give `expected`, or None."""
    known = OPERATIONS.keys() | EXPECTING.keys() | DRAWS.keys()
    if operation not in known:
        return f"unknown operation {operation!r}"
    try:
        if operation in EXPECTING:
            run, kind = EXPECTING[operation]
            actual = run(kind, args, expected)
        elif operation in DRAWS:
            actual = DRAWS[operation](args, expected)
        elif operation in SAVES:
            actual = perform("save", SAVES[operation], args, expected)
        else:
            actual = OPERATIONS[operation](args)
    except starlightpdf.PdfError as error:
        actual = failed(error, expected)
    except (IndexError, OSError, OverflowError, TypeError, ValueError) as error:
        return f"{operation}: {error}"
    if actual != expected:
        return f"{operation}: expected {expected!r}, got {actual!r}"
    return None


def tried(case: tuple[str, str, list[str], str]) -> str | None:
    """Write the case's position, then return why it fails, or None."""
    position, operation, args, expected = case
    sys.stderr.write(f"{position}\n")
    sys.stderr.flush()
    try:
        error = check(operation, args, expected)
    except BaseException as unexpected:
        unexpected.add_note(position)
        raise
    return f"{position}: {error}" if error else None


def run(suites: list[tuple[str, str]], only: str | None = None) -> None:
    """Run every case, or only those `only` names by `file:line` or path.

    Write each position first. Run cases on every core, or in order given `only`.

    Fail naming each bad case and disagreeing pair by `file:line`.
    """
    errors = []
    cases = []
    first: dict[tuple[str, ...], tuple[str, str]] = {}
    found = False
    for name, suite in suites:
        lines = suite.split("\n")
        if lines[-1] == "":
            lines.pop()
        for line_number, raw in enumerate(lines, 1):
            line = raw.removesuffix("\r")
            position = f"{name}:{line_number}"
            if line.startswith("#") or (
                only is not None and only not in (position, *line.split("\t")[1:2])
            ):
                continue
            found = True
            *head, expected = line.split("\t")
            if not head:
                errors.append(f"{position}: malformed line {line!r}")
                continue
            operation, *args = head
            family = re.sub(r"_(?:bytes|file)\Z", "", operation)
            earlier, wanted = first.setdefault((family, *args), (position, expected))
            if wanted != expected:
                errors.append(
                    f"{position}: expects {expected!r}, {earlier} expects {wanted!r}"
                )
            cases.append((position, operation, args, expected))
    # Threads, as the library releases the GIL.
    workers = (os.cpu_count() or 1) if only is None else 1
    with concurrent.futures.ThreadPoolExecutor(workers) as pool:
        errors += [error for error in pool.map(tried, cases) if error]
    if not found:
        errors.append("no cases" if only is None else f"no case matches {only}")
    if errors:
        raise SuiteError("\n".join(errors))


def failures(suites: list[tuple[str, str]]) -> set[str]:
    """Return the `file:line` positions a failing run names."""
    try:
        run(suites)
    except SuiteError as error:
        words = (word.rstrip(":,") for word in str(error).split())
        return {word for word in words if re.fullmatch(r"[\w.-]+\.tsv:\d+", word)}
    msg = "the run passed"
    raise AssertionError(msg)


# A saved render case, passing when it expects `same`.
SAVED_RENDER = (
    "render_bytes\ttests/corpus/optimize/objects.pdf\tsaved\t"
    "optimizations=ObjectStreams"
)


class Conformance(unittest.TestCase):
    """The suite and the runner."""

    def test_suite_passes(self) -> None:
        """Every case passes."""
        run(
            [
                (path.name, path.read_bytes().decode())
                for path in sorted(SUITE_DIR.glob("*.tsv"))
            ],
            os.environ.get("STARLIGHTPDF_CASE"),
        )

    def test_unknown_operation_fails(self) -> None:
        """An unknown operation fails."""
        with self.assertRaises(SuiteError):
            run([("s.tsv", "nope\tx\ty\n")])

    def test_unknown_argument_fails(self) -> None:
        """An unknown argument fails."""
        with self.assertRaises(SuiteError):
            run(
                [
                    (
                        "s.tsv",
                        "open_bytes\ttests/corpus/header/version-1.7.pdf\tnope\tok\n",
                    )
                ]
            )

    def test_suite_without_cases_fails(self) -> None:
        """A suite with no cases fails."""
        with self.assertRaises(SuiteError):
            run([("s.tsv", "# operation\targuments\texpected\n")])

    def test_filter_runs_only_its_case(self) -> None:
        """A filter runs only its case or its path's; one matching none fails."""
        text = (
            "# c\n"
            "header_version\ttests/corpus/header/version-2.9.pdf\t1.7\n"
            "header_version\ttests/corpus/header/version-1.7.pdf\t1.7\n"
        )
        suite = [("s.tsv", text)]
        run(suite, "s.tsv:3")
        with self.assertRaisesRegex(SuiteError, r"\Ano case matches s\.tsv:1\Z"):
            run(suite, "s.tsv:1")
        path = "tests/corpus/header/version-1.7.pdf"
        text = (
            "header_version\ttests/corpus/header/version-2.9.pdf\t1.7\n"
            f"open_bytes\t{path}\tok\n"
            f"header_version\t{path}\t1.7\n"
            "draw_image\ttests/corpus/images/baseline-rgb.jpg\t"
            f"on={path}\tread=size\tNope\n"
        )
        paths = [("p.tsv", text)]
        with contextlib.redirect_stderr(io.StringIO()) as announced:
            run(paths, path)
        self.assertEqual(announced.getvalue(), "p.tsv:2\np.tsv:3\n")
        with self.assertRaisesRegex(
            SuiteError, r"\Ano case matches tests/corpus/header/empty\.pdf\Z"
        ):
            run(paths, "tests/corpus/header/empty.pdf")

    def test_names_every_failing_case(self) -> None:
        """A run names each failing case by file and line."""
        a = (
            "# c\n"
            "header_version\ttests/corpus/header/version-1.7.pdf\t1.7\n"
            "header_version\ttests/corpus/header/version-2.9.pdf\t1.7\n"
        )
        b = "open_bytes\ttests/corpus/header/empty.pdf\tok\n"
        self.assertSetEqual(
            failures([("a.tsv", a), ("b.tsv", b)]), {"a.tsv:3", "b.tsv:1"}
        )

    def test_unexpected_error_names_its_case(self) -> None:
        """An error no case expects names its case by file and line."""

        def broken(_: list[str]) -> str:
            raise KeyError

        text = (
            "open_bytes\ttests/corpus/header/version-1.7.pdf\tok\n"
            "header_version\ttests/corpus/header/version-1.7.pdf\t1.7\n"
        )
        name = "header_version"
        self.addCleanup(OPERATIONS.__setitem__, name, OPERATIONS[name])
        OPERATIONS[name] = broken
        with self.assertRaises(KeyError) as caught:
            run([("s.tsv", text)])
        self.assertEqual(" ".join(caught.exception.__notes__), "s.tsv:2")

    def test_comparing_images_that_miss_pixels_fails(self) -> None:
        """Comparing images whose samples end early fails, though they are equal."""
        short = decode.Image(2, 2, 3, jpeg=False, samples=bytes(9))
        with self.assertRaises(ValueError):
            list(short.differing(short))
        for grey in (False, True):
            with self.subTest(grey=grey), self.assertRaises(ValueError):
                page_faults("page 0", short, short, 0, grey=grey)

    def test_rejects_expectations_that_differ_by_source(self) -> None:
        """Bytes and file expectations for one corpus file must agree."""
        opened = (
            "open_bytes\ttests/corpus/header/version-1.7.pdf\tok\n"
            "open_file\ttests/corpus/header/version-1.7.pdf\tInvalidHeader\n"
        )
        counted = (
            "page_count_bytes\ttests/corpus/page-count/one-page.pdf\t1\n"
            "page_count_file\ttests/corpus/page-count/one-page.pdf\t2\n"
        )
        self.assertSetEqual(
            failures([("open.tsv", opened), ("page_count.tsv", counted)]),
            {"open.tsv:1", "open.tsv:2", "page_count.tsv:1", "page_count.tsv:2"},
        )

    def test_values_outside_the_grammar_fail(self) -> None:
        """Integers are `[0-9]+`, reals have no `_` or exponent, lists no empty item.

        Each failing case passes with Python's own `int` and `float`, or with
        empty items dropped, as the passing ones show. An integer past the core's
        u32, u16, or u64 within 2^53 - 1 fails too; one at its end passes.
        """
        page = "page_bytes\ttests/corpus/page-count/one-page.pdf"
        # A digit to `int`, not to the grammar.
        arabic_zero = chr(0x660)
        redact = "redact_bytes\ttests/corpus/redact/pages.pdf"
        obj = "object_bytes\ttests/corpus/objects/objects.pdf"
        opened = "open_bytes\ttests/corpus/page-count/one-page.pdf"
        text = (
            f"{page}\tindex=+0\tok\n"
            f"{page}\tindex={arabic_zero}\tok\n"
            "insert_blank_page\t-\tpage=1_0x1e1\t0 0 10 10\n"
            f"{redact}\tpages=0,,1\tread=ok\tok\n"
            f"{page}\tindex=4294967296\tInvalidArgument\n"
            f"{obj}\tid=4 65536\tnull\n"
            f"{opened}\tdecoded_limit=9007199254740992\tok\n"
            f"{page}\tindex=0\tok\n"
            "insert_blank_page\t-\tpage=10x10.\t0 0 10 10\n"
            f"{redact}\tpages=0,1\tread=ok\tok\n"
            f"{page}\tindex=4294967295\tInvalidArgument\n"
            f"{obj}\tid=4 65535\tnull\n"
            f"{opened}\tdecoded_limit=9007199254740991\tok\n"
        )
        self.assertSetEqual(
            failures([("s.tsv", text)]), {f"s.tsv:{line}" for line in range(1, 8)}
        )

    def test_crlf_suite_matches_lf(self) -> None:
        """A CR LF suite passes as its LF form does."""
        text = "# c\r\nheader_version\ttests/corpus/header/version-1.7.pdf\t1.7\r\n"
        run([("s.tsv", text)])

    def test_saved_render_expecting_a_code_fails(self) -> None:
        """A saved render case expecting a code fails where expecting same passes."""
        run([("s.tsv", f"{SAVED_RENDER}\tsame\n")])
        with self.assertRaises(SuiteError):
            run([("s.tsv", f"{SAVED_RENDER}\tLimitExceeded\n")])

    def test_saved_render_with_a_bad_expected_value_fails(self) -> None:
        """A saved render case with a bad expected value fails where same passes."""
        run([("s.tsv", f"{SAVED_RENDER}\tsame\n")])
        with self.assertRaises(SuiteError):
            run([("s.tsv", f"{SAVED_RENDER}\tsmae\n")])

    def test_redaction_leaving_secret_outside_marks_fails(self) -> None:
        """A redaction missing a SECRET word fails (12.5.6.23)."""
        pdf = "tests/corpus/redact/text-embedded.pdf"
        case = f"redact_bytes\t{pdf}\tmarks=0@10,10,20,20"
        read = "read=text\tbytes=53454352455442"
        self.assertSetEqual(
            failures([("s.tsv", f"{case}\t{read}\tpresent\n")]),
            {"s.tsv:1"},
        )
