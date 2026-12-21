"""Peak resident memory of work on a 1 GiB file read through a file object."""

import bisect
import itertools
import struct
import subprocess
import sys
import unittest
from collections.abc import Callable
from typing import cast

import starlightpdf

if sys.platform == "win32":
    import ctypes
    from ctypes import wintypes

    # `PROCESS_MEMORY_COUNTERS`: two DWORDs, then eight SIZE_Ts, the first the peak.
    PEAK = 8 // ctypes.sizeof(ctypes.c_size_t)
    Counters = ctypes.c_size_t * (PEAK + 8)

    def peak() -> int:
        """Return the process's peak working set in bytes."""
        kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
        current = kernel32.GetCurrentProcess
        current.argtypes = ()
        current.restype = wintypes.HANDLE
        info = kernel32.K32GetProcessMemoryInfo
        info.argtypes = (wintypes.HANDLE, ctypes.c_void_p, wintypes.DWORD)
        info.restype = wintypes.BOOL
        counters = Counters()
        process = cast("int", current())
        size = ctypes.sizeof(counters)
        if not cast("int", info(process, ctypes.addressof(counters), size)):
            raise ctypes.WinError(ctypes.get_last_error())
        return counters[PEAK]

elif sys.platform == "darwin":
    import resource

    def peak() -> int:
        """Return the process's peak resident memory in bytes."""
        return resource.getrusage(resource.RUSAGE_SELF).ru_maxrss

else:
    import pathlib

    def peak() -> int:
        """Return the process's peak resident memory in bytes."""
        # Linux keeps `ru_maxrss` across exec; `VmHWM` starts afresh.
        status = pathlib.Path("/proc/self/status").read_text().splitlines()
        hwm = next(line for line in status if line.startswith("VmHWM:"))
        return int(hwm.split()[1]) << 10


SIZE = 1 << 30
# Zeros of each stream but the last.
LARGE = 1 << 28
# Most a stored block holds, and its bytes when full (RFC 1951, 3.2.4).
BLOCK = 0xFFFF
FULL = BLOCK + 5
# Most the work may raise peak resident memory.
BOUND = 64 << 20
# Seconds before a child counts as hung.
HANG_GUARD = 300
# Bytes, or a run of that many zeros.
Part = bytes | int


def length(part: Part) -> int:
    """Return the bytes of `part`."""
    return part if isinstance(part, int) else len(part)


def header(last: int, size: int) -> bytes:
    """Return a stored block's header (RFC 1951, 3.2.4)."""
    return struct.pack("<BHH", last, size, size ^ 0xFFFF)


def flate(zeros: int) -> list[Part]:
    """Return zlib data of `zeros` zeros in stored blocks (RFC 1950)."""
    blocks, rest = divmod(zeros, BLOCK)
    # Adler-32 of zeros: A stays 1, B counts them (RFC 1950, 8.2).
    adler = (zeros % 65521) << 16 | 1
    full: list[Part] = [header(0, BLOCK), BLOCK]
    return [
        b"\x78\x01",
        *full * blocks,
        header(1, rest),
        rest,
        adler.to_bytes(4, "big"),
    ]


def built(pad: int, last: int) -> tuple[list[Part], int]:
    """Return a file's parts and its streams' bytes.

    `pad` spaces follow its header; its last stream holds `last` zeros.
    """
    parts: list[Part] = [b"%PDF-2.0\n" + b" " * pad]
    offsets: list[int] = []
    streams = 0
    for number, zeros in enumerate((LARGE, LARGE, LARGE, last), 1):
        data = flate(zeros)
        stored = sum(map(length, data))
        streams += stored
        offsets.append(sum(map(length, parts)))
        head = b"%d 0 obj\n<< /Filter /FlateDecode /Length %d >>\nstream\n"
        parts += [head % (number, stored), *data, b"\nendstream\nendobj\n"]
    for text in (
        b"<< /Type /Catalog /Pages 6 0 R >>",
        b"<< /Type /Pages /Kids [7 0 R] /Count 1 /MediaBox [0 0 612 792] >>",
        b"<< /Type /Page /Parent 6 0 R /Contents [1 0 R 2 0 R 3 0 R 4 0 R] >>",
    ):
        offsets.append(sum(map(length, parts)))
        parts.append(b"%d 0 obj\n%b\nendobj\n" % (len(offsets), text))
    xref = sum(map(length, parts))
    parts += [
        b"xref\n0 8\n0000000000 65535 f\r\n",
        *(b"%010d 00000 n\r\n" % offset for offset in offsets),
        b"trailer\n<< /Root 5 0 R /Size 8 >>\nstartxref\n%d\n%%%%EOF\n" % xref,
    ]
    return parts, streams


def large() -> tuple[list[Part], int]:
    """Return the parts of a file of `SIZE` bytes, and its streams' bytes."""
    pad, last = 0, LARGE
    while True:
        parts, streams = built(pad, last)
        size = sum(map(length, parts))
        if size == SIZE:
            return parts, streams
        # Resize the last stream and the padding to take up the difference.
        blocks, rest = divmod(SIZE - size + pad + last + last // BLOCK * 5, FULL)
        last = blocks * BLOCK + min(rest, BLOCK - 1)
        pad = rest - min(rest, BLOCK - 1)


class Large:
    """A file object making the bytes of `parts` on demand."""

    def __init__(self, parts: list[Part]) -> None:
        """Start at 0."""
        self.parts = [part for part in parts if length(part)]
        self.starts = list(itertools.accumulate(map(length, self.parts), initial=0))
        self.at = 0

    def read(self, size: int, /) -> bytes:
        """Read up to `size` bytes."""
        out = bytearray()
        while len(out) < size and self.at < self.starts[-1]:
            index = bisect.bisect_right(self.starts, self.at) - 1
            part, within = self.parts[index], self.at - self.starts[index]
            count = min(length(part) - within, size - len(out))
            out += bytes(count) if isinstance(part, int) else part[within:][:count]
            self.at += count
        return bytes(out)

    def seek(self, offset: int, whence: int = 0, /) -> int:
        """Move to `offset` from `whence`."""
        self.at = (0, self.at, self.starts[-1])[whence] + offset
        return self.at

    def seekable(self) -> bool:
        """Return true."""
        return True


def saved(document: starlightpdf.Document) -> int:
    """Rotate page 0 by 90 and save to a sink that drops the bytes; return them."""
    total = [0]

    def append(chunk: bytes) -> None:
        total[0] += len(chunk)

    document.page(index=0).rotate_by(degrees=90)
    document.save(starlightpdf.Sink.from_append(append))
    return total[0]


WORKS: dict[str, Callable[[starlightpdf.Document], int]] = {
    "count": lambda document: document.page_count,
    "save": saved,
}


class Memory(unittest.TestCase):
    """Peak resident memory of work on a 1 GiB file read through a file object."""

    def rise_and_result(self, work: str) -> tuple[int, int]:
        """Return the rise of peak memory over `work` in a child, and its result."""
        args = [sys.executable, "-W", "error", "-X", "dev", "-bb", __file__, work]
        child = subprocess.run(  # noqa: S603 arguments are this file's
            args, capture_output=True, text=True, timeout=HANG_GUARD, check=False
        )
        self.assertEqual(child.returncode, 0, child.stderr)
        rise, result = (int(word) for word in child.stdout.split())
        return rise, result

    def test_page_count_of_large_file(self) -> None:
        """Counting the pages raises peak resident memory by at most `BOUND`."""
        rise, pages = self.rise_and_result("count")
        self.assertLessEqual(rise, BOUND)
        self.assertEqual(pages, 1)

    def test_rotate_and_save_large_file(self) -> None:
        """Rotating page 0 and saving raises peak resident memory by at most `BOUND`.

        The save holds every stream.
        """
        rise, appended = self.rise_and_result("save")
        self.assertLessEqual(rise, BOUND)
        self.assertGreaterEqual(appended, large()[1])


if __name__ == "__main__":
    reader = Large(large()[0])
    before = peak()
    result = WORKS[sys.argv[1]](
        starlightpdf.Document.open(starlightpdf.Source.from_reader(reader))
    )
    sys.stdout.write(f"{peak() - before} {result}\n")
