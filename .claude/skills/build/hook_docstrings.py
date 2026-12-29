"""The docstrings of a Python file, one that does not parse included."""

import re

TOKEN = re.compile(
    r"([ \t\f]+|\\\r?\n|#[^\n]*)|(\n)"
    r"|((?i:([rubf]{0,2})(\"\"\"(?:\\.|[^\\])*?\"\"\"|'''(?:\\.|[^\\])*?'''"
    r"|\"(?:\\.|[^\"\\\n])*\"|'(?:\\.|[^'\\\n])*')))"
    r"|([(\[{])|([)\]}])|(\w+)|(.)",
    re.ASCII | re.DOTALL,
)


class Scan:
    """The logical line being read.

    It is a docstring if a string alone, first in a module or after a def or class
    header.
    """

    def __init__(self) -> None:
        """Begin where a module's docstring may stand."""
        self.wanted = True
        self.header = False
        self.colon = False
        self.tokens = 0
        self.string = range(0)

    def text(self, prefix: str, start: int, end: int) -> None:
        """Pass a string with PREFIX in the lines START to END."""
        first = not self.tokens
        self.next()
        if first and self.wanted and not re.search("[bf]", prefix, re.IGNORECASE):
            self.string = range(start, end + 1)

    def next(self) -> None:
        """Pass a token."""
        self.tokens += 1
        self.colon = False
        self.string = range(0)

    def end(self) -> range:
        """End the line; the lines of its docstring."""
        found = self.string
        if self.tokens:
            self.wanted, self.header, self.colon = self.colon, False, False
            self.tokens = 0
            self.string = range(0)
        return found


def docstrings(text: str) -> set[int]:
    """Return the numbers of the lines of TEXT in docstrings."""
    found: set[int] = set()
    scan = Scan()
    number = 1
    depth = 0
    for token in TOKEN.finditer(f"{text}\n"):
        blank, line, string, prefix, _, opened, closed, word, other = token.groups()
        start = number
        number += token[0].count("\n")
        if line and not depth:
            found.update(scan.end())
        if blank or line:
            continue
        if string:
            scan.text(prefix or "", start, number)
            continue
        first = not scan.tokens
        scan.next()
        depth = max(0, depth + bool(opened) - bool(closed))
        if first and str(word) in ("def", "class", "async"):
            scan.header = True
        scan.colon = str(other) == ":" and scan.header
    return found
