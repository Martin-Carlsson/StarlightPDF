"""Threads, the GIL and callbacks."""

import io
import itertools
import pathlib
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from collections.abc import Callable
from typing import NamedTuple

import starlightpdf

CORPUS = pathlib.Path(__file__).resolve().parents[3] / "tests" / "corpus"
BLANK = CORPUS / "render" / "output-blank.pdf"
MARKLESS = CORPUS / "redact" / "no-marks.pdf"
STREAMS = CORPUS / "streams" / "filters.pdf"
ANNOTATED = CORPUS / "redact" / "annotations.pdf"
IMAGE = CORPUS / "images" / "c0-b1.png"
# Its first annotation, by its generator: Link, Rect [60 110 90 130] on a page 200
# high, y down.
ANNOTATED_LINK = "Link 60 70 30 20"
# Annotation 4's table entry gives page 3's offset.
REBUILT = CORPUS / "repair" / "xref-entry-wrong-annotation.pdf"
# Its annotation, by its generator: Text, Rect [10 20 30 40] on a page 792 high, in
# page coordinates, y down.
REBUILT_NOTE = "Note 10 752 20 20"
# Object 3 of `STREAMS` is a stream.
STREAM = starlightpdf.ObjectId(3, 0)
# Calls a thread may need before another gets the GIL.
ATTEMPTS = 10_000
# Seconds before a close or a call counts as hung.
HANG_GUARD = 60
# Seconds a blocking read waits, and two threads may take to get an annotation.
BLOCK = 0.5
TAKE_LIMIT = 5
# Seconds a child may take on top of `TAKE_LIMIT` to start.
START_UP = 5
# A file sink's target before any call.
BEFORE = b"before"
Progress = Callable[[int, int], bool]
Write = Callable[[starlightpdf.Sink, Progress | None], object]
# The calls that write to a sink, and those of them that take a progress callback.
WRITES = ("save", "render", "stream_data")
PROGRESSING = ("save", "render")


def opened(path: pathlib.Path) -> starlightpdf.Document:
    """Open the file at `path` from its bytes."""
    return starlightpdf.Document.open(
        starlightpdf.Source.from_bytes(bytes=path.read_bytes())
    )


def runs_during(call: Callable[[], object]) -> bool:
    """Return whether another thread runs while `call` repeats."""
    go, done = threading.Event(), threading.Event()

    def other() -> None:
        go.wait()
        done.set()

    thread = threading.Thread(target=other)
    thread.start()
    go.set()
    for _ in range(ATTEMPTS):
        call()
        if done.is_set():
            break
    ran = done.is_set()
    thread.join()
    return ran


def code_of(call: Callable[[], object]) -> str:
    """Return the code of the `PdfError` that `call` raises, or `none`."""
    try:
        call()
    except starlightpdf.PdfError as error:
        return error.code
    return "none"


def started(call: Callable[[], object]) -> tuple[threading.Thread, list[str]]:
    """Start `call` on a thread; the list gets its `code_of`."""
    codes: list[str] = []
    thread = threading.Thread(target=lambda: codes.append(code_of(call)), daemon=True)
    thread.start()
    return thread, codes


class Blocking:
    """A file object over `data` whose first read once `armed` waits `BLOCK` s."""

    def __init__(self, data: bytes) -> None:
        """Start unarmed."""
        self.file = io.BytesIO(data)
        self.armed = False
        self.entered = threading.Event()

    def read(self, size: int = -1, /) -> bytes:
        """Read up to `size` bytes."""
        if self.armed and not self.entered.is_set():
            self.entered.set()
            time.sleep(BLOCK)
        return self.file.read(size)

    def seek(self, offset: int, whence: int = 0, /) -> int:
        """Move to `offset` from `whence`."""
        return self.file.seek(offset, whence)

    def seekable(self) -> bool:
        """Return true."""
        return True


def described(annotation: starlightpdf.Annotation) -> str:
    """Return `annotation`'s kind and rectangle."""
    info = annotation.info
    return f"{info.kind} {info.x:g} {info.y:g} {info.width:g} {info.height:g}"


def take_twice(path: pathlib.Path, *, blocks: bool) -> str:
    """Take page 0's first annotation of `path`, from a file object, on two threads.

    Each uses a cursor of its own. With `blocks`, the second takes it while the first
    waits in its read. Returns whether that read was entered as asked, each
    annotation, and whether both came within `TAKE_LIMIT` s.
    """
    # A thread waiting for the GIL gets it at the holder's next release.
    sys.setswitchinterval(1e-6)
    reader = Blocking(path.read_bytes())
    page = starlightpdf.Document.open(starlightpdf.Source.from_reader(reader)).page(
        index=0
    )
    cursors = [page.annotations, page.annotations]
    first: list[str] = []
    reader.armed = blocks
    start = time.monotonic()
    thread = threading.Thread(
        target=lambda: first.append(described(next(cursors[0]))), daemon=True
    )
    thread.start()
    if blocks:
        reader.entered.wait(TAKE_LIMIT)
    second = described(next(cursors[1]))
    thread.join(max(0, TAKE_LIMIT - (time.monotonic() - start)))
    late = time.monotonic() - start >= TAKE_LIMIT
    lines = [reader.entered.is_set() == blocks, *first, second, not late]
    return "".join(f"{line}\n" for line in lines)


def writes() -> dict[str, Write]:
    """Each of `WRITES` on a document of its own; `stream_data` takes no progress."""
    document = opened(BLANK)
    rendered = opened(BLANK)
    page = rendered.page(index=0)
    streams = opened(STREAMS)
    return {
        "save": document.save,
        "render": page.render,
        "stream_data": lambda sink, _progress: streams.stream_data(sink, STREAM),
    }


def alone(write: Write) -> bytes:
    """Return the output of `write` on a fresh sink."""
    sink = starlightpdf.Sink.in_memory()
    write(sink, None)
    return sink.take_bytes()


class Hold:
    """Stops its first caller until released, at most `HANG_GUARD` seconds."""

    def __init__(self) -> None:
        """Make a hold not yet entered."""
        self.entered = threading.Event()
        self.released = threading.Event()

    def __call__(self) -> None:
        """Stop here if first."""
        if not self.entered.is_set():
            self.entered.set()
            self.released.wait(HANG_GUARD)

    def progress(self, _done: int, _total: int) -> bool:
        """Stop here if first, then go on."""
        self()
        return True


class Shared(NamedTuple):
    """A sink for two calls, and how to see what they wrote."""

    sink: starlightpdf.Sink
    # The first call's progress: the hold, unless the sink's callable holds.
    progress: Progress | None
    # What the sink's target shows during a call.
    during: Callable[[], object]
    # What the sink holds after a call, taken out.
    taken: Callable[[], bytes]


class Threads(unittest.TestCase):
    """Threads, the GIL and callbacks."""

    def assert_both_take(
        self, path: pathlib.Path, expected: str, *, blocks: bool
    ) -> None:
        """`take_twice` on `path` gives `expected` twice, in a child that may hang."""
        flags = ["-W", "error", "-X", "dev", "-bb"]
        args = [sys.executable, *flags, __file__, str(path), *(["block"] * blocks)]
        try:
            child = subprocess.run(  # noqa: S603 arguments are this file's
                args,
                capture_output=True,
                text=True,
                timeout=TAKE_LIMIT + START_UP,
                check=False,
            )
        except subprocess.TimeoutExpired:
            self.fail("hung")
        self.assertEqual(
            (child.returncode, child.stdout),
            (0, f"True\n{expected}\n{expected}\nTrue\n"),
            child.stderr,
        )

    def test_two_threads_each_take_first_annotation(self) -> None:
        """Two threads each get the first annotation through a cursor of their own."""
        self.assert_both_take(ANNOTATED, ANNOTATED_LINK, blocks=False)

    def test_two_threads_take_annotation_through_rebuild_while_read_blocks(
        self,
    ) -> None:
        """So, while the first waits in a read of the file's rebuild.

        ISO 32000-2:2020, 7.5.4: the annotation's table entry is wrong.
        """
        self.assert_both_take(REBUILT, REBUILT_NOTE, blocks=True)

    def test_another_thread_runs_during_each_call(self) -> None:
        """Each call into the core releases the GIL."""
        self.addCleanup(sys.setswitchinterval, sys.getswitchinterval())
        sys.setswitchinterval(1e6)
        blank = BLANK.read_bytes()
        document = opened(BLANK)
        page = document.page(index=0)
        markless = opened(MARKLESS)
        streams = opened(STREAMS)
        image = starlightpdf.Source.from_bytes(bytes=IMAGE.read_bytes())
        calls: dict[str, Callable[[], object]] = {
            "open": lambda: starlightpdf.Document.open(
                starlightpdf.Source.from_bytes(bytes=blank)
            ),
            "render": lambda: page.render(starlightpdf.Sink.in_memory()),
            "save": lambda: document.save(starlightpdf.Sink.in_memory()),
            "apply_redactions": markless.apply_redactions,
            "page_count": lambda: document.page_count,
            "stream_data": lambda: streams.stream_data(
                starlightpdf.Sink.in_memory(), STREAM
            ),
            "image_frames": lambda: code_of(lambda: starlightpdf.image_frames(image)),
        }
        blocked = [name for name, call in calls.items() if not runs_during(call)]
        self.assertFalse(blocked)

    def test_callback_exceptions_surface_from_each_call(self) -> None:
        """What a sink or progress callback raises, the call raises."""
        raised = ValueError("callback")

        def append(_chunk: bytes) -> None:
            raise raised

        def progress(_done: int, _total: int) -> bool:
            raise raised

        page = opened(BLANK).page(index=0)
        marked = opened(MARKLESS)
        marked.page(index=0).add_annotation(
            None, kind="Redact", x=10, y=20, width=50, height=30
        )
        streams = opened(STREAMS)
        calls: list[Callable[[], object]] = [
            lambda: page.render(starlightpdf.Sink.from_append(append)),
            lambda: marked.apply_redactions(progress),
            lambda: streams.stream_data(starlightpdf.Sink.from_append(append), STREAM),
        ]
        for call in calls:
            with self.assertRaises(ValueError) as caught:
                call()
            self.assertIs(caught.exception, raised)

    def test_close_from_another_thread_fails_later_calls(self) -> None:
        """A close during a render fails later calls on the document and its pages."""
        document = opened(BLANK)
        page = document.page(index=0)
        closers: list[threading.Thread] = []

        def append(_chunk: bytes) -> None:
            if not closers:
                closers.append(threading.Thread(target=document.close))
                closers[0].start()
                closers[0].join(HANG_GUARD)

        during = code_of(lambda: page.render(starlightpdf.Sink.from_append(append)))
        finished = {"none", "DocumentClosed"}
        self.assertIn(during, finished)
        self.assertEqual(len(closers), 1)
        self.assertFalse(closers[0].is_alive())
        calls: list[Callable[[], object]] = [
            lambda: document.page_count,
            lambda: document.page(index=0),
            lambda: document.save(starlightpdf.Sink.in_memory()),
            lambda: page.render(starlightpdf.Sink.in_memory()),
            lambda: page.rotation,
            page.boundary,
        ]
        codes = [code_of(call) for call in calls]
        expected = ["DocumentClosed"] * len(calls)
        self.assertEqual(codes, expected)

    def assert_busy(
        self, firsts: tuple[str, ...], made: Callable[[Hold], Shared]
    ) -> None:
        """Per pair of `firsts` and `WRITES`, a call on a sink in use fails `Busy`.

        It writes nothing; the call in use leaves its complete output, and a later call
        works.
        """
        for first, second in itertools.product(firsts, WRITES):
            with self.subTest(first=first, second=second):
                hold = Hold()
                self.assert_pair_busy(hold, made(hold), first, second)

    def assert_pair_busy(
        self, hold: Hold, shared: Shared, first: str, second: str
    ) -> None:
        """`second` on `shared` fails `Busy` while `first` on it waits in `hold`."""
        held, refused = writes()[first], writes()[second]
        held_thread, held_codes = started(lambda: held(shared.sink, shared.progress))
        try:
            entered = hold.entered.wait(HANG_GUARD)
            before = shared.during()
            refused_thread, refused_codes = started(lambda: refused(shared.sink, None))
            refused_thread.join(HANG_GUARD)
            after = shared.during()
        finally:
            hold.released.set()
            held_thread.join(HANG_GUARD)
        busy, succeeded = ["Busy"], ["none"]
        self.assertTrue(entered)
        self.assertEqual(refused_codes, busy)
        self.assertEqual(after, before)
        self.assertEqual(held_codes, succeeded)
        self.assertEqual(shared.taken(), alone(writes()[first]))
        self.assertEqual(code_of(lambda: refused(shared.sink, None)), "none")
        self.assertEqual(shared.taken(), alone(writes()[second]))

    def test_file_sink_in_use_fails_busy(self) -> None:
        """A call on a file sink in use fails `Busy` and leaves the file as it was."""
        with tempfile.TemporaryDirectory() as directory:
            path = pathlib.Path(directory) / "out.bin"

            def made(hold: Hold) -> Shared:
                path.write_bytes(BEFORE)
                sink = starlightpdf.Sink.from_file(path)
                return Shared(sink, hold.progress, path.read_bytes, path.read_bytes)

            self.assert_busy(PROGRESSING, made)

    def test_memory_sink_in_use_fails_busy(self) -> None:
        """A call on a memory sink in use fails `Busy` and appends nothing."""

        def made(hold: Hold) -> Shared:
            sink = starlightpdf.Sink.in_memory()
            return Shared(sink, hold.progress, lambda: None, sink.take_bytes)

        self.assert_busy(PROGRESSING, made)

    def test_append_sink_in_use_fails_busy(self) -> None:
        """A call on an append sink in use fails `Busy`, giving its callable nothing."""

        def made(hold: Hold) -> Shared:
            chunks: list[bytes] = []

            def append(chunk: bytes) -> None:
                chunks.append(chunk)
                hold()

            def taken() -> bytes:
                whole = b"".join(chunks)
                chunks.clear()
                return whole

            sink = starlightpdf.Sink.from_append(append)
            return Shared(sink, None, lambda: len(chunks), taken)

        self.assert_busy(WRITES, made)


if __name__ == "__main__":
    sys.stdout.write(take_twice(pathlib.Path(sys.argv[1]), blocks="block" in sys.argv))
