"""The assertion lines a diff removes."""

import re
from collections import Counter

SPACE = " \t\n\v\f\r"
STRING = re.compile(r'"(?:[^"\\]|\\.)*"|\'(?:[^\'\\]|\\.)*\'', re.DOTALL)
FILE = re.compile(r"(?:--- a|\+\+\+ b)/")
CALL = re.compile(r"(?:^|[^A-Za-z0-9_])(?:assert[A-Za-z0-9_.]*!?|expect)[ \t\v\f\r]*\(")
START = re.compile(r"(?:assert[A-Za-z0-9_]*|expect)[ \t\v\f\r]")
FLAG = re.compile(
    r"(?:^|[^A-Za-z0-9_])(?:good=0|failed=1)(?:[^A-Za-z0-9_]|$)", re.DOTALL
)
QUOTE = re.compile(r"[\"']")


class Scan:
    """The state of the scan after a line.

    Assertion: a line with a call or macro named assert* or expect, or whose first word
    is expect or starts with assert, and the lines after while its brackets outside
    closed strings or outside all strings, or a string (in .rs, "..."), stay open, a
    line ends in a backslash or the next starts with "."; a line, not a comment, setting
    good=0 or failed=1; a .tsv row, not blank or a comment.
    """

    def __init__(self) -> None:
        """Begin outside any assertion."""
        self.file = ""
        # By brackets outside closed strings alone: those open, and whether the line was
        # one and continued.
        self.brackets = 0
        self.was = False
        self.continued = False
        # By either way: brackets outside all strings, the open string's quote, and the
        # same.
        self.outside = 0
        self.quote = ""
        self.either = False
        self.either_continued = False

    def open(self, file: str) -> None:
        """Begin FILE."""
        self.file = file

    def reset(self) -> None:
        """Close every bracket and string, as a file's diff begins."""
        self.brackets = self.outside = 0
        self.quote = ""

    def bare(self, text: str) -> str:
        """TEXT without closed strings (in .rs, without apostrophes)."""
        text = STRING.sub("", text)
        return text.replace("'", "") if self.file.endswith(".rs") else text

    def line(self, text: str) -> bool:
        """Whether the next line, TEXT, is of an assertion."""
        start = text.lstrip(SPACE)
        dot = start.startswith(".")
        one = bool(self.brackets or self.continued or (self.was and dot))
        either = bool(
            self.outside
            or self.brackets
            or self.quote
            or self.either_continued
            or (self.either and dot)
        )
        rest = text
        if not one:
            call = CALL.search(text)
            if call:
                rest = text[call.start() :]
            one = bool(call or START.match(start))
        if one:
            self.brackets = opened(self.brackets, self.bare(rest))
        if one or either:
            left = self.bare(self.quote + (text if either else rest))
            self.outside = opened(self.outside, QUOTE.split(left, maxsplit=1)[0])
            quote = QUOTE.search(self.bare(self.quote + text))
            self.quote = quote[0] if quote else ""
        self.was = one or self.flagged(text, start)
        self.continued = self.was and text.endswith("\\")
        self.either = either or self.was
        self.either_continued = self.either and text.endswith("\\")
        return self.either

    def flagged(self, text: str, start: str) -> bool:
        """Whether TEXT, unindented START, is a .tsv row or fails a shell test."""
        if self.file.endswith(".tsv"):
            return bool(start) and not text.startswith("#")
        return not start.startswith("#") and bool(FLAG.search(text))


def opened(count: int, text: str) -> int:
    """COUNT plus the brackets TEXT opens, at least 0."""
    opens = sum(map(text.count, "([{"))
    return max(0, count + opens - sum(map(text.count, "])}")))


def removed(diff: list[str]) -> list[tuple[str, str]]:
    """List each assertion line DIFF removes, by file, without outer whitespace.

    DIFF holds whole files. A line added again, leading whitespace aside, is not listed.
    """
    scan = Scan()
    added: Counter[tuple[str, str]] = Counter()
    gone: list[tuple[str, str]] = []
    header = False
    for line in diff:
        if line.startswith("diff --git "):
            header = True
            scan.reset()
        if header:
            if FILE.match(line):
                scan.open(line[6:].removesuffix("\t"))
            header = not line.startswith("@@ ")
            continue
        entry = (scan.file, line[1:].lstrip(SPACE))
        if line.startswith("+"):
            added[entry] += 1
        elif scan.line(line[1:]) and line.startswith("-"):
            gone.append(entry)
    found = []
    for file, text in gone:
        if added[file, text] > 0:
            added[file, text] -= 1
        elif text.rstrip(SPACE):
            found.append((file, text.rstrip(SPACE)))
    return found
