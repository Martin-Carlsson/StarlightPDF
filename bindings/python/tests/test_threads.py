"""Threads, the GIL and callbacks."""

import pathlib
import sys
import threading
import unittest
from collections.abc import Callable

import starlightpdf

CORPUS = pathlib.Path(__file__).resolve().parents[3] / "tests" / "corpus"
BLANK = CORPUS / "render" / "output-blank.pdf"
MARKLESS = CORPUS / "redact" / "no-marks.pdf"
STREAMS = CORPUS / "streams" / "filters.pdf"
# Object 3 of `STREAMS` is a stream.
STREAM = starlightpdf.ObjectId(3, 0)
# Calls a thread may need before another gets the GIL.
ATTEMPTS = 10_000
# Seconds before a close counts as hung.
HANG_GUARD = 60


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
