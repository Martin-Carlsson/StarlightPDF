"""Threads, the GIL and callbacks."""

import itertools
import pathlib
import sys
import tempfile
import threading
import unittest
from collections.abc import Callable
from typing import NamedTuple

import starlightpdf

CORPUS = pathlib.Path(__file__).resolve().parents[3] / "tests" / "corpus"
BLANK = CORPUS / "render" / "output-blank.pdf"
MARKLESS = CORPUS / "redact" / "no-marks.pdf"
STREAMS = CORPUS / "streams" / "filters.pdf"
# Object 3 of `STREAMS` is a stream.
STREAM = starlightpdf.ObjectId(3, 0)
# Calls a thread may need before another gets the GIL.
ATTEMPTS = 10_000
# Seconds before a close or a call counts as hung.
HANG_GUARD = 60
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

    def test_another_thread_runs_during_each_call(self) -> None:
        """Each call into the core releases the GIL."""
        self.addCleanup(sys.setswitchinterval, sys.getswitchinterval())
        sys.setswitchinterval(1e6)
        blank = BLANK.read_bytes()
        document = opened(BLANK)
        page = document.page(index=0)
        markless = opened(MARKLESS)
        streams = opened(STREAMS)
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
