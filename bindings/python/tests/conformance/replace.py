"""Runs the `replace_text` cases and reads what a document gives after them."""

from __future__ import annotations

from typing import TYPE_CHECKING, TypedDict, cast

from conformance import U32, bounded, chosen, flag, integer, integers
from conformance.draw import added, saved, unescaped
from conformance.edit import begun, outside, read_saved, requested

if TYPE_CHECKING:
    from collections.abc import Callable


class ReplaceOptions(TypedDict, total=False):
    """The options a case gives; the others keep the binding's defaults."""

    case_sensitive: bool
    fallback: list[str]
    pages: list[int]
    query: str
    regex: bool
    replacement: str
    whole_words: bool


# Each option's value from its case value.
VALUES: dict[str, Callable[[str], object]] = {
    "case_sensitive": flag,
    "fallback": lambda text: text.split(","),
    "pages": lambda text: integers(text, most=U32),
    "query": unescaped,
    "regex": flag,
    "replacement": unescaped,
    "whole_words": flag,
}
# Those without a value.
FLAGS = {"case_sensitive", "regex", "whole", "whole_words"}
# The keys of a replacement; the others are the case's.
KEYS = VALUES.keys() | {"add", "cancel", "whole"}


def given_of(args: list[str]) -> dict[str, str]:
    """Return the keys and values of the replacement `args`."""
    given: dict[str, str] = {}
    for arg in args:
        key, equals, value = arg.partition("=")
        # `cancel=N` is `cancel` letting N progress calls through.
        if key in given or (key != "cancel" and (key in FLAGS) == bool(equals)):
            msg = f"bad argument {arg!r}"
            raise ValueError(msg)
        if key == "cancel" and equals:
            integer(value)
        given[key] = value
    if "query" not in given or ("whole" in given and "add" not in given):
        msg = "needs query=, and whole add="
        raise ValueError(msg)
    return given


def replace_text(args: list[str], expected: str) -> str:
    """Replace in the PDF first in `args`, or with `-` in a new one; read `read=`.

    Give the count, then what is read. An incremental save must read as a rewrite; only
    the replacement fails with its code, and then, or without a match, changes nothing.
    """
    path, *options = args
    at = options.index("replace") if "replace" in options else None
    if at == 0:
        msg = "replace without a draw"
        raise ValueError(msg)
    after = options if at is None else options[at + 1 :]
    own = [arg for arg in after if arg.partition("=")[0] in KEYS]
    given = given_of(own)
    # As an edit's request without an edit.
    around = [] if at is None else [*options[:at], "edit"]
    others = [arg for arg in after if arg.partition("=")[0] not in KEYS]
    request = requested([path, *around, *others])
    if request.edits != [{}] or request.given.get("read") == "pixels":
        msg = "bad arguments"
        raise ValueError(msg)
    with outside("before the replacement"):
        document = begun(path, request)
        added(document, given)

    def state() -> tuple[bool, bytes | None, bytes | None]:
        return document.has_changes, saved(document), saved(document, "Incremental")

    before = state()
    progress = bounded(integer(given["cancel"] or "0")) if "cancel" in given else None
    count = 0
    try:
        count = document.replace_text(
            progress, **cast("ReplaceOptions", chosen(given, VALUES))
        )
    finally:
        if count == 0 and state() != before:
            msg = "it failed or found no match, but the document changed"
            raise ValueError(msg)
    wanted = expected.partition(" ")[2] or expected
    read = read_saved(document, request.given, None, wanted)
    return f"{count} {read}" if "read" in request.given else str(count)
