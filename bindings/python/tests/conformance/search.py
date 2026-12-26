"""The search cases: each hit as `PAGE TEXT X Y WIDTH HEIGHT`, `;`-separated, or `none`.

A failing call's code follows the hits read before it.
"""

from __future__ import annotations

from typing import TYPE_CHECKING

import starlightpdf

from conformance import OPEN, U32, integers, open_document, parse, rounded, source
from conformance.draw import unescaped

if TYPE_CHECKING:
    from collections.abc import Iterable

# The search's flags.
FLAGS = {"case_sensitive", "regex", "whole_words"}


def shown(hit: starlightpdf.Hit) -> str:
    """`hit` as `PAGE TEXT X Y WIDTH HEIGHT`.

    TEXT is its code points as `U+XXXX` joined by `+`, each number rounded to 4
    fraction digits.
    """
    text = "+".join(f"U+{ord(character):04X}" for character in hit.text)
    numbers = (hit.x, hit.y, hit.width, hit.height)
    return " ".join([str(hit.page), text, *map(rounded, numbers)])


def listed(hits: Iterable[starlightpdf.Hit]) -> str:
    """`hits` as `shown`, `;`-separated, or `none`."""
    return ";".join(map(shown, hits)) or "none"


def search(kind: str, args: list[str]) -> str:
    """Give the hits of `query=` in the file first in `args`.

    `pages=` limits them; `case_sensitive`, `regex` and `whole_words` are the
    flags; the other arguments open the file.
    """
    path, *rest = args
    given: dict[str, str] = {}
    others = []
    for arg in rest:
        key, equals, value = arg.partition("=")
        if key not in {*FLAGS, "pages", "query"}:
            others.append(arg)
            continue
        if key in given or (key in FLAGS) == bool(equals):
            msg = f"bad argument {arg!r}"
            raise ValueError(msg)
        given[key] = value
    if "query" not in given:
        msg = "search needs query="
        raise ValueError(msg)
    query = unescaped(given["query"])
    pages = integers(given["pages"], most=U32) if "pages" in given else None
    document = open_document(source(kind, path), parse(others, OPEN, set()))
    found: list[str] = []
    try:
        hits = document.search(
            query=query,
            case_sensitive="case_sensitive" in given,
            pages=pages,
            regex="regex" in given,
            whole_words="whole_words" in given,
        )
        found.extend(shown(hit) for hit in hits)
    except starlightpdf.PdfError as error:
        found.append(error.code)
    return ";".join(found) or "none"
