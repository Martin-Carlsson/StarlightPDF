"""Sources over file objects."""

import concurrent.futures
import gc
import io
import itertools
import pathlib
import re
import tempfile
import threading
import time
import types
import unittest
import weakref
from collections.abc import Callable
from typing import IO, cast

import starlightpdf

CORPUS = pathlib.Path(__file__).resolve().parents[3] / "tests" / "corpus"
PAGES = CORPUS / "images" / "pages.pdf"
BOXES = CORPUS / "pages" / "box-elements.pdf"
# Annotation 4's row in the cross-reference stream gives a generation past 65535.
WIDE = CORPUS / "repair" / "xref-stream-generation-wide.pdf"
LARGE = 64 << 20
THREADS = 4
WINDOW = 16 << 10
# What a source over a file object keeps: 32 windows.
KEPT = 32 * WINDOW
# Seconds before a call counts as hung.
HANG_GUARD = 5


class FileObject:
    """A binary file object over `data`; reads give at most `most` bytes."""

    def __init__(
        self, data: bytes, most: int | None = None, *, seeks: bool = True
    ) -> None:
        """Start with no read made and none to fail."""
        self.file = io.BytesIO(data)
        self.most = most
        self.seeks = seeks
        self.count = 0
        self.reads = 0
        self.sizes: list[int] = []
        self.at = 0
        self.error: BaseException = OSError()
        # Called at the `at`-th read instead of raising.
        self.hook: Callable[[], object] | None = None
        self.held: object = None

    def read(self, size: int = -1, /) -> bytes:
        """Read up to `size` bytes, raising `error` or calling `hook` at the `at`-th."""
        self.reads += 1
        self.sizes.append(size)
        if self.reads == self.at:
            if self.hook is None:
                raise self.error
            self.hook()
        if self.most is not None:
            size = min(size, self.most)
        data = self.file.read(size)
        self.count += len(data)
        return data

    def seek(self, offset: int, whence: int = 0, /) -> int:
        """Move to `offset` from `whence`; raise as `io.IOBase` does unless `seeks`."""
        if not self.seeks:
            raise io.UnsupportedOperation
        return self.file.seek(offset, whence)

    def seekable(self) -> bool:
        """Return whether it seeks."""
        return self.seeks


def stream(data: bytes, entries: bytes = b"") -> bytes:
    """Return a stream object of `data` with `entries` in its dictionary."""
    return b"<<%b /Length %d >>\nstream\n%b\nendstream" % (entries, len(data), data)


def pdf(objects: list[bytes]) -> bytes:
    """Return a PDF of `objects`, numbered from 1, the first the catalog."""
    # ISO 32000-2:2020, 7.5: header, body, cross-reference table, trailer.
    data = bytearray(b"%PDF-2.0\n")
    offsets = []
    for number, body in enumerate(objects, 1):
        offsets.append(len(data))
        data += b"%d 0 obj\n%b\nendobj\n" % (number, body)
    start = len(data)
    size = len(objects) + 1
    # 7.5.4: each entry is 20 bytes.
    data += b"xref\n0 %d\n0000000000 65535 f\r\n" % size
    data += b"".join(b"%010d 00000 n\r\n" % offset for offset in offsets)
    # 7.5.5: the trailer and the cross-reference table's offset.
    data += b"trailer\n<< /Size %d /Root 1 0 R >>\n" % size
    data += b"startxref\n%d\n%%%%EOF\n" % start
    return bytes(data)


def padded() -> bytes:
    """Return a one-page PDF whose content lies 64 KiB from the rest."""
    filler = stream(bytes(4 * WINDOW))
    return pdf(
        [
            b"<< /Type /Catalog /Pages 2 0 R >>",
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 9 9] /Contents 5 0 R >>",
            filler,
            stream(b"0 0 9 9 re f"),
            filler,
        ]
    )


def two_pages() -> bytes:
    """Return a two-page PDF whose stream 3 is longer than a reader source keeps."""
    page = b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 9 9] >>"
    return pdf(
        [
            b"<< /Type /Catalog /Pages 2 0 R >>",
            b"<< /Type /Pages /Kids [4 0 R 5 0 R] /Count 2 >>",
            stream(bytes(KEPT + WINDOW)),
            page,
            page,
        ]
    )


def annotated() -> bytes:
    """Return `two_pages` with an annotation on each page."""
    page = b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 9 9] /Annots [%d 0 R] >>"
    note = b"<< /Type /Annot /Subtype /Square /Rect [1 1 8 8] >>"
    return pdf(
        [
            b"<< /Type /Catalog /Pages 2 0 R >>",
            b"<< /Type /Pages /Kids [4 0 R 5 0 R] /Count 2 >>",
            stream(bytes(KEPT + WINDOW)),
            page % 6,
            page % 7,
            note,
            note,
        ]
    )


def lengthy() -> bytes:
    """Return a one-page PDF whose content is longer than a reader source keeps."""
    return pdf(
        [
            b"<< /Type /Catalog /Pages 2 0 R >>",
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 9 9] /Contents 4 0 R >>",
            stream(b"0 0 9 9 re f\n" + bytes(KEPT + WINDOW)),
        ]
    )


def lengthy_jpeg() -> bytes:
    """Return a JPEG longer than a reader source keeps."""
    data = (CORPUS / "images" / "baseline-rgb.jpg").read_bytes()
    # A comment segment of 65533 bytes, its length counting itself.
    comment = b"\xff\xfe\xff\xff" + bytes(0xFFFD)
    return data[:2] + comment * (KEPT // len(comment) + 2) + data[2:]


def saved(document: starlightpdf.Document) -> None:
    """Save `document`."""
    document.save(starlightpdf.Sink.in_memory())


Hold = Callable[[starlightpdf.Source], tuple[object, Callable[[], object]]]


def cycled(data: bytes, hold: Hold) -> Callable[[], object]:
    """Return `hold`'s call over a file object of `data` holding what `hold` gives.

    Nothing else refers to the file object.
    """
    reader = FileObject(data)
    reader.held, call = hold(starlightpdf.Source.from_reader(reader))
    return call


def inserting_each_other() -> set[int]:
    """Return the ids of two documents inserting each other's pages."""
    first, second = (
        starlightpdf.Document.open(
            starlightpdf.Source.from_reader(FileObject(BOXES.read_bytes()))
        )
        for _ in range(2)
    )
    first.insert_pages(second)
    second.insert_pages(first)
    return {id(first), id(second)}


def inserting_own_part() -> set[int]:
    """Return the ids of a document inserting its split part's pages, and the part."""
    document = starlightpdf.Document.open(
        starlightpdf.Source.from_reader(FileObject(BOXES.read_bytes()))
    )
    part = next(document.split(count=1))
    document.insert_pages(part)
    return {id(document), id(part)}


def split_next(source: starlightpdf.Source) -> tuple[object, Callable[[], object]]:
    """Return a document over `source` and a call rendering its next split part."""
    document = starlightpdf.Document.open(source)
    parts = document.split(count=1)
    return document, lambda: rendered(next(parts), 0)


def split_part(source: starlightpdf.Source) -> tuple[object, Callable[[], object]]:
    """Return a document over `source` and a call rendering a split part of it."""
    document = starlightpdf.Document.open(source)
    part = next(document.split(count=1))
    return document, lambda: rendered(part, 0)


def page_held(source: starlightpdf.Source) -> tuple[object, Callable[[], object]]:
    """Return a document over `source` and a call rendering a page of it."""
    document = starlightpdf.Document.open(source)
    page = document.page(index=0)
    return document, lambda: drawn(page)


def pages_inserted(source: starlightpdf.Source) -> tuple[object, Callable[[], object]]:
    """Return a document over `source` and a call saving another holding its pages."""
    document = starlightpdf.Document.open(source)
    other = starlightpdf.Document.create()
    other.insert_pages(document)
    return document, lambda: saved(other)


def image_drawn(source: starlightpdf.Source) -> tuple[object, Callable[[], object]]:
    """Return `source` and a call saving a document drawing it, which reads it again."""
    other = starlightpdf.Document.create()
    other.insert_blank_page().draw_image(source)
    return source, lambda: saved(other)


def frames_held(source: starlightpdf.Source) -> tuple[object, Callable[[], object]]:
    """Return `source` and a call reading the frame of its image."""
    frames = starlightpdf.image_frames(source)
    return source, lambda: next(frames)


def page_rendered(document: starlightpdf.Document) -> Callable[[], object]:
    """Return a call rendering page 0, which reads its content."""
    return lambda: rendered(document, 0)


def dropped(document: starlightpdf.Document) -> None:
    """Drop the windows kept of `two_pages`, reading its stream 3."""
    document.stream_data(starlightpdf.Sink.in_memory(), starlightpdf.ObjectId(3, 0))


def bookmark_target(document: starlightpdf.Document) -> Callable[[], object]:
    """Return a call giving an added bookmark's target, which reads the page tree."""
    # Added, so the bookmark is not read from the source.
    document.add_bookmark(title="A", target="#page=2")
    bookmark = next(document.bookmarks)
    dropped(document)
    return lambda: bookmark.info.target


def part_root(document: starlightpdf.Document) -> Callable[[], object]:
    """Return a call giving the second split part's root, which reads its kids."""
    parts = document.split(count=1)
    next(parts)
    part = next(parts)
    found = re.search(r"/Pages (\d+) 0 R", part.object(part.catalog))
    root = starlightpdf.ObjectId(int(found[1]) if found else 0, 0)
    dropped(document)
    return lambda: part.object(root)


def part_taken(document: starlightpdf.Document) -> Callable[[], object]:
    """Return a call taking the first split part, which reads its annotation."""
    parts = document.split(count=1)
    dropped(document)
    return lambda: next(parts).page_count


def annotation_object(document: starlightpdf.Document) -> Callable[[], object]:
    """Return a call giving `WIDE`'s object 4, which rebuilds its table."""
    return lambda: document.object(starlightpdf.ObjectId(4, 0))


def packed(size: int) -> bytes:
    """Return a one-page PDF in an object stream, its content `size` bytes."""
    # ISO 32000-2:2020, 7.5.7: objects 2 to 4 in object stream 1.
    inner = [
        b"<< /Type /Catalog /Pages 3 0 R >>",
        b"<< /Type /Pages /Kids [4 0 R] /Count 1 >>",
        b"<< /Type /Page /Parent 3 0 R /MediaBox [0 0 9 9] /Contents 5 0 R >>",
    ]
    starts = itertools.accumulate((len(body) + 1 for body in inner[:-1]), initial=0)
    head = b" ".join(b"%d %d" % pair for pair in zip(range(2, 5), starts, strict=True))
    head += b"\n"
    objects = {
        1: stream(
            head + b"".join(body + b"\n" for body in inner),
            b" /Type /ObjStm /N 3 /First %d" % len(head),
        ),
        5: stream(bytes(size)),
    }
    data = bytearray(b"%PDF-2.0\n")
    offsets = {}
    for number, body in objects.items():
        offsets[number] = len(data)
        data += b"%d 0 obj\n%b\nendobj\n" % (number, body)
    offsets[6] = len(data)
    # 7.5.8.3: fields of 1, 4 and 2 bytes; type 0 free, 1 at an offset, 2 in object
    # stream 1 at an index.
    rows = [
        (0, 0, 65535),
        (1, offsets[1], 0),
        *((2, 1, index) for index in range(3)),
        (1, offsets[5], 0),
        (1, offsets[6], 0),
    ]
    table = b"".join(
        kind.to_bytes(1, "big") + field.to_bytes(4, "big") + last.to_bytes(2, "big")
        for kind, field, last in rows
    )
    entries = b" /Type /XRef /Size 7 /W [1 4 2] /Root 2 0 R"
    data += b"6 0 obj\n%b\nendobj\n" % stream(table, entries)
    data += b"startxref\n%d\n%%%%EOF\n" % offsets[6]
    return bytes(data)


def drawn(page: starlightpdf.Page) -> bytes:
    """Return `page` rendered."""
    sink = starlightpdf.Sink.in_memory()
    page.render(sink)
    return sink.take_bytes()


def rendered(document: starlightpdf.Document, index: int) -> bytes:
    """Return page `index` rendered."""
    return drawn(document.page(index=index))


def saved_once() -> tuple[FileObject, starlightpdf.Document]:
    """Return a file object and a document over it, saved once.

    That save drops every window kept, so the next goes on past its first read failing,
    the file object's `at`.
    """
    reader = FileObject(packed(2 * KEPT))
    document = starlightpdf.Document.open(starlightpdf.Source.from_reader(reader))
    document.save(starlightpdf.Sink.in_memory())
    reader.at = reader.reads + 1
    return reader, document


# The stream `updated` adds.
ADDED = 99999


def updated(data: bytes) -> bytes:
    """Return `data` updated with stream `ADDED`, longer than a reader source keeps."""
    source = starlightpdf.Source.from_bytes(bytes=data)
    root = starlightpdf.Document.open(source).catalog
    prev = data[data.rindex(b"startxref") + 9 :].split()[0]
    out = bytearray(data + b"\n")
    offsets = [len(out)]
    out += b"%d 0 obj\n%b\nendobj\n" % (ADDED, stream(bytes(KEPT + WINDOW)))
    offsets.append(len(out))
    # ISO 32000-2:2020, 7.5.6, 7.5.8: an update's cross-reference stream, rows of 1, 4
    # and 2 bytes, for the stream and itself.
    table = b"".join(
        b"\x01" + offset.to_bytes(4, "big") + bytes(2) for offset in offsets
    )
    entries = b" /Type /XRef /Size %d /W [1 4 2] /Index [%d 2]" % (ADDED + 2, ADDED)
    entries += b" /Root %d %d R /Prev %b" % (root.number, root.generation, prev)
    out += b"%d 0 obj\n%b\nendobj\n" % (ADDED + 1, stream(table, entries))
    out += b"startxref\n%d\n%%%%EOF\n" % offsets[1]
    return bytes(out)


def pages_of(source: starlightpdf.Source) -> tuple[int, list[bytes]]:
    """Return the page count and each page rendered of what `source` holds."""
    document = starlightpdf.Document.open(source)
    count = document.page_count
    return count, [rendered(document, index) for index in range(count)]


class Reader(unittest.TestCase):
    """Sources over file objects."""

    def test_reader_matches_bytes(self) -> None:
        """A binary file object gives what its bytes give."""
        data = PAGES.read_bytes()
        expected = pages_of(starlightpdf.Source.from_bytes(bytes=data))
        with PAGES.open("rb") as file, tempfile.SpooledTemporaryFile() as spooled:
            spooled.write(data)
            spooled.seek(0)
            readers: dict[str, IO[bytes]] = {
                "BytesIO": io.BytesIO(data),
                "file": file,
                "SpooledTemporaryFile": spooled,
            }
            for name, reader in readers.items():
                with self.subTest(name):
                    source = starlightpdf.Source.from_reader(reader)
                    self.assertEqual(pages_of(source), expected)

    def test_spooled_file_stays_in_memory(self) -> None:
        """Making a source leaves a spooled file in memory."""
        with tempfile.SpooledTemporaryFile() as spooled:
            spooled.write(PAGES.read_bytes())
            # Rolled over to disk, it takes the disk file's mode.
            mode = spooled.mode
            starlightpdf.Document.open(starlightpdf.Source.from_reader(spooled))
            self.assertEqual(spooled.mode, mode)

    def test_page_count_reads_part_of_large_file(self) -> None:
        """Counting the pages of a 64 MiB file reads only part of it."""
        data = pdf(
            [
                b"<< /Type /Catalog /Pages 2 0 R >>",
                b"<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R] /Count 3 >>",
                *[b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 9 9] >>"] * 3,
                stream(bytes(LARGE)),
            ]
        )
        reader = FileObject(data)
        document = starlightpdf.Document.open(starlightpdf.Source.from_reader(reader))
        self.assertEqual(document.page_count, 3)
        self.assertLess(reader.count, len(data))

    def test_threads_render_same_pixels(self) -> None:
        """Threads rendering one document from one file get one thread's pixels."""
        # Each page in its own window, more than are kept, so threads read at once.
        many = KEPT // WINDOW + 8
        kids = b" ".join(b"%d 0 R" % (3 + 3 * index) for index in range(many))
        page = b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 9 9] /Contents %d 0 R >>"
        filler = stream(bytes(WINDOW))
        large = pdf(
            [
                b"<< /Type /Catalog /Pages 2 0 R >>",
                b"<< /Type /Pages /Kids [%b] /Count %d >>" % (kids, many),
                *itertools.chain.from_iterable(
                    (
                        page % (4 + 3 * index),
                        stream(b"0 0 %d 9 re f" % (1 + index % 9)),
                        filler,
                    )
                    for index in range(many)
                ),
            ]
        )
        for name, data in (("pages.pdf", PAGES.read_bytes()), ("large", large)):
            with self.subTest(name):
                _, expected = pages_of(starlightpdf.Source.from_bytes(bytes=data))
                count = len(expected)
                barrier = threading.Barrier(THREADS)

                def pages(
                    document: starlightpdf.Document,
                    first: int,
                    barrier: threading.Barrier = barrier,
                    count: int = count,
                ) -> list[bytes]:
                    barrier.wait()
                    order = [(first + step) % count for step in range(count)]
                    done = {index: rendered(document, index) for index in order}
                    return [done[index] for index in range(count)]

                with tempfile.TemporaryDirectory() as directory:
                    path = pathlib.Path(directory) / "pages.pdf"
                    path.write_bytes(data)
                    # Unbuffered, so each read releases the GIL.
                    with path.open("rb", buffering=0) as file:
                        document = starlightpdf.Document.open(
                            starlightpdf.Source.from_reader(file)
                        )
                        with concurrent.futures.ThreadPoolExecutor(THREADS) as pool:
                            futures = [
                                pool.submit(pages, document, first)
                                for first in range(THREADS)
                            ]
                for future in futures:
                    self.assertEqual(future.result(), expected)

    def test_unseekable_reader_fails_not_seekable(self) -> None:
        """Opening from a file object that cannot seek fails `NotSeekable`."""
        # Not a pipe: on Windows, a pipe's `seekable()` is true.
        reader = FileObject(PAGES.read_bytes(), seeks=False)
        source = starlightpdf.Source.from_reader(reader)
        with self.assertRaises(starlightpdf.PdfError) as caught:
            starlightpdf.Document.open(source)
        self.assertEqual(caught.exception.code, "NotSeekable")

    def test_text_mode_file_raises_type_error(self) -> None:
        """A file object reading text raises `TypeError` when the source is made."""
        with PAGES.open(encoding="latin-1") as file, self.assertRaises(TypeError):
            # Typed as the stub allows, so that the text file reaches the binding.
            starlightpdf.Source.from_reader(cast("IO[bytes]", file))
        with self.subTest("no seekable"), self.assertRaises(TypeError):
            text = types.SimpleNamespace(read=io.StringIO().read)
            starlightpdf.Source.from_reader(cast("IO[bytes]", text))

    def test_reader_without_seekable_raises(self) -> None:
        """A file object lacking `seekable` raises `AttributeError`."""
        reader = types.SimpleNamespace(read=io.BytesIO().read)
        with self.assertRaises(AttributeError):
            starlightpdf.Source.from_reader(cast("IO[bytes]", reader))

    def test_failed_read_fails_io_with_cause(self) -> None:
        """A read that raises, or a closed file, fails `Io` caused by that error."""
        with self.subTest("raises"):
            raised = OSError("read")
            data = PAGES.read_bytes()
            reader = FileObject(data)
            source = starlightpdf.Source.from_reader(reader)
            reader.error = raised
            reader.at = reader.reads + 1
            with self.assertRaises(starlightpdf.PdfError) as caught:
                starlightpdf.Document.open(source)
            self.assertEqual(caught.exception.code, "Io")
            self.assertIs(caught.exception.__cause__, raised)
            # The failure kept nothing, so the source opens now.
            expected = pages_of(starlightpdf.Source.from_bytes(bytes=data))
            self.assertEqual(pages_of(source), expected)
        with self.subTest("closed"), tempfile.TemporaryDirectory() as directory:
            # The content lies in a window opening did not read.
            path = pathlib.Path(directory) / "padded.pdf"
            path.write_bytes(padded())
            with path.open("rb") as file:
                document = starlightpdf.Document.open(
                    starlightpdf.Source.from_reader(file)
                )
            with self.assertRaises(starlightpdf.PdfError) as caught:
                rendered(document, 0)
            self.assertEqual(caught.exception.code, "Io")
            self.assertIsInstance(caught.exception.__cause__, ValueError)

    def test_long_read_fails_io(self) -> None:
        """A read that gives more bytes than asked fails `Io`."""
        file = io.BytesIO(PAGES.read_bytes())

        def read(size: int, /) -> bytes:
            return bytes(size + 1)

        reader = types.SimpleNamespace(
            read=read, seek=file.seek, seekable=file.seekable
        )
        source = starlightpdf.Source.from_reader(cast("IO[bytes]", reader))
        with self.assertRaises(starlightpdf.PdfError) as caught:
            starlightpdf.Document.open(source)
        self.assertEqual(caught.exception.code, "Io")
        self.assertIsInstance(caught.exception.__cause__, ValueError)

    def test_every_read_asks_for_a_window(self) -> None:
        """Each read asks for 16 KiB, also after one gave fewer bytes."""
        data = padded()
        for most in (None, 1000):
            with self.subTest(most=most):
                reader = FileObject(data, most)
                document = starlightpdf.Document.open(
                    starlightpdf.Source.from_reader(reader)
                )
                self.assertEqual(document.page_count, 1)
                opened = len(reader.sizes)
                rendered(document, 0)
                self.assertGreater(len(reader.sizes), opened)
                for size in reader.sizes:
                    self.assertGreaterEqual(size, WINDOW)

    def test_second_open_reads_nothing(self) -> None:
        """Opening a source under 512 KiB again and counting its pages reads nothing."""
        data = padded()
        self.assertLess(len(data), KEPT)
        reader = FileObject(data)
        source = starlightpdf.Source.from_reader(reader)
        self.assertEqual(starlightpdf.Document.open(source).page_count, 1)
        reads = reader.reads
        self.assertEqual(starlightpdf.Document.open(source).page_count, 1)
        self.assertEqual(reader.reads, reads)

    def test_short_reads_give_same_result(self) -> None:
        """Reads that give fewer bytes than asked give the same result."""
        data = PAGES.read_bytes()
        expected = pages_of(starlightpdf.Source.from_bytes(bytes=data))
        source = starlightpdf.Source.from_reader(FileObject(data, most=3))
        self.assertEqual(pages_of(source), expected)

    def test_recovered_failure_is_no_later_cause(self) -> None:
        """A read failure an operation recovers from causes no later `Io` error."""
        # The first save's copy of the content drops every window kept, so the
        # second reads again what it recovers from.
        data = packed(2 * KEPT)
        for at in itertools.count(1):
            reader = FileObject(data)
            source = starlightpdf.Source.from_reader(reader)
            reader.at = at
            reader.reads = 0
            try:
                document = starlightpdf.Document.open(source)
                document.save(starlightpdf.Sink.in_memory())
                document.save(starlightpdf.Sink.in_memory())
            except starlightpdf.PdfError:
                continue
            self.assertGreaterEqual(reader.reads, at, "no failure was recovered from")
            break
        with tempfile.TemporaryDirectory() as directory:
            missing = pathlib.Path(directory) / "missing.pdf"
            with self.assertRaises(starlightpdf.PdfError) as caught:
                starlightpdf.Document.open(starlightpdf.Source.from_file(missing))
        self.assertEqual(caught.exception.code, "Io")
        self.assertIsNone(caught.exception.__cause__)
        self.assertFalse(caught.exception.__suppress_context__)

    def assert_inner_busy(
        self,
        reader: FileObject,
        outer: Callable[[], object],
        inner: Callable[[], object],
        expected: object,
    ) -> None:
        """`inner`, at `reader`'s next read during `outer`, fails `Busy` within 1 s.

        `outer` then gives `expected`.
        """
        codes: list[str] = []
        seconds: list[float] = []
        results: list[object] = []

        def hook() -> None:
            start = time.monotonic()
            try:
                inner()
                codes.append("none")
            except starlightpdf.PdfError as error:
                codes.append(error.code)
            seconds.append(time.monotonic() - start)

        def run() -> None:
            try:
                results.append(outer())
            except starlightpdf.PdfError as error:
                results.append(error.code)

        reader.hook = hook
        reader.at = reader.reads + 1
        thread = threading.Thread(target=run, daemon=True)
        thread.start()
        thread.join(HANG_GUARD)
        self.assertFalse(thread.is_alive(), "hung")
        busy, gave = ["Busy"], [expected]
        self.assertEqual(codes, busy)
        self.assertLess(seconds[0], 1)
        self.assertEqual(results, gave)

    def test_open_over_own_source_from_read_fails_busy(self) -> None:
        """Opening a document over a source from its own read fails `Busy`."""
        data = BOXES.read_bytes()
        reader = FileObject(data)
        source = starlightpdf.Source.from_reader(reader)

        def count() -> int:
            return starlightpdf.Document.open(source).page_count

        expected = starlightpdf.Document.open(
            starlightpdf.Source.from_bytes(bytes=data)
        ).page_count
        self.assert_inner_busy(reader, count, count, expected)

    def test_call_on_document_from_its_own_read_fails_busy(self) -> None:
        """A call on a document from a read it caused fails `Busy`.

        Each reads a window not kept.
        """
        cases: dict[
            str,
            tuple[bytes, Callable[[starlightpdf.Document], Callable[[], object]]],
        ] = {
            "render": (padded(), page_rendered),
            # ISO 32000-2:2020, 12.3.3.
            "outline pages": (two_pages(), bookmark_target),
            # ISO 32000-2:2020, 7.7.3.
            "part node": (two_pages(), part_root),
            # ISO 32000-2:2020, 7.5.8.3, 7.5.4: the row kept fails without a read.
            "rebuild": (WIDE.read_bytes(), annotation_object),
            "split next": (annotated(), part_taken),
        }
        for name, (data, call) in cases.items():
            with self.subTest(name):
                source = starlightpdf.Source.from_bytes(bytes=data)
                expected = call(starlightpdf.Document.open(source))()
                reader = FileObject(data)
                document = starlightpdf.Document.open(
                    starlightpdf.Source.from_reader(reader)
                )
                made = call(document)
                self.assert_inner_busy(reader, made, made, expected)

    def test_read_raising_base_exception_propagates(self) -> None:
        """A read raising what `Exception` does not cover raises it unchanged."""
        data = PAGES.read_bytes()
        for raised in (KeyboardInterrupt(), SystemExit(3)):
            with self.subTest(type(raised).__name__):
                reader = FileObject(data)
                source = starlightpdf.Source.from_reader(reader)
                reader.error = raised
                reader.at = reader.reads + 1
                with self.assertRaises((type(raised), starlightpdf.PdfError)) as caught:
                    starlightpdf.Document.open(source)
                self.assertIs(caught.exception, raised)
        with self.subTest("then progress raises"):
            fonts = CORPUS / "optimize" / "subset-progress.pdf"
            reader = FileObject(updated(fonts.read_bytes()))
            document = starlightpdf.Document.open(
                starlightpdf.Source.from_reader(reader)
            )
            document.stream_data(
                starlightpdf.Sink.in_memory(), starlightpdf.ObjectId(ADDED, 0)
            )
            # The save goes on past its first read failing.
            reader.at = reader.reads + 1
            reader.error = raised = KeyboardInterrupt()
            failed = reader.at
            progressed: list[int] = []

            def progress(done: int, _total: int) -> bool:
                if reader.reads < failed:
                    return True
                progressed.append(done)
                raise ValueError

            with self.assertRaises((KeyboardInterrupt, ValueError)) as stopped:
                document.save(starlightpdf.Sink.in_memory(), progress)
            self.assertIs(stopped.exception, raised)
            self.assertTrue(progressed)

        def opened() -> tuple[FileObject, Callable[[], object]]:
            intents = CORPUS / "optimize" / "gray-intent-entries.pdf"
            reader = FileObject(intents.read_bytes())
            source = starlightpdf.Source.from_reader(reader)
            reader.at = reader.reads + 4
            return reader, lambda: starlightpdf.Document.open(source)

        def resaved() -> tuple[FileObject, Callable[[], object]]:
            reader, document = saved_once()
            return reader, lambda: saved(document)

        # The library would go on past the failed read, and succeed.
        for name, made in {"open": opened, "save": resaved}.items():
            with self.subTest(f"{name} reads no more"):
                reader, call = made()
                reader.error = raised = KeyboardInterrupt()
                failures = (KeyboardInterrupt, starlightpdf.PdfError)
                with self.assertRaises(failures) as ended:
                    call()
                self.assertIs(ended.exception, raised)
                self.assertEqual(reader.reads, reader.at, "read after the interrupt")
                call()

    def test_file_object_holding_its_source_is_collected(self) -> None:
        """A file object holding its own source is collected."""
        reader = FileObject(PAGES.read_bytes())
        reader.held = starlightpdf.Source.from_reader(reader)
        collected = weakref.ref(reader)
        del reader
        gc.collect()
        self.assertIsNone(collected())

    def test_file_object_holding_its_document_is_collected(self) -> None:
        """A file object holding a document over its own source is collected."""
        reader = FileObject(PAGES.read_bytes())
        reader.held = starlightpdf.Document.open(
            starlightpdf.Source.from_reader(reader)
        )
        collected = weakref.ref(reader)
        del reader
        gc.collect()
        self.assertIsNone(collected())

    def test_file_object_holding_its_frames_is_collected(self) -> None:
        """A file object holding the frames of the image in it is collected."""
        reader = FileObject(lengthy_jpeg())
        reader.held = starlightpdf.image_frames(starlightpdf.Source.from_reader(reader))
        collected = weakref.ref(reader)
        del reader
        gc.collect()
        self.assertIsNone(collected())

    def test_collection_spares_file_object_still_read(self) -> None:
        """Collecting a file object's cycle spares what still reads through it."""
        long = lengthy()
        cases: dict[str, tuple[bytes, Hold]] = {
            "split iterator": (long, split_next),
            "split part": (long, split_part),
            "page": (long, page_held),
            "inserted pages": (long, pages_inserted),
            "image": (lengthy_jpeg(), image_drawn),
            "image frames": (lengthy_jpeg(), frames_held),
        }
        for name, (data, hold) in cases.items():
            with self.subTest(name):
                call = cycled(data, hold)
                gc.collect()
                call()

    def test_documents_keeping_each_other_are_collected(self) -> None:
        """Documents keeping each other are collected."""
        cases = {
            "each other's pages": inserting_each_other,
            "own part's pages": inserting_own_part,
        }
        for name, made in cases.items():
            with self.subTest(name):
                made_ids = made()
                gc.collect()
                # Not weak references: a collection clears them also for a cycle it
                # cannot free.
                objects: list[object] = gc.get_objects()
                left = [
                    each
                    for each in objects
                    if isinstance(each, starlightpdf.Document) and id(each) in made_ids
                ]
                self.assertFalse(left)

    def test_from_reader_leaves_position(self) -> None:
        """Making a source leaves the file object where it was."""
        data = BOXES.read_bytes()
        for at in (0, 5):
            with self.subTest(at=at):
                file = io.BytesIO(data)
                file.seek(at)
                starlightpdf.Source.from_reader(file)
                self.assertEqual(file.tell(), at)
