"""`unittest discover`; prints a `test <id> ... ok|FAILED|ignored` line per test."""

import os
import sys
import unittest

if sys.version_info < (3, 12):
    from typing import TypeVar

    F = TypeVar("F")

    def override(f: F) -> F:
        """Return `f`, as Python 3.12's `typing.override`."""
        return f

else:
    from typing import override


class Result(unittest.TextTestResult):
    """Writes each test's line when it ends."""

    def counts(self) -> tuple[int, int]:
        """Return the failed and the skipped so far."""
        bad = len(self.failures) + len(self.errors) + len(self.unexpectedSuccesses)
        return bad, len(self.skipped)

    @override
    def startTest(self, test: unittest.TestCase) -> None:
        """Note the counts before the test."""
        super().startTest(test)
        self.before = self.counts()

    @override
    def stopTest(self, test: unittest.TestCase) -> None:
        """Write the test's line in one write, ending in LF on every system."""
        super().stopTest(test)
        bad, skipped = self.counts()
        if bad > self.before[0]:
            status = "FAILED"
        elif skipped > self.before[1]:
            status = "ignored"
        else:
            status = "ok"
        os.write(OUT, f"test {test.id()} ... {status}\n".encode())


class Runner(unittest.TextTestRunner):
    """Runs tests with `Result`."""

    @override
    def _makeResult(self) -> unittest.TextTestResult:
        return Result(self.stream, self.descriptions, self.verbosity)


# Result lines keep the original standard output; all else goes to standard error.
OUT = os.dup(1)
os.dup2(2, 1)
unittest.main(
    module=None,
    argv=[sys.argv[0], "discover", *sys.argv[1:]],
    testRunner=Runner,
    verbosity=0,
)
