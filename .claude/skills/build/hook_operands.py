"""The operands and alternatives a line of code can be tried without.

Chains of && and || (a group, a ; or, but in shell, a , = or => ends one), and
alternatives split at | in a string's extended regular expression, a shell case pattern
or a Rust match arm's patterns.
"""

import re
import sys
from dataclasses import dataclass, field

SPACE = frozenset(" \t\n\r\f\v")
SPACES = "".join(sorted(SPACE))
SLASHES = re.compile(r"\.(?:rs|[cm]?[jt]sx?)$")
RAW = re.compile(r'(b?r(#*)")')
CHARACTER = re.compile(r"'(?:\\.[^']*|[^'\\])'")
LET = re.compile(r"(?:\bif|\bwhile|&&|\|\|)\s+let\b", re.ASCII)
KEYWORDS = re.compile(
    r"((?:(?:if|elif|while|until|then|do|else|return|match)\s+)+)", re.ASCII
)
GUARD = re.compile(r"(.*\sif\s+)", re.ASCII)
MOVE = re.compile(r"\bmove$", re.ASCII)
OPERAND_END = re.compile(r"[\w)\]}\"'?#]", re.ASCII)
PATTERN = re.compile(
    r"(\s*\(?)([^\s()|;&<>\\]+(?:\s*\|\s*[^\s()|;&<>\\]+)+)\)", re.ASCII
)
ARM = re.compile(r"(\s*)(.*?)\s*=>", re.ASCII)
GROUP = re.compile(r"\?(?:[:=!>]|<[=!]|P?<\w+>)", re.ASCII)
REGEX = re.compile(
    r"\bgrep\s+(?:-\S+\s+)*-[a-zA-Z]*[EP]|\begrep\b|\bsed\s+(?:-\S+\s+)*-[a-zA-Z]*[Er]"
    r"|\b(?:awk|rg)\b|\bRegex(?:Builder)?::new\b|\bre\.\w+\(|\bRegExp\b",
    re.ASCII,
)
CLOSES = {")": "(", "]": "[", "}": "{"}

Pair = tuple[str, str]


def operands(file: str, line: str) -> list[Pair]:
    """Each operand of LINE of FILE that can be left out, and the line without it."""
    # A frame or two a nested bracket.
    sys.setrecursionlimit(max(sys.getrecursionlimit(), 1000 + 3 * len(line)))
    return Line(file, line).operands()


@dataclass
class Part:
    """A part of a regular expression.

    Its start, its bars and whether it holds an unmatched parenthesis.
    """

    start: int
    bars: list[int] = field(default_factory=list)
    broken: bool = False


class Line:
    """A line of code."""

    def __init__(self, file: str, line: str) -> None:
        """Find the strings, the comment and the brackets of LINE of FILE."""
        self.rust = file.endswith(".rs")
        self.shell = file.endswith(".sh")
        self.slashes = bool(SLASHES.search(file))
        self.line = line
        # The line with string contents masked; where code ends, a comment begins; the
        # quotes of each string.
        self.masked = line
        self.end = len(line)
        self.strings: list[tuple[int, int]] = []
        self.mask()
        # Each open bracket's match, or the end for one not closed; the closing brackets
        # without one.
        self.mate: dict[int, int] = {}
        self.walls: set[int] = set()
        self.unclosed: set[int] = set()
        self.pair()
        # A Rust let chain, whose = ends no operand.
        self.let = self.rust and bool(LET.search(self.masked))
        self.found: list[Pair] = []
        self.seen: set[str] = set()

    def mask(self) -> None:
        """Mask the strings and find the comment."""
        at = 0
        while at < self.end:
            if self.comments(at):
                self.end = at
                return
            string = self.string(at)
            if string:
                start, end = string
                if end < len(self.line):
                    self.strings.append((start, end))
                inside = "x" * (end - start - 1)
                self.masked = self.masked[: start + 1] + inside + self.masked[end:]
                at = end
            at += 1

    def comments(self, at: int) -> bool:
        """Whether a comment begins at AT."""
        if self.slashes:
            return self.line.startswith("//", at)
        return self.line[at] == "#" and (at == 0 or self.line[at - 1] in SPACE)

    def string(self, at: int) -> tuple[int, int] | None:
        """Return the places of the quotes of the string beginning at AT.

        The end of the line, or past it, stands for a quote missing.
        """
        quote = self.line[at]
        before = self.line[at - 1] if at else " "
        if self.rust and not re.match(r"\w", before, re.ASCII):
            raw = RAW.match(self.line, at)
            if raw:
                start = at + len(raw[1]) - 1
                end = self.line.find(f'"{raw[2]}', start + 1)
                return start, len(self.line) if end < 0 else end
        if quote == '"' or (quote == "'" and not self.rust):
            end = at + 1
            escapes = not (self.shell and quote == "'")
            while end < len(self.line) and self.line[end] != quote:
                end += 2 if escapes and self.line[end] == "\\" else 1
            return at, end
        character = CHARACTER.match(self.line, at)
        return (at, character.end() - 1) if character else None

    def pair(self) -> None:
        """Match the brackets."""
        opened: list[int] = []
        for at, char in enumerate(self.masked[: self.end]):
            if char in CLOSES.values():
                opened.append(at)
            elif char in CLOSES:
                if opened and self.masked[opened[-1]] == CLOSES[char]:
                    self.mate[opened.pop()] = at
                else:
                    self.walls.add(at)
        self.unclosed = set(opened)
        self.mate.update(dict.fromkeys(opened, self.end))

    def operands(self) -> list[Pair]:
        """Each operand that can be left out, and the line without it."""
        self.level(0, self.end)
        if self.shell and (pattern := PATTERN.match(self.masked)):
            self.bars(*pattern.span(2))
        if self.rust and (arm := ARM.match(self.masked)):
            start, end = arm.span(2)
            if guard := re.search(r"\sif\s", self.masked[start:end], re.ASCII):
                end = start + guard.start()
            # Not where a bracket spans the end.
            if not any(at < end <= mate for at, mate in self.mate.items()) and not any(
                at < end for at in self.walls
            ):
                self.bars(start, end)
        if REGEX.search(self.line[: self.end]):
            for start, end in self.strings:
                if start < self.end:
                    self.alternatives(start + 1, end, group=False)
        return self.found

    def leave(self, start: int, end: int, operand: str) -> None:
        """Record the line without [START, END), which leaves out OPERAND."""
        left = self.line[:start] + self.line[end:]
        if left.strip(SPACES) and left != self.line and left not in self.seen:
            self.seen.add(left)
            self.found.append((operand, left))

    def trim(self, start: int, end: int) -> tuple[int, int]:
        """[START, END) without its outer whitespace."""
        while start < end and self.masked[start] in SPACE:
            start += 1
        while end > start and self.masked[end - 1] in SPACE:
            end -= 1
        return start, end

    def chain(self, start: int, end: int, length: int, operators: list[int]) -> None:
        """Leave out each operand of [START, END), alone with its operator.

        They are split at the operators of LENGTH at OPERATORS.
        """
        starts = [start, *(at + length for at in operators)]
        spans = [
            self.trim(*span) for span in zip(starts, [*operators, end], strict=True)
        ]
        # Keywords before the first operand, or the pattern and if before a match guard.
        first, last = spans[0]
        head = self.masked[first:last]
        words = KEYWORDS.match(head) or (GUARD.match(head) if self.rust else None)
        if words:
            spans[0] = (first + words.end(), last)
        full = [i for i, (first, last) in enumerate(spans) if first < last]
        # Outside shell, && binds tighter than ||: no cut in a chain of both.
        kinds = {self.masked[at : at + length] for at in operators}
        if (not self.shell and len(kinds) > 1) or not whole(full, len(spans)):
            return
        for i in full:
            operand = self.line[spans[i][0] : spans[i][1]]
            if i:
                self.leave(spans[i - 1][1], spans[i][1], operand)
            else:
                self.leave(spans[0][0], spans[1][0], operand)

    def level(self, start: int, end: int) -> None:
        """Leave out the operands in [START, END), each nested group on its own."""
        at = chained = operand = start
        operators: list[int] = []
        while at < end:
            if at in self.mate:
                close = self.mate[at]
                self.level(at + 1, close)
                block = self.block(operand, at)
                if at in self.unclosed or block:
                    # Not where an operand runs on past the line.
                    if at not in self.unclosed or self.masked[at] == "{":
                        self.chain(chained, at, 2, operators)
                    operators = []
                    chained = operand = close + 1
                at = close + 1
            elif width := self.ends(at):
                self.chain(chained, at, 2, operators)
                operators = []
                at = chained = operand = at + width
            elif self.operator(at):
                operators.append(at)
                at = operand = at + 2
            else:
                at += 1
        self.chain(chained, end, 2, operators)

    def block(self, operand: int, at: int) -> bool:
        """Whether the bracket at AT begins a block after the operand from OPERAND."""
        return (
            self.masked[at] == "{"
            and self.masked[max(at - 1, 0)] in SPACE
            and bool(self.masked[operand:at].strip(SPACES))
        )

    def ends(self, at: int) -> int:
        """Return the width of what ends a chain at AT; 0 if nothing."""
        width = 0
        if at in self.walls or self.masked[at] == ";":
            width = 1
        if self.rust and self.masked[at] == "|":
            width = self.parameters(at) or width
        if not self.shell:
            if self.masked[at] == "," or self.assigns(at):
                width = 1
            if self.masked.startswith("=>", at):
                width = 2
        return width

    def parameters(self, at: int) -> int:
        """Return the width of the Rust closure parameters at the bar AT, if any."""
        before = self.masked[:at].rstrip(SPACES)
        begins = before.endswith(("(", ",", "=")) or bool(MOVE.search(before[-5:]))
        if self.masked.startswith("||", at):
            return 2 if begins else 0
        close = self.masked.find("|", at + 1)
        return close - at + 1 if (begins or not before) and close > at else 0

    def assigns(self, at: int) -> bool:
        """Whether an = at AT assigns."""
        return (
            self.masked[at] == "="
            and not self.let
            and (at == 0 or self.masked[at - 1] not in "=!<>")
            and not self.masked.startswith(("=", ">", "~"), at + 1)
        )

    def operator(self, at: int) -> bool:
        """Whether && or || is at AT, after an operand or first in the line."""
        if not self.masked.startswith(("&&", "||"), at):
            return False
        if self.masked.startswith(("&", "|"), at + 2):
            return False
        before = self.masked[:at].rstrip(SPACES)
        return not before or bool(OPERAND_END.match(before[-1]))

    def bars(self, start: int, end: int) -> None:
        """Leave out the alternatives in [START, END) split at single |.

        For Rust in nested groups too.
        """
        operators: list[int] = []
        at = start
        while at < end:
            if at in self.mate:
                if self.rust:
                    self.bars(at + 1, self.mate[at])
                at = self.mate[at]
            elif self.masked[at] == "|":
                if self.masked.startswith("|", at + 1) or (
                    at and self.masked[at - 1] in "|\\"
                ):
                    return
                operators.append(at)
            at += 1
        self.chain(start, end, 1, operators)

    def alternatives(self, start: int, end: int, *, group: bool) -> int:
        """Leave out a regular expression's alternatives in [START, END) of a string.

        They are split at a | with no space or | beside it, each GROUP and part between
        / on its own. Returns where it ends.
        """
        at = start
        if group and (prefix := GROUP.match(self.line, at, end)):
            at = prefix.end()
        part = Part(at)
        while at < end:
            char = self.line[at]
            if char == "\\":
                at += 2
            elif char == "[":
                at = self.bracket(at, end)
            elif char == "(":
                at = self.alternatives(at + 1, end, group=True) + 1
            elif char == ")" and group:
                break
            elif char == "/" and not group:
                self.split(part, at)
                at += 1
                part = Part(at)
            else:
                part.bars += [at] if char == "|" else []
                part.broken = part.broken or char == ")"
                at += 1
        at = min(at, end)
        self.split(part, at)
        return at

    def bracket(self, at: int, end: int) -> int:
        """Find the end, up to END, of the bracket expression at AT."""
        at += 1
        for first in ("^", "]"):
            if self.line.startswith(first, at):
                at += 1
        while at < end and self.line[at] != "]":
            at += 2 if self.line[at] == "\\" else 1
        return at

    def split(self, part: Part, end: int) -> None:
        """Leave out the alternatives of PART, which ends at END."""
        beside = (self.line[at - 1 : at + 2] for at in part.bars)
        if not part.broken and not any(
            re.search(r"\s|\|\|", text, re.ASCII) for text in beside
        ):
            self.chain(part.start, end, 1, part.bars)


def whole(full: list[int], count: int) -> bool:
    """Whether FULL, the operands not empty of COUNT, are two or more in a row.

    The first and the last alone may be empty.
    """
    return (
        len(full) > 1
        and full[-1] - full[0] == len(full) - 1
        and full[0] <= 1
        and full[-1] >= count - 2
    )
