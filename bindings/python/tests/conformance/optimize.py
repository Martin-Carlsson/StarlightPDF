"""Reads a saved file: `read=layout`, `read=size` and `read=update`."""

from __future__ import annotations

import re
from typing import NamedTuple

import starlightpdf

from conformance import (
    WHITE,
    Name,
    Obj,
    decode,
    entry,
    filters,
    parse_object,
    save,
    tokens,
)

PLAIN = "no-larger-than-plain"  # No larger than a save without color_space.
WIDTHS = 3  # The fields of a cross-reference stream's row.


def written(document: starlightpdf.Document, given: dict[str, str]) -> int:
    """Return how many bytes a save with `given` writes, failing unless reported."""
    sink = starlightpdf.Sink.in_memory()
    report = save(document, sink, given)
    count = len(sink.take_bytes())
    if report.length != count:
        msg = f"a report of {report.length} bytes for {count} written"
        raise ValueError(msg)
    return count


def size(document: starlightpdf.Document, given: dict[str, str], expected: str) -> str:
    """`no-larger` when a save with `given` writes no more than a default one.

    Where `expected` is `no-larger-than-plain`, that when it writes no more than one
    with `given` but `color_space`, else `larger than plain by N`.
    """
    if expected == PLAIN:
        plain = {key: value for key, value in given.items() if key != "color_space"}
        more = written(document, given) - written(document, plain)
        return f"larger than plain by {more}" if more > 0 else PLAIN
    more = written(document, given) - written(document, {})
    return f"larger by {more}" if more > 0 else "no-larger"


class Top(NamedTuple):
    """An object written at the top level of a file."""

    value: Obj
    data: bytes | None  # A stream's stored data.


def header(saved: bytes, start: int) -> tuple[int, int] | None:
    """Return where the next `N G obj` from `start` starts and its body (7.3.10)."""
    white, space = WHITE.encode(), b" \t\n\f\r"
    search = start
    while (at := saved.find(b"obj", search)) >= 0:
        search = at + len(b"obj")
        after = saved[search : search + 1]
        if after and after not in white and after not in b"<[(/":
            continue
        generation = saved[:at].rstrip(space)
        digits = len(generation) - len(generation.rstrip(b"0123456789"))
        spaced = generation[: len(generation) - digits]
        number_ = spaced.rstrip(space)
        first = len(number_.rstrip(b"0123456789"))
        lead = saved[first - 1 : first] if first else b""
        if not digits or len(number_) == len(spaced) or first == len(number_):
            continue
        if lead and lead not in white:
            continue
        return first, search
    return None


def top(saved: bytes, body: int) -> tuple[int, Top]:
    """Return the object whose body starts at `body` and the index after it.

    A stream's data ends where its direct `Length` says (7.3.8.1, 7.3.10).
    """
    where = f"an object at {body}"
    end = saved.find(b"endobj", body)
    if end < 0:
        msg = f"{where}: no endobj"
        raise ValueError(msg)
    keyword = saved.find(b"stream", body, end)

    def parsed(until: int) -> Obj:
        words = tokens(saved[body:until].decode("latin-1"))
        if not words:
            msg = f"{where}: cannot parse it"
            raise ValueError(msg)
        return parse_object(words, 0)[0]

    if keyword < 0:
        return end + len(b"endobj"), Top(parsed(end), None)
    value = parsed(keyword)
    after = keyword + len(b"stream")
    eol = 1 if saved.startswith(b"\n", after) else 0
    eol = 2 if saved.startswith(b"\r\n", after) else eol
    length = entry(value, "Length")
    if not eol or not isinstance(length, str) or not length.isdigit():
        msg = f"{where}: no end of line after stream, or no direct Length"
        raise ValueError(msg)
    begin = after + eol
    stop = begin + int(length)
    rest = saved[stop:].lstrip(WHITE.encode())
    if stop > len(saved) or not rest.startswith(b"endstream"):
        msg = f"{where}: no endstream where Length ends"
        raise ValueError(msg)
    close = saved.find(b"endobj", stop)
    if close < 0:
        msg = f"{where}: no endobj"
        raise ValueError(msg)
    return close + len(b"endobj"), Top(value, saved[begin:stop])


def members(found: Top) -> int:
    """Return `N` of the object stream `found`, inflated by the runner (7.5.7).

    Its data must start with `N` pairs of numbers before `First`.
    """
    count, first = entry(found.value, "N"), entry(found.value, "First")
    if not isinstance(count, str) or not isinstance(first, str):
        msg = "an object stream without a direct N and First"
        raise TypeError(msg)
    if not count.isdigit() or not first.isdigit():
        msg = "an object stream without a direct N and First"
        raise ValueError(msg)
    if entry(found.value, "DecodeParms") is not None:
        msg = "an object stream with DecodeParms"
        raise ValueError(msg)
    stored = found.data or b""
    names_ = filters(entry(found.value, "Filter"))
    if names_ not in {"none", "FlateDecode"}:
        msg = f"an object stream filtered by {names_}"
        raise ValueError(msg)
    data = stored if names_ == "none" else decode.inflate(stored)
    if int(first) > len(data):
        msg = "an object stream shorter than First"
        raise ValueError(msg)
    pairs = tokens(data[: int(first)].decode("latin-1"))
    if len(pairs) != 2 * int(count) or not all(word.isdigit() for word in pairs):
        msg = "an object stream whose pairs before First are not N"
        raise ValueError(msg)
    return int(count)


def startxref(data: bytes) -> int | None:
    """Return the offset the last `startxref` of `data` gives (7.5.5)."""
    at = data.rfind(b"startxref")
    after = data[at + len(b"startxref") :].lstrip(WHITE.encode())
    digits = re.match(rb"[0-9]+", after)
    return None if at < 0 or digits is None else int(digits.group())


def cross_reference(saved: bytes) -> str:
    """`table` or `stream`: what the section `startxref` names is (7.5.4, 7.5.8)."""
    msg = "no cross-reference section at startxref"
    offset = startxref(saved)
    if offset is None or offset > len(saved):
        raise ValueError(msg)
    if saved.startswith(b"xref", offset):
        return "table"
    found = header(saved, offset)
    if found is None or found[0] != offset:
        raise ValueError(msg)
    value = top(saved, found[1])[1]
    if entry(value.value, "Type") != Name("XRef") or value.data is None:
        raise ValueError(msg)
    return "stream"


def layout(saved: bytes) -> str:
    """`top=K packed=M xref=table|stream` of the file `saved` (7.5.7, 7.5.8).

    The objects at its top level, those its object streams hold, inflated by the
    runner, and the kind of its last cross-reference section.
    """
    objects = []
    start = 0
    while (found := header(saved, start)) is not None:
        start, value = top(saved, found[1])
        objects.append(value)
    packed = sum(
        members(found)
        for found in objects
        if entry(found.value, "Type") == Name("ObjStm")
    )
    return f"top={len(objects)} packed={packed} xref={cross_reference(saved)}"


def integers_of(found: Top, key: str) -> list[int] | None:
    """Return the direct integers of the array `key` of `found`, if it is one."""
    items = entry(found.value, key)
    if not isinstance(items, list):
        return None
    words = [item for item in items if isinstance(item, str) and item.isdigit()]
    return [int(word) for word in words] if len(words) == len(items) else None


def stream_rows(found: Top) -> tuple[list[int], list[int], bytes]:
    """Return `W`, `Index` and the data of a cross-reference stream (7.5.8).

    Its data inflated by the runner; `Index` from `Size` when it has none.
    """
    size = entry(found.value, "Size")
    widths = integers_of(found, "W")
    index = integers_of(found, "Index")
    if entry(found.value, "Index") is None and isinstance(size, str) and size.isdigit():
        index = [0, int(size)]
    names_ = filters(entry(found.value, "Filter"))
    if entry(found.value, "Type") != Name("XRef"):
        msg = "a cross-reference stream not of Type XRef"
    elif widths is None or len(widths) != WIDTHS or not sum(widths):
        msg = "a cross-reference stream without a direct W of three integers"
    elif index is None or len(index) % 2:
        msg = "a cross-reference stream without a direct Index or Size"
    elif entry(found.value, "DecodeParms") is not None:
        msg = "a cross-reference stream with DecodeParms"
    elif names_ not in {"none", "FlateDecode"}:
        msg = f"a cross-reference stream filtered by {names_}"
    else:
        stored = found.data or b""
        data = stored if names_ == "none" else decode.inflate(stored)
        return widths, index, data
    raise ValueError(msg)


def stream_free(found: Top) -> list[int]:
    """Return the numbers of the type 0 rows of a cross-reference stream (7.5.8)."""
    widths, index, data = stream_rows(found)
    stride, kind = sum(widths), widths[0]
    free: list[int] = []
    row = 0
    for first, count in zip(index[::2], index[1::2], strict=True):
        for number in range(first, first + count):
            if (row + 1) * stride > len(data):
                msg = "a cross-reference stream shorter than its Index"
                raise ValueError(msg)
            # Type 1 when W gives the type no bytes.
            if kind and not any(data[row * stride : row * stride + kind]):
                free.append(number)
            row += 1
    return free


def table_free(saved: bytes, offset: int) -> tuple[Obj, list[int]]:
    """Return the trailer of the table at `offset` and its `f` entries (7.5.4)."""
    msg = "the update's cross-reference section: a table the runner cannot read"
    at = saved.find(b"trailer", offset + len(b"xref"))
    if at < 0:
        raise ValueError(msg)
    rows = tokens(saved[offset + len(b"xref") : at].decode("latin-1"))
    free: list[int] = []
    while rows:
        head, size = [*rows, "", ""][:2]
        if not head.isdigit() or not size.isdigit():
            raise ValueError(msg)
        first, count = int(head), int(size)
        entries, rows = rows[2 : 2 + 3 * count], rows[2 + 3 * count :]
        if len(entries) != 3 * count or not set(entries[2::3]) <= {"f", "n"}:
            raise ValueError(msg)
        free += [first + nth for nth, kind in enumerate(entries[2::3]) if kind == "f"]
    words = tokens(saved[at + len(b"trailer") :].decode("latin-1"))
    return parse_object(words, 0)[0], free


def update(source: bytes, saved: bytes) -> str:
    """Return `same`, `rewritten` or `appended xref=... prev=... free=...`.

    `same` when `saved` is `source`, `rewritten` when it does not start with it. Else
    the kind of the section the last `startxref` of `saved` names, whether its
    trailer's `Prev` is the last `startxref` of `source`, and the numbers but 0 of
    its free entries, ascending, `+`-joined, or `none` (7.5.4, 7.5.6, 7.5.8).
    """
    if saved == source:
        return "same"
    if not saved.startswith(source):
        return "rewritten"
    before, offset = startxref(source), startxref(saved)
    if before is None or offset is None:
        msg = "the update's cross-reference section: no startxref"
        raise ValueError(msg)
    if saved.startswith(b"xref", offset):
        kind = "table"
        trailer, free = table_free(saved, offset)
    else:
        found = header(saved, offset)
        if found is None or found[0] != offset:
            msg = "the update's cross-reference section: no object at startxref"
            raise ValueError(msg)
        kind = "stream"
        value = top(saved, found[1])[1]
        trailer, free = value.value, stream_free(value)
    prev = entry(trailer, "Prev")
    good = isinstance(prev, str) and prev.isdigit() and int(prev) == before
    listed = "+".join(str(number) for number in sorted(set(free) - {0}))
    return (
        f"appended xref={kind} prev={'ok' if good else 'wrong'} free={listed or 'none'}"
    )
