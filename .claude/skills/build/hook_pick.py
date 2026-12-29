"""The code lines the branch adds: which to try, and whether the code changed."""

import re
import sys
from collections import Counter
from pathlib import Path
from typing import NamedTuple

from hook_docstrings import docstrings
from hook_run import output, staged
from hook_state import lines, read, split, unique

SPACE = " \t\n\v\f\r"
# Tests, Markdown, JSON, stubs, lock files, bundled data, audits and licences.
SKIPPED = re.compile(
    r"(^|/)(tests/|supply-chain/|LICENSES/|test_[^/]*$|Cargo\.lock$)|^core/data/"
    r"|\.test\.[^/]*$|\.(md|json|pyi)$"
)
MODE = re.compile("(old|new|(new|deleted) file) mode ")


class Picked(NamedTuple):
    """A line to try.

    What the record says of it (needed, unneeded or -), its file and number, how many
    lines of its text the file adds up to it, and its text.
    """

    verdict: str
    file: str
    number: int
    nth: int
    text: str


def comment(line: str) -> bool:
    """Whether LINE is a comment."""
    text = line.lstrip(SPACE)
    return text.startswith(("//", "/*")) or bool(re.match(r"#(?!!?\[)", text))


def code(line: str) -> bool:
    """Whether LINE is code or a Rust doc comment."""
    return not comment(line) or line.lstrip(SPACE).startswith(("///", "//!"))


def difference(renames: str, paths: list[str]) -> list[str]:
    """Return the working tree's diff to the merge base, without context.

    Untracked files are included. RENAMES: no or find.
    """
    status, text = staged(
        *("git", "-c", "core.quotePath=false", "diff", "-U0", "--no-color"),
        *("--no-ext-diff", "--no-textconv", f"--{renames}-renames"),
        *("--src-prefix=a/", "--dst-prefix=b/", "--merge-base", "origin/main"),
        *("--", *paths),
    )
    if status:
        sys.exit(status)
    return split(text)


def regular(file: str) -> bool:
    """Whether FILE is a file and no link."""
    return Path(file).is_file() and not Path(file).is_symlink()


def fingerprint() -> str:
    """Hash the merge base and the whole diff's code.

    That is its lines outside Markdown, each after its file's diff --git line: mode and
    new or deleted file headers, a binary file's blob hashes, and added or removed code
    lines; then each such file's code lines in order, which a move changes. A rename
    counts as a delete and an add.
    """
    found = [output("git", "merge-base", "HEAD", "origin/main")]
    files: list[str] = []
    for title, header, body in sections(difference("no", [])):
        if title.endswith(".md"):
            continue
        for line in header:
            if MODE.match(line):
                found += [title, line]
            if line.startswith("Binary files "):
                found += [title, *starting("index ", header), line]
        for line in body:
            if line.startswith(("-", "+")) and code(line[1:]):
                found += [title, line]
                files += starting("+++ b/", header)
    names = [line[6:].removesuffix("\t") for line in unique(files)]
    for name in filter(regular, names):
        found += [f"\t{line}" for line in lines(name) if code(line)]
    text = "".join(f"{line}\n" for line in found)
    return output("git", "hash-object", "--stdin", data=text)


def pick(record: str, paths: list[str]) -> list[Picked]:
    """List each code line the branch adds, in PATHS if given, to try.

    Each with what the file RECORD says of it. Left out: lines moved unchanged (one
    added line per removed one), blank lines, comments, those of SKIPPED files, of files
    no regular file, and Python docstrings.
    """
    diff = difference("find", paths)
    gone = Counter(text for old, _, _, text in changes(diff) if old)
    recorded = Counter(lines(record))
    count: Counter[str] = Counter()
    found = []
    for old, file, number, text in changes(diff):
        if old:
            continue
        if gone[text]:
            gone[text] -= 1
            continue
        key = f"{file}\t{text}"
        verdict = "-"
        if recorded[f"needed\t{key}"]:
            recorded[f"needed\t{key}"] -= 1
            verdict = "needed"
        if not text.strip(SPACE) or comment(text) or SKIPPED.search(file):
            continue
        if verdict == "-" and recorded[f"unneeded\t{key}"]:
            recorded[f"unneeded\t{key}"] -= 1
            verdict = "unneeded"
        count[key] += 1
        found.append(Picked(verdict, file, number, count[key], text))
    documented = {
        file: docstrings(read(file)) if file.endswith(".py") else set[int]()
        for file in {line.file for line in found}
        if regular(file)
    }
    return [
        line
        for line in found
        if line.file in documented and line.number not in documented[line.file]
    ]


def sections(diff: list[str]) -> list[tuple[str, list[str], list[str]]]:
    """Split DIFF by file: its diff --git line, its other headers and its hunks."""
    found: list[tuple[str, list[str], list[str]]] = []
    hunks: list[str] = []
    into = hunks
    for line in diff:
        if line.startswith("diff --git "):
            found.append((line, [], []))
            _, into, hunks = found[-1]
            continue
        if line.startswith("@@ "):
            into = hunks
        into.append(line)
    return found


def starting(prefix: str, header: list[str]) -> list[str]:
    """Return the lines of HEADER starting with PREFIX."""
    return [line for line in header if line.startswith(prefix)]


def changes(diff: list[str]) -> list[tuple[bool, str, int, str]]:
    """Return the lines DIFF removes (True) and adds: file, number and text."""
    found = []
    for _, header, body in sections(diff):
        # A deleted file is named only as the old one.
        named = [*starting("--- a/", header), *starting("+++ b/", header)]
        file = named[-1][6:].removesuffix("\t") if named else ""
        number = 0
        for line in body:
            if line.startswith("@@ "):
                number = int(line.split(" ")[2][1:].split(",")[0])
            elif line.startswith(("-", "+")):
                found.append((line.startswith("-"), file, number, line[1:]))
                number += line.startswith("+")
    return found
