"""What a Bash call runs: the classifier of the tool hook.

It knows a strict subset of shell: outside it, a match in the text of the whole command
counts; inside, one in all but the text of commands that only print or record it. rm is
judged on any full parse.
"""

import json
import os
import re
from collections.abc import Callable
from dataclasses import dataclass, field

Range = tuple[int, int]

LIMIT = 65536
DEPTH = 50
# Commands whose quoted words and heredocs are text: these, and these of git's and gh's.
ALLOWED = frozenset({"cat", "echo", "grep", "printf", "tee"})
NESTED = {"git": ("commit", "log"), "gh": ("pr", "issue")}
READERS = frozenset({"head", "tail", "grep", "wc", "sort", "uniq", "cut", "cat", "tee"})
# Keywords, and commands that set shell state or run another.
ODD = frozenset(
    {
        *("!", "if", "then", "else", "elif", "fi", "do", "done", "while", "until"),
        *("for", "in", "case", "esac", "select", "function", "coproc", "time"),
        *("repeat", "foreach", "end", "always", "nocorrect", "noglob", "-"),
        *("builtin", "command", "eval", "hash", "read", "trap"),
    }
)
# A plain name but _, the last argument run.
NAME = r"(?!_(?![A-Za-z0-9_]))[A-Za-z_][A-Za-z0-9_]*"
SET = re.compile(r"[A-Za-z_]\w*(?:\[.*\])?\+?=", re.DOTALL)
DELIMITER = re.compile(r"([\"']?)[\w.-]+\1")
EXPANSION = re.compile(r"[`\\]|\$(?![A-Za-z_]|\{[A-Za-z_][A-Za-z0-9_]*\})")
FLAGS = {
    "prompt": re.compile(r"hook\.py[\"']? prompt"),
    "merge": re.compile("gh pr merge"),
    "create": re.compile("gh pr (?:create|new)"),
}


class UnparsedError(Exception):
    """The command is not one the parser can read to its end."""


@dataclass
class Command:
    """A simple command judged.

    Whether its texts count as such, whether it only reads its input, and the texts'
    ranges.
    """

    allowed: bool = False
    reader: bool = False
    texts: list[Range] = field(default_factory=list)


@dataclass
class Word:
    """A word.

    Where it starts, its value, its quoted ranges, and whether it holds an expansion, an
    unquoted glob, or a brace or tilde.
    """

    start: int
    value: str = ""
    quoted: list[Range] = field(default_factory=list)
    expands: bool = False
    glob: bool = False
    brace: bool = False


@dataclass
class Heredoc:
    """A heredoc.

    Its delimiter, whether that is quoted, whether tabs are stripped, and its command.
    """

    delimiter: str
    quoted: bool
    strip: bool
    command: Command = field(default_factory=Command)


def classify(text: str) -> set[str]:
    """Return what the Bash call TEXT, JSON, runs, of prompt, merge, create and rm.

    Raises ValueError if it holds no command.
    """
    data: object = json.loads(os.fsencode(text))
    match data:
        case {"tool_input": {"command": str(command)}}:
            pass
        case _:
            raise ValueError(text)
    if len(command) > LIMIT:
        return flags(command)
    parser = Parser(command)
    try:
        texts = parser.script(None)
    except UnparsedError:
        return flags(command)
    live = list(command)
    if parser.plain:
        for start, end in texts:
            live[start:end] = "\n" * (end - start)
    return flags("".join(live)) | ({"rm"} if parser.rm else set())


def flags(text: str) -> set[str]:
    """Return what TEXT names, of prompt, merge and create."""
    return {flag for flag, pattern in FLAGS.items() if pattern.search(text)}


class Parser:
    """A recursive descent through a command."""

    def __init__(self, text: str) -> None:
        """Begin at the start of TEXT."""
        self.text = text
        self.at = 0
        self.depth = 0
        # Whether the command stays in the subset; whether it runs rm on a path not
        # literal or after cd; whether cd ran.
        self.plain = True
        self.rm = False
        self.cd = False

    def take(self, pattern: str) -> re.Match[str] | None:
        """Pass PATTERN, if next."""
        found = re.compile(pattern, re.DOTALL).match(self.text, self.at)
        if found:
            self.at = found.end()
        return found

    def need(self, pattern: str) -> None:
        """Pass PATTERN, which must be next."""
        if not self.take(pattern):
            raise UnparsedError

    def judge(self, words: list[Word], heredocs: list[Heredoc]) -> Command:
        """Judge a simple command."""
        if any(SET.match(word.value) for word in words):
            self.plain = False
        while words and SET.match(words[0].value):
            words = words[1:]
        name = words[0].value if words else ""
        second = words[1] if len(words) > 1 else Word(0)
        if name in ODD or (words and (words[0].glob or words[0].brace)):
            self.plain = False
        if name == "printf" and (
            second.value.startswith("-v") or second.glob or second.brace
        ):
            self.plain = False
        skipped = 0
        if not any(word.expands for word in words):
            if name in ALLOWED:
                skipped = 1
            elif second.value in NESTED.get(name, ()):
                skipped = 2
        # sort --compress-program runs a command.
        runs = name == "sort" and any(word.value.startswith("--c") for word in words)
        found = Command(
            allowed=skipped > 0,
            reader=name in READERS and not runs,
            texts=[span for word in words[skipped:] for span in word.quoted],
        )
        for heredoc in heredocs:
            heredoc.command = found
        if name == "rm" and (
            self.cd or any(word.expands or word.glob for word in words[1:])
        ):
            self.rm = True
        self.cd = self.cd or name == "cd"
        return found

    def expand(self) -> bool:
        """Pass a $ or backtick and what it expands; False for a plain $."""
        if self.take("`"):
            self.plain = False
            self.need(r"(?:[^`\\]|\\.)*+`")
            return True
        self.need(r"\$")
        if self.take(r"\("):
            self.plain = False
            self.script(")")
        elif self.take(r"\{"):
            if not re.compile(NAME + r"\}").match(self.text, self.at):
                self.plain = False
            self.need(r"[^}]*\}")
        elif not self.take(NAME):
            self.plain = False
            return self.take(r"[0-9_@*#?$!-]") is not None
        return True

    def expansion(self, word: Word) -> bool:
        """Pass an expansion, if next, as part of WORD."""
        if self.text[self.at : self.at + 1] not in ("$", "`"):
            return False
        if self.expand():
            word.expands = True
        word.value += "$"
        return True

    def double(self, word: Word) -> None:
        """Pass double-quoted text, after its quote, as part of WORD."""
        start = self.at - 1
        while not self.take('"'):
            if found := self.take(r'[^"\\$`]+'):
                word.value += found[0]
            elif found := self.take(r"\\(.)"):
                char = str(found[1])
                kept = char if char in '$`"\\' else found[0]
                word.value += "" if char == "\n" else kept
            elif not self.expansion(word):
                raise UnparsedError
        word.quoted.append((start, self.at))

    def word(self) -> Word:
        """Pass a word."""
        word = Word(self.at)
        while True:
            if found := self.take(r"[^ \t\n;&|()<>'\"\\$`*?\[{}~]+"):
                word.value += found[0]
            elif found := self.take(r"[*?\[]"):
                word.value += found[0]
                word.glob = True
            elif found := self.take(r"[{}~]"):
                word.value += found[0]
                word.brace = True
            elif not self.quoting(word):
                return word

    def quoting(self, word: Word) -> bool:
        """Pass a backslash, quoted text or an expansion, if next, as part of WORD."""
        start = self.at
        if found := self.take(r"\\(.?)"):
            self.plain = False
            word.value += found[1]
        elif self.take("'"):
            end = self.text.find("'", self.at)
            if end < 0:
                raise UnparsedError
            word.value += self.text[self.at : end]
            self.at = end + 1
            word.quoted.append((start, self.at))
        elif self.take('"'):
            self.double(word)
        else:
            return self.expansion(word)
        return True

    def bodies(self, heredocs: list[Heredoc]) -> None:
        """Pass the bodies of HEREDOCS, each text of its command."""
        for heredoc in heredocs:
            start = end = self.at
            line = None
            while line != heredoc.delimiter:
                if self.at >= len(self.text):
                    raise UnparsedError
                end = self.at
                stop = self.text.find("\n", end)
                stop = len(self.text) if stop < 0 else stop
                line = self.text[end:stop]
                self.at = min(stop + 1, len(self.text))
                if heredoc.strip:
                    line = line.lstrip("\t")
            if not heredoc.quoted and EXPANSION.search(self.text[start:end]):
                self.plain = False
            heredoc.command.texts.append((start, end))

    def redirect(self, operator: str) -> Heredoc | None:
        """Pass the word after the redirection OPERATOR; return its heredoc, if any."""
        word = self.word()
        # dash and ksh read &> as & then >.
        if operator.startswith("&"):
            self.plain = False
        if operator not in ("<<", "<<-"):
            return None
        delimiter = DELIMITER.fullmatch(self.text, word.start, self.at)
        if not delimiter:
            self.plain = False
        quoted = bool(delimiter and delimiter[1])
        return Heredoc(word.value, quoted, operator == "<<-")

    def script(self, close: str | None) -> list[Range]:
        """Judge the commands up to an unmatched CLOSE, or to the end.

        Returns the texts of allowed commands piped into nothing but readers.
        """
        self.depth += 1
        if self.depth > DEPTH:
            raise UnparsedError
        script = Script(self.judge)
        while not self.token(script, close):
            pass
        script.cut()
        self.depth -= 1
        return texts(script.pipelines)

    def token(self, script: "Script", close: str | None) -> bool:
        """Pass a token of SCRIPT; whether that ends it."""
        if self.take(r"(?:[ \t]|\\\n)+"):
            pass
        elif self.take(r"#[^\n]*"):
            self.plain = False
        elif self.take(r"\n"):
            script.cut()
            self.bodies(script.opened)
            script.opened = []
        elif found := self.take(r"[0-9]*(<<<|<<-?|[<>]&|<>|>>|>\||&>>?|[<>])[ \t]*"):
            if heredoc := self.redirect(found[1]):
                script.heredocs.append(heredoc)
        else:
            return self.delimiter(script, close)
        return False

    def delimiter(self, script: "Script", close: str | None) -> bool:
        """Pass what ends a command of SCRIPT, or a word; whether that ends SCRIPT."""
        # Any | joins: ksh runs &| as a pipe, |& as a coprocess.
        if found := self.take(r"&&|\|\||\|&|[;&|]"):
            self.plain = self.plain and found[0] != "|&"
            script.cut(joins=found[0] == "|")
        elif self.take(r"\("):
            self.plain = False
            script.cut()
            script.parentheses += 1
        elif self.take(r"\)"):
            script.cut()
            if not script.parentheses:
                return close is not None
            script.parentheses -= 1
        elif self.at >= len(self.text):
            if close is not None:
                raise UnparsedError
            return True
        else:
            script.words.append(self.word())
        return False


class Script:
    """The commands of a script so far."""

    def __init__(self, judge: Callable[[list[Word], list[Heredoc]], Command]) -> None:
        """Begin with no command; JUDGE judges each."""
        self.judge = judge
        # The words and heredocs of the command being read, and the heredocs whose
        # bodies the next line begins.
        self.words: list[Word] = []
        self.heredocs: list[Heredoc] = []
        self.opened: list[Heredoc] = []
        self.pipelines: list[list[Command]] = []
        self.joins = False
        self.parentheses = 0

    def cut(self, *, joins: bool = False) -> None:
        """End the command being read, if any; JOINS: a pipe follows."""
        if self.words or self.heredocs:
            command = self.judge(self.words, self.heredocs)
            if self.joins:
                if not self.pipelines:
                    raise UnparsedError
                self.pipelines[-1].append(command)
            else:
                self.pipelines.append([command])
            self.opened += self.heredocs
            self.words = []
            self.heredocs = []
            self.joins = False
        self.joins = self.joins or joins


def texts(pipelines: list[list[Command]]) -> list[Range]:
    """Return the texts of allowed commands in PIPELINES piped only into readers."""
    found: list[Range] = []
    for pipeline in pipelines:
        for command in reversed(pipeline):
            if command.allowed:
                found += command.texts
            if not command.reader:
                break
    return found
