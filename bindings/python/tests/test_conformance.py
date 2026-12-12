"""Runs the conformance suite in tests/conformance/*.tsv through the binding."""

from __future__ import annotations

import decimal
import functools
import hashlib
import itertools
import math
import os
import pathlib
import re
import sys
import unittest
from typing import TYPE_CHECKING, NamedTuple, TypeAlias, TypedDict, cast

import decode
import starlightpdf

if TYPE_CHECKING:
    from collections.abc import Callable, Mapping

    # The stub's names of each kind.
    from starlightpdf import (
        _Boundary as Boundary,
    )
    from starlightpdf import (
        _Cipher as Cipher,
    )
    from starlightpdf import (
        _ColorSpace as ColorSpace,
    )
    from starlightpdf import (
        _ImageFormat as ImageFormat,
    )
    from starlightpdf import (
        _Optimization as Optimization,
    )
    from starlightpdf import (
        _Permission as Permission,
    )
    from starlightpdf import (
        _RasterFormat as RasterFormat,
    )
    from starlightpdf import (
        _RenderUsage as RenderUsage,
    )
    from starlightpdf import (
        _SaveMode as SaveMode,
    )
    from starlightpdf import (
        _SplitBy as SplitBy,
    )
    from starlightpdf import (
        _Standard as Standard,
    )

ROOT = pathlib.Path(__file__).resolve().parents[3]
SUITE_DIR = ROOT / "tests" / "conformance"
LIMITS = ("decoded_limit", "depth_limit", "object_limit", "warning_limit")
OPEN = {"strict", "password", *LIMITS}
FLAGS = {
    "allow_loss",
    "break_signatures",
    "cancel",
    "closed",
    "counted",
    "decode",
    "details",
    "filter",
    "ignore_orientation",
    "inflate",
    "saved",
    "sfnt_checksums",
    "sha256",
    "strict",
    "unlzw",
}
BOXES = {"Art", "Bleed", "Crop", "Media", "Trim"}
# The names each case key takes, as R's tables give them.
SPLITS = {"Bookmarks", "Pages", "Ranges", "Size"}
CIPHERS = {"Aes128", "Aes256", "Rc4", "Unencrypted"}
COLOR_SPACES = {"Cmyk", "Gray", "Rgb"}
FORMATS = {"Gif", "Jpeg", "Png"}  # Of draw_image.
RASTERS = {"Heif", "Jpeg", "Png", "Tiff"}  # Of render.
MODES = {"InPlace", "Incremental", "Rewrite"}
OPTIMIZATIONS = {
    "CompressStreams",
    "Deduplicate",
    "Linearize",
    "ObjectStreams",
    "SubsetFonts",
}
PERMISSIONS = {
    "Annotate",
    "Assemble",
    "Copy",
    "Edit",
    "FillForms",
    "Print",
    "PrintHighQuality",
}
STANDARDS = {"PdfA2B"}
USAGES = {"Display", "Print"}
INTEGER = re.compile("[0-9]+")
# The largest values of the core's u8, u16 and u32, and of an integer every
# runner's language holds exactly.
U8, U16, U32, SAFE = 0xFF, 0xFFFF, 0xFFFF_FFFF, 2**53 - 1
REAL = re.compile(r"-?(?:[0-9]+(?:\.[0-9]*)?|\.[0-9]+)")
# What a whole sfnt font adds to with head's checkSumAdjustment (ISO/IEC 14496-22).
SFNT_WHOLE = 0xB1B0AFBA
SAVE = {
    "allow_loss",
    "break_signatures",
    "cancel",
    "cipher",
    "color_space",
    "image_quality",
    "image_resolution",
    "mode",
    "optimizations",
    "owner_password",
    "recipients",
    "restrictions",
    "standards",
    "user_password",
    "version",
}
SPLIT = {"allow_loss", "by", "count", "starts"}
DRAW = {
    "decoded_limit",
    "draws",
    "format",
    "frame",
    "height",
    "ignore_orientation",
    "index",
    "mask",
    "on",
    "opacity",
    "page_height",
    "page_width",
    "read",
    "strict",
    "width",
    "x",
    "y",
}
RENDER = {
    "cancel",
    "closed",
    "color_space",
    "counted",
    "fit",
    "format",
    "index",
    "quality",
    "read",
    "resolution",
    "usage",
}
MOST_TOLERANCE = 255  # The most a channel of 8 bits may differ.
PLAIN = "no-larger-than-plain"  # No larger than a save without color_space.
WITHIN = "within-render"  # Each warning a save records, a render records too.
PIXEL = r"\d+,\d+=(?:[0-9a-f]{2}|[0-9a-f]{6})(?:~\d+)?"
PIXELS = rf"\d+x\d+(?: {PIXEL})+"
WHITE = "\0\t\n\f\r "
DELIMITERS = "()<>[]{}/%"


class Name(NamedTuple):
    """A name object without its slash."""

    value: str


class Ref(NamedTuple):
    """An indirect reference."""

    number: int
    generation: int


# An object parsed from its syntax (ISO 32000-2:2020, 7.3); other tokens stay text.
Obj: TypeAlias = "dict[str, Obj] | list[Obj] | Name | Ref | str"


def source(kind: str, path: str) -> starlightpdf.Source:
    """Make the file at `path` a `bytes` or `file` source."""
    if kind == "bytes":
        return starlightpdf.Source.from_bytes(bytes=(ROOT / path).read_bytes())
    return starlightpdf.Source.from_file(file=ROOT / path)


def header_version(path: str) -> str:
    """Header version of the file at `path`."""
    major, minor = starlightpdf.header_version((ROOT / path).read_bytes())
    return f"{major}.{minor}"


def object_id(given: dict[str, str]) -> starlightpdf.ObjectId:
    """Name the object `id=` gives."""
    number, generation = pair(given["id"], " ", (U32, U16))
    return starlightpdf.ObjectId(number=number, generation=generation)


def read_object(
    document: starlightpdf.Document, given: dict[str, str], close: Close
) -> str:
    """Read the object `id=` names or `path=` reaches, after `close`."""
    if ("id" in given) == ("path" in given):
        msg = "object takes id= or path="
        raise ValueError(msg)
    found = (
        object_id(given) if "id" in given else as_id(reached(document, given["path"]))
    )
    close()
    return document.object(found)


def reached(document: starlightpdf.Document, path: str) -> Ref:
    """Return the reference `path`, keys and indices from the catalog, reaches.

    A reference to a reference at its end is followed (7.3.10), eight at most.
    """
    catalog = document.catalog
    value: Obj | None = Ref(catalog.number, catalog.generation)
    for step in path.split("/"):
        held = resolve(document, value)
        if isinstance(held, list):
            fits = step.isdigit() and int(step) < len(held)
            value = held[int(step)] if fits else None
        else:
            value = entry(held, step)
        if value is None:
            msg = f"path {path}: no {step}"
            raise ValueError(msg)
    if not isinstance(value, Ref):
        msg = f"path {path}: no reference at its end"
        raise TypeError(msg)
    for _ in range(8):
        held = object_at(document, value)
        if not isinstance(held, Ref):
            break
        value = held
    return value


def page(document: starlightpdf.Document, given: dict[str, str]) -> starlightpdf.Page:
    """Get the page `index=` gives, with `counted` after counting the pages."""
    if "counted" in given:
        _ = document.page_count
    return document.page(index=integer(given["index"]))


def stream_bytes(
    document: starlightpdf.Document, found: starlightpdf.ObjectId, *, decode: bool
) -> bytes:
    """Read the stream `found` into an in-memory sink."""
    sink = starlightpdf.Sink.in_memory()
    document.stream_data(sink, found, decode=decode)
    return sink.take_bytes()


def stream_data(
    document: starlightpdf.Document, given: dict[str, str], *, decode: bool
) -> bytes:
    """Read the stream `id=` gives into an in-memory sink."""
    return stream_bytes(document, object_id(given), decode=decode)


def number(value: float) -> str:
    """`value` as the shortest decimal that round-trips, without exponent or `.0`."""
    return format(decimal.Decimal(repr(value)).normalize(), "f")


def rect(found: starlightpdf.Rect) -> str:
    """`found` as `x y width height`."""
    return " ".join(
        number(value) for value in (found.x, found.y, found.width, found.height)
    )


# Closes the document when a case gives `closed`.
Close: TypeAlias = "Callable[[], None]"


def read_page(
    document: starlightpdf.Document, given: dict[str, str], close: Close
) -> str:
    """Read the page: `ok`; `close` first."""
    close()
    page(document, given)
    return "ok"


def boundary(
    document: starlightpdf.Document, given: dict[str, str], close: Close
) -> str:
    """Give the page's `box=` boundary as `x y width height`; `close` before."""
    shown = page(document, given)
    close()
    return rect(shown.boundary(kind=cast("Boundary", given["box"])))


def rotation(
    document: starlightpdf.Document, given: dict[str, str], close: Close
) -> str:
    """Give the page's rotation; `close` before."""
    shown = page(document, given)
    close()
    return str(shown.rotation)


def page_id(
    document: starlightpdf.Document, given: dict[str, str], close: Close
) -> str:
    """Give the page's object number and generation; `close` before."""
    shown = page(document, given)
    close()
    found = shown.id
    return f"{found.number} {found.generation}"


def encryption(
    document: starlightpdf.Document, _given: dict[str, str], close: Close
) -> str:
    """Give the cipher, whether certificates are used, and what is denied."""
    close()
    found = document.encryption
    certificate = "true" if found.certificate else "false"
    return f"{found.cipher} {certificate} {','.join(found.restrictions) or 'none'}"


def touch(document: starlightpdf.Document, given: dict[str, str]) -> None:
    """Count the pages and, with `id=`, read that object and any stored stream data."""
    _ = document.page_count
    if "id" in given:
        document.object(object_id(given))
        try:
            stream_data(document, given, decode=False)
        except starlightpdf.PdfError as error:
            if error.code != "InvalidArgument":
                raise


def warnings(
    document: starlightpdf.Document,
    given: dict[str, str],
    close: Close = lambda: None,
) -> str:
    """List each warning's clause after `touch` and `close`.

    With `details`, each clause is followed by the ` object=N`, ` offset=O` and
    ` page=P` known.
    """
    touch(document, given)
    close()
    return (
        ";".join(
            detailed(deviation) if "details" in given else deviation.clause
            for deviation in document.warnings
        )
        or "none"
    )


def detailed(deviation: starlightpdf.Deviation) -> str:
    """`deviation`'s clause, then its known object number, offset and page."""
    known = (
        ("object", deviation.object_number),
        ("offset", deviation.offset),
        ("page", deviation.page),
    )
    return deviation.clause + "".join(
        f" {key}={value}" for key, value in known if value is not None
    )


def dropped_warnings(
    document: starlightpdf.Document, given: dict[str, str], close: Close
) -> str:
    """Count the warnings dropped after `touch` and `close`."""
    touch(document, given)
    close()
    return str(document.dropped_warnings)


# Each `key=` of `info`: its entry.
INFO: dict[str, Callable[[starlightpdf.InfoDictionary], str]] = {
    "author": lambda found: found.author,
    "created": lambda found: found.created,
    "creator": lambda found: found.creator,
    "keywords": lambda found: found.keywords,
    "modified": lambda found: found.modified,
    "producer": lambda found: found.producer,
    "subject": lambda found: found.subject,
    "title": lambda found: found.title,
}


def info(document: starlightpdf.Document, given: dict[str, str], close: Close) -> str:
    """Give the `key=` entry of the document information dictionary, or `none`."""
    close()
    return INFO[given["key"]](document.info_dictionary) or "none"


def sfnt_number(font: bytes, at: int, size: int) -> int:
    """Give the big-endian number of `size` bytes at `at` in `font`."""
    if at + size > len(font):
        raise IndexError(at)
    return int.from_bytes(font[at : at + size], "big")


def word_sum(data: bytes) -> int:
    """Sum `data` as big-endian 32-bit words, zero-padded to a multiple of 4 bytes."""
    padded = data + bytes(-len(data) % 4)
    words = (sfnt_number(padded, at, 4) for at in range(0, len(padded), 4))
    return sum(words) & 0xFFFFFFFF


def sfnt_unbalanced(font: bytes) -> list[str]:
    """List the tables, and whole, that do not balance; see sfnt_checksums."""
    wrong: list[str] = []
    head = False
    for index in range(sfnt_number(font, 4, 2)):
        record = 12 + 16 * index
        tag = font[record : record + 4].decode("latin-1")
        recorded, offset, length = (
            sfnt_number(font, record + at, 4) for at in (4, 8, 12)
        )
        data = bytearray(font[offset : offset + length])
        if tag == "head":
            head = True
            data[8:12] = bytes(4)
        if len(data) != length:
            raise IndexError(offset)
        if word_sum(bytes(data)) != recorded:
            wrong.append(tag)
    if not head or word_sum(font) != SFNT_WHOLE:
        wrong.append("whole")
    return wrong


def sfnt_checksums(font: bytes) -> str:
    """Tell whether the checksums of the sfnt `font` balance.

    ISO/IEC 14496-22, the table directory and head: `balanced` when each table's
    recorded checksum is its data's, head's counted with checkSumAdjustment 0, and the
    whole font adds to 0xB1B0AFBA; else `unbalanced` and the tags that do not, `whole`
    for the font; `malformed` where the directory does not fit.
    """
    try:
        wrong = sfnt_unbalanced(font)
    except IndexError:
        return "malformed"
    return f"unbalanced {' '.join(wrong)}" if wrong else "balanced"


def streamed(
    document: starlightpdf.Document, given: dict[str, str], close: Close
) -> str:
    """Read the stream `id=` names or `path=` reaches, after `close`.

    Its `Filter` names with `filter`; else its stored data, decoded by the library
    with `decode`, inflated by the runner with `inflate` (RFC 1950, RFC 1951) or
    LZW-decoded by it with `unlzw` (ISO 32000-2:2020, 7.4.4.2), as hex, with
    `sha256` its SHA-256 as hex, with `sfnt_checksums` whether its checksums
    balance, or with `find=` `present` or `absent` as it holds those bytes or not,
    with `prefix=` as it begins with them.
    """
    found = stream_target(document, given)
    close()
    ways = {"decode", "inflate", "unlzw"} & given.keys()
    if "filter" in given:
        if ways or {"find", "prefix", "sfnt_checksums", "sha256"} & given.keys():
            msg = "filter reads no data"
            raise ValueError(msg)
        return filters(entry(object_at(document, found), "Filter"))
    if len(ways) > 1:
        msg = "one of decode, inflate and unlzw"
        raise ValueError(msg)
    data = stream_bytes(document, as_id(found), decode="decode" in ways)
    if "inflate" in ways:
        data = decode.inflate(data)
    if "unlzw" in ways:
        data = decode.unlzw(data)
    return stream_read(data, given)


def stream_target(document: starlightpdf.Document, given: dict[str, str]) -> Ref:
    """Return the stream `id=` names or `path=` reaches."""
    if ("id" in given) == ("path" in given):
        msg = "stream_data takes id= or path="
        raise ValueError(msg)
    named = object_id(given) if "id" in given else None
    return (
        reached(document, given["path"])
        if named is None
        else Ref(named.number, named.generation)
    )


def stream_read(data: bytes, given: dict[str, str]) -> str:
    """Read the stream's `data` as `given` says; see `streamed`."""
    reads = {"find", "prefix", "sha256"} & given.keys()
    if "sfnt_checksums" in given:
        if reads:
            msg = "sfnt_checksums reads no other way"
            raise ValueError(msg)
        return sfnt_checksums(data)
    if len(reads) > 1:
        msg = "one of find, prefix and sha256"
        raise ValueError(msg)
    if "sha256" in given:
        return hashlib.sha256(data).hexdigest()
    if reads:
        (key,) = reads
        if not HEX.fullmatch(given[key]):
            msg = f"bad {key} {given[key]!r}"
            raise ValueError(msg)
        needle = bytes.fromhex(given[key])
        holds = needle in data if key == "find" else data.startswith(needle)
        return "present" if holds else "absent"
    return data.hex() or "empty"


def read_image(
    document: starlightpdf.Document, given: dict[str, str], _close: Close
) -> str:
    """Read `read=` of the image `name=` names on kid `index=` or `path=` reaches."""
    if given["read"] not in IMAGE_READS:
        msg = f"image cannot read {given['read']}"
        raise ValueError(msg)
    if ("name" in given) == ("path" in given):
        msg = "image takes name= or path="
        raise ValueError(msg)
    if "path" in given:
        found = reached(document, given["path"])
    else:
        page_object = kid(document, integer(given.get("index", "0")))
        found = xobject(document, page_object, given["name"])
    return image_value(document, found, given["read"], None)


def closing(
    read: Callable[[starlightpdf.Document], str],
) -> Callable[[starlightpdf.Document, dict[str, str], Close], str]:
    """Make a read of the document alone, after `close`."""

    def closed(
        document: starlightpdf.Document, _given: dict[str, str], close: Close
    ) -> str:
        close()
        return read(document)

    return closed


def close_twice(document: starlightpdf.Document) -> str:
    """Close `document`, maybe closed already."""
    document.close()
    return "ok"


def catalog(document: starlightpdf.Document) -> str:
    """Give the catalog's object number and generation."""
    found = document.catalog
    return f"{found.number} {found.generation}"


def version(document: starlightpdf.Document) -> str:
    """Give the effective version, `major.minor`."""
    major, minor = document.version
    return f"{major}.{minor}"


# Per operation: the keys it takes, those it needs, and what it reads after open,
# calling its third argument, which closes the document with `closed`, right
# before its read call.
READS: dict[
    str,
    tuple[
        set[str],
        set[str],
        Callable[[starlightpdf.Document, dict[str, str], Close], str],
    ],
] = {
    "open": (set(), set(), lambda _document, _given, _close: "ok"),
    "page_count": (
        {"closed"},
        set(),
        closing(lambda document: str(document.page_count)),
    ),
    "catalog": ({"closed"}, set(), closing(catalog)),
    "version": ({"closed"}, set(), closing(version)),
    "has_changes": (
        {"closed", *(f"set_{key}" for key in INFO)},
        set(),
        closing(lambda document: "true" if document.has_changes else "false"),
    ),
    "close": ({"closed"}, set(), closing(close_twice)),
    "object": ({"closed", "id", "path"}, set(), read_object),
    "stream_data": (
        {
            "closed",
            "id",
            "decode",
            "filter",
            "find",
            "inflate",
            "path",
            "prefix",
            "sfnt_checksums",
            "sha256",
            "unlzw",
        },
        set(),
        streamed,
    ),
    "image": ({"index", "name", "path", "read"}, {"read"}, read_image),
    "page": ({"closed", "counted", "index"}, {"index"}, read_page),
    "boundary": ({"box", "closed", "counted", "index"}, {"index", "box"}, boundary),
    "rotation": ({"closed", "counted", "index"}, {"index"}, rotation),
    "page_id": ({"closed", "counted", "index"}, {"index"}, page_id),
    "encryption": ({"closed"}, set(), encryption),
    "warnings": ({"closed", "details", "id"}, set(), warnings),
    "dropped_warnings": ({"closed", "id"}, set(), dropped_warnings),
    "info": ({"closed", "key", *(f"set_{key}" for key in INFO)}, {"key"}, info),
}


def integer(text: str, most: int = SAFE) -> int:
    """Read the case value `text`, `[0-9]+` up to `most`.

    `most` is the largest the core's type for it holds, so that no runner passes
    the core a value it cannot hold.
    """
    if not INTEGER.fullmatch(text) or int(text) > most:
        msg = f"bad integer {text!r}"
        raise ValueError(msg)
    return int(text)


def real_number(text: str) -> float:
    """Read the case value `text`, a finite real of the grammar `REAL`."""
    value = float(text) if REAL.fullmatch(text) else math.inf
    if not math.isfinite(value):
        msg = f"bad number {text!r}"
        raise ValueError(msg)
    return value


def pieces(text: str, separator: str, *, empty: bool) -> list[str]:
    """Split `text` into items, none empty; none for empty `text` when `empty`."""
    if empty and not text:
        return []
    found = text.split(separator)
    if not all(found):
        msg = f"an empty item in {text!r}"
        raise ValueError(msg)
    return found


def integers(text: str, *, empty: bool = True, most: int = SAFE) -> list[int]:
    """Read the comma-separated integers of `text`, each up to `most`."""
    return [integer(item, most) for item in pieces(text, ",", empty=empty)]


def reals(text: str) -> list[float]:
    """Read the comma-separated numbers of `text`, at least one."""
    return [real_number(item) for item in pieces(text, ",", empty=False)]


def one_of(names: set[str]) -> Callable[[str], object]:
    """Check that a value is one of `names`."""

    def check(text: str) -> str:
        if text not in names:
            msg = f"bad name {text!r}"
            raise ValueError(msg)
        return text

    return check


def all_of(names: set[str]) -> Callable[[str], object]:
    """Check that a value is a comma-separated list of `names`, maybe empty."""
    return lambda text: [one_of(names)(item) for item in pieces(text, ",", empty=True)]


def hex_bytes(text: str, *, empty: bool = False) -> bytes:
    """Read the whole hex pairs `text`, which may be empty when `empty`."""
    if not (empty and not text) and not HEX.fullmatch(text):
        msg = f"bad hex {text!r}"
        raise ValueError(msg)
    return bytes.fromhex(text)


def pair(text: str, separator: str, most: tuple[int, int]) -> tuple[int, int]:
    """Read the two integers of `text` around `separator`, up to `most`."""
    first, *rest = text.split(separator)
    if len(rest) != 1:
        msg = f"bad pair {text!r}"
        raise ValueError(msg)
    return integer(first, most[0]), integer(rest[0], most[1])


class Sheet(TypedDict, total=False):
    """A blank page's options a case gives."""

    width: float
    height: float
    index: int


def sheet(text: str) -> Sheet:
    """Read `[WxH][@I]`: a blank page's options."""
    size, at, index = text.partition("@")
    width, by, height = size.partition("x")
    if bool(size) != bool(by):
        msg = f"bad page {text!r}"
        raise ValueError(msg)
    found: Sheet = {}
    if size:
        found["width"], found["height"] = real_number(width), real_number(height)
    if at:
        found["index"] = integer(index, U32)
    return found


# Each key's value grammar: a check that fails on a bad value; `format=` and
# `read=` per operation.
VALUES: dict[str, Callable[[str], object]] = {
    "box": one_of(BOXES),
    "by": one_of(SPLITS),
    "bytes": hex_bytes,
    "cipher": one_of(CIPHERS),
    "color_space": one_of(COLOR_SPACES),
    "delete": functools.partial(integers, empty=False),
    "except": lambda text: [places(item) for item in pieces(text, ";", empty=False)],
    "find": hex_bytes,
    "id": lambda text: pair(text, " ", (U32, U16)),
    "key": one_of(set(INFO)),
    "marks": lambda text: [mark(item) for item in pieces(text, ";", empty=False)],
    "mode": one_of(MODES),
    "optimizations": all_of(OPTIMIZATIONS),
    "page": sheet,
    "pages": functools.partial(integers, most=U32),
    "prefix": hex_bytes,
    "quads": reals,
    "recipients": functools.partial(hex_bytes, empty=True),
    "restrictions": all_of(PERMISSIONS),
    "standards": all_of(STANDARDS),
    "starts": functools.partial(integers, most=U32),
    "usage": one_of(USAGES),
    "version": lambda text: pair(text, ".", (U8, U8)),
    **dict.fromkeys(("decoded_limit", "do", "object_limit"), integer),
    **dict.fromkeys(("image_quality", "quality"), functools.partial(integer, most=U8)),
    **dict.fromkeys(
        (
            "count",
            "depth_limit",
            "draws",
            "fit",
            "frame",
            "image_resolution",
            "index",
            "part",
            "resolution",
            "warning_limit",
        ),
        functools.partial(integer, most=U32),
    ),
    **dict.fromkeys(
        ("height", "opacity", "page_height", "page_width", "width", "x", "y"),
        real_number,
    ),
}


def parse(
    options: list[str],
    takes: set[str],
    needs: set[str],
    values: dict[str, Callable[[str], object]] | None = None,
) -> dict[str, str]:
    """Return the keys and values of `options`: keys of `takes`, `needs` among them.

    Each value must be of the grammar `VALUES`, or `values` for `format=` and
    `read=`, gives its key.
    """
    grammar = VALUES | (values or {})
    given: dict[str, str] = {}
    for arg in options:
        key, equals, value = arg.partition("=")
        # `cancel=N` is `cancel` letting N progress calls through.
        counted = key == "cancel" and INTEGER.fullmatch(value) is not None
        flag = key in FLAGS and not counted
        if key not in takes or flag == bool(equals) or key in given:
            msg = f"bad argument {arg!r}"
            raise ValueError(msg)
        if equals and not counted and key in grammar:
            try:
                grammar[key](value)
            except ValueError as error:
                msg = f"bad argument {arg!r}"
                raise ValueError(msg) from error
        given[key] = value
    if not needs <= given.keys():
        msg = f"needs {', '.join(sorted(needs - given.keys()))}"
        raise ValueError(msg)
    return given


def combine(given: dict[str, str]) -> None:
    """Fail unless save options have `saved` or `part=`, split ones `part=`."""
    saved = "saved" in given
    part = "part" in given

    def lone(keys: set[str]) -> bool:
        return any(key in given for key in keys - {"allow_loss"})

    if (
        (saved and part)
        or (lone(SAVE) and not saved and not part)
        or (lone(SPLIT) and not part)
        or ("allow_loss" in given and not saved and not part)
    ):
        msg = "save options need saved or part=, split options part=, and not both"
        raise ValueError(msg)


def after(allowed: int) -> Callable[[int, int], bool]:
    """Return a progress callback that returns false after `allowed` calls."""
    calls = [0]

    def update(_done: int, _total: int) -> bool:
        calls[0] += 1
        return calls[0] <= allowed

    return update


def bounded(allowed: int) -> Callable[[int, int], bool]:
    """Return a callback that stops after `allowed` calls or past a known total."""
    calls = after(allowed)

    def update(done: int, total: int) -> bool:
        return calls(done, total) and (total == 0 or done <= total)

    return update


def onward(allowed: int) -> Callable[[int, int], bool]:
    """Return `bounded(allowed)` that also stops on less done than a call before."""
    calls = bounded(allowed)
    most = [0]

    def update(done: int, total: int) -> bool:
        fell = done < most[0]
        most[0] = max(most[0], done)
        return calls(done, total) and not fell

    return update


class SaveOptions(TypedDict, total=False):
    """The save options a case gives; the others keep the binding's defaults."""

    allow_loss: bool
    break_signatures: bool
    cipher: Cipher
    color_space: ColorSpace
    image_quality: int
    image_resolution: int
    mode: SaveMode
    optimizations: list[Optimization]
    owner_password: str
    recipients: bytes
    restrictions: list[Permission]
    standards: list[Standard]
    user_password: str
    version: tuple[int, int]


def listed(text: str) -> list[str]:
    """Return the comma-separated names of `text`, none for empty."""
    return pieces(text, ",", empty=True)


def flag(_text: str) -> bool:
    """Give a flag's value: true."""
    return True


def chosen(
    given: dict[str, str], values: Mapping[str, Callable[[str], object]]
) -> dict[str, object]:
    """Each key of `values` among `given`, its value read by `values`."""
    return {key: read(given[key]) for key, read in values.items() if key in given}


# Each save option's value from its case value.
SAVE_VALUES: dict[str, Callable[[str], object]] = {
    "allow_loss": flag,
    "break_signatures": flag,
    "cipher": str,
    "color_space": str,
    "image_quality": integer,
    "image_resolution": integer,
    "mode": str,
    "optimizations": listed,
    "owner_password": str,
    "recipients": functools.partial(hex_bytes, empty=True),
    "restrictions": listed,
    "standards": listed,
    "user_password": str,
    "version": lambda text: pair(text, ".", (U8, U8)),
}


def save_options(given: dict[str, str]) -> SaveOptions:
    """Return the save options among `given`."""
    return cast("SaveOptions", chosen(given, SAVE_VALUES))


def save(
    document: starlightpdf.Document, sink: starlightpdf.Sink, given: dict[str, str]
) -> starlightpdf.SaveReport:
    """Save `document` to `sink` with the save options `given`, only those."""
    progress = onward(integer(given["cancel"] or "0")) if "cancel" in given else None
    return document.save(sink, progress, **save_options(given))


def twice(document: starlightpdf.Document, given: dict[str, str]) -> bytes:
    """Save `document` twice to memory; the bytes, failing unless both are the same."""
    saved = []
    for _ in range(2):
        sink = starlightpdf.Sink.in_memory()
        save(document, sink, given)
        saved.append(sink.take_bytes())
    if saved[0] != saved[1]:
        msg = "two saves give different bytes"
        raise ValueError(msg)
    return saved[0]


class OpenOptions(TypedDict, total=False):
    """The open options a case gives; the others keep the binding's defaults."""

    strict: bool
    password: str


def policy_of(given: dict[str, str]) -> starlightpdf.ResourcePolicy | None:
    """Return a policy of the limits `given`, if any."""
    limits = {key: integer(given[key]) for key in LIMITS if key in given}
    return starlightpdf.ResourcePolicy(**limits) if limits else None


def open_document(
    made: starlightpdf.Source, given: dict[str, str]
) -> starlightpdf.Document:
    """Open `made` with the open options `given`, only those."""
    options = cast("OpenOptions", chosen(given, {"strict": flag, "password": str}))
    return starlightpdf.Document.open(made, policy_of(given), **options)


def reopen(data: bytes, given: dict[str, str]) -> starlightpdf.Document:
    """Open `data` with the open options `given`."""
    return open_document(starlightpdf.Source.from_bytes(bytes=data), given)


class SplitOptions(TypedDict, total=False):
    """The split options a case gives; the others keep the binding's defaults."""

    allow_loss: bool
    by: SplitBy
    count: int
    starts: list[int]


def split(
    document: starlightpdf.Document, given: dict[str, str]
) -> list[starlightpdf.Document]:
    """Return the parts of `document` split as `given` says, only those."""
    values: dict[str, Callable[[str], object]] = {
        "allow_loss": flag,
        "by": str,
        "count": integer,
        "starts": integers,
    }
    return list(document.split(**cast("SplitOptions", chosen(given, values))))


def picked(
    document: starlightpdf.Document, given: dict[str, str]
) -> starlightpdf.Document:
    """Return part `part=` of `document` split as `given` says."""
    index = integer(given["part"])
    part = next(itertools.islice(split(document, given), index, None), None)
    if part is None:
        msg = f"no part {index}"
        raise ValueError(msg)
    return part


def family_given(family: str, options: list[str]) -> dict[str, str]:
    """Return the keys and values of `options` that `family` takes."""
    if family == "save":
        reads = {"read": one_of({"layout", "size", "warnings"})}
        return parse(options, OPEN | SAVE | {"closed", "read"}, set(), reads)
    if family == "split":
        return parse(options, OPEN | SPLIT | {"closed"}, set())
    takes, needs, _ = READS[family]
    reads = {"read": one_of(IMAGE_READS)}
    given = parse(
        options, OPEN | takes | {"saved", "part"} | SAVE | SPLIT, needs, reads
    )
    combine(given)
    return given


def perform(family: str, kind: str, args: list[str], expected: str = "") -> str:
    """Open the path first in `args` with the options after it; read as `family`.

    A save's `read=size` and `read=warnings` compare as `expected` says.
    """
    path, *options = args
    given = family_given(family, options)
    made = source(kind, path)
    document = open_document(made, given)
    set_info(document, given)
    if family in {"save", "split"} and "closed" in given:
        document.close()
    if family == "save" and "read" in given:
        return save_read(document, given, expected, made)
    if family == "save":
        report = save(document, starlightpdf.Sink.in_memory(), given)
        return ",".join(report.broken_signatures) or "ok"
    if family == "split":
        counts = [str(part.page_count) for part in split(document, given)]
        return " ".join(counts) or "none"
    if "saved" in given:
        document = reopen(twice(document, given), given)
    elif "part" in given:
        # There allow_loss is the split's.
        saving = {key: value for key, value in given.items() if key != "allow_loss"}
        document = reopen(twice(picked(document, given), saving), given)
    read = document

    def close() -> None:
        if "closed" in given:
            read.close()

    return READS[family][2](read, given, close)


def set_info(document: starlightpdf.Document, given: dict[str, str]) -> None:
    """Set the document information the `set_` options give, if any."""
    if any(key.startswith("set_") for key in given):
        document.set_info_dictionary(
            author=given.get("set_author"),
            created=given.get("set_created"),
            creator=given.get("set_creator"),
            keywords=given.get("set_keywords"),
            modified=given.get("set_modified"),
            producer=given.get("set_producer"),
            subject=given.get("set_subject"),
            title=given.get("set_title"),
        )


def save_read(
    document: starlightpdf.Document,
    given: dict[str, str],
    expected: str,
    made: starlightpdf.Source,
) -> str:
    """Read what a save with `given` does as `read=` says, `made` the source."""
    if given["read"] == "size":
        return size(document, given, expected)
    if given["read"] == "layout":
        return layout(twice(document, given))
    if given["read"] == "warnings":
        return within_render(document, open_document(made, given), given, expected)
    msg = f"save cannot read {given['read']}"
    raise ValueError(msg)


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


def within_render(
    document: starlightpdf.Document,
    fresh: starlightpdf.Document,
    given: dict[str, str],
    expected: str,
) -> str:
    """`within-render` when each warning a save with `given` records is a render's.

    By clause and message, one a render of every page of `fresh`, the same file
    opened again, records; else the clauses of those it does not.
    """
    if expected != WITHIN:
        msg = f"bad expected value {expected!r}"
        raise ValueError(msg)
    save(document, starlightpdf.Sink.in_memory(), given)
    saved = [(found.clause, found.message) for found in document.warnings]
    every_page(fresh, {})
    drawn = [(found.clause, found.message) for found in fresh.warnings]
    missing = [clause for clause, message in saved if (clause, message) not in drawn]
    return f"not in a render: {';'.join(missing)}" if missing else WITHIN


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


def cross_reference(saved: bytes) -> str:
    """`table` or `stream`: what the section `startxref` names is (7.5.4, 7.5.8)."""
    msg = "no cross-reference section at startxref"
    at = saved.rfind(b"startxref")
    if at < 0:
        raise ValueError(msg)
    after = saved[at + len(b"startxref") :].lstrip(WHITE.encode())
    digits = re.match(rb"[0-9]+", after)
    if digits is None:
        raise ValueError(msg)
    offset = int(digits.group())
    if offset > len(saved):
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


class RenderOptions(TypedDict, total=False):
    """The render options a case gives; the others keep the binding's defaults."""

    color_space: ColorSpace
    fit: int
    format: RasterFormat
    quality: int
    resolution: int
    usage: RenderUsage


# Each render option's value from its case value.
RENDER_VALUES: dict[str, Callable[[str], object]] = {
    "color_space": str,
    "fit": integer,
    "format": str,
    "quality": integer,
    "resolution": integer,
    "usage": str,
}


def render_options(given: dict[str, str]) -> RenderOptions:
    """Return the render options among `given`."""
    return cast("RenderOptions", chosen(given, RENDER_VALUES))


def matched(image: decode.Image, token: str) -> str:
    """Give `token` where `image` is within its tolerance, else the colour it has."""
    place, _, value = token.partition("=")
    colour, _, allowed = value.partition("~")
    column, _, row = place.partition(",")
    found = image.pixel(int(column), int(row))
    if found is None:
        return f"{place}=none"
    wanted = bytes.fromhex(colour)
    tolerance = int(allowed or "0")
    if tolerance > MOST_TOLERANCE:
        msg = f"bad tolerance {allowed!r}"
        raise ValueError(msg)
    close = len(found) == len(wanted) and all(
        abs(have - want) <= tolerance for have, want in zip(found, wanted, strict=True)
    )
    return token if close else f"{place}={found.hex()}"


def render(kind: str, args: list[str], expected: str) -> str:
    """Render the page as `args` say; its size and the pixels `expected` names.

    With `counted`, the pages are counted first; with `closed`, the document
    closes after getting the page.
    """
    path, *options = args
    if "saved" in options:
        return compared(source(kind, path), options, expected)
    # `cancel=N` is `cancel` letting N progress calls through.
    counts = [arg[len("cancel=") :] for arg in options if arg.startswith("cancel=")]
    if not all(re.fullmatch("[0-9]+", count) for count in counts):
        msg = f"bad cancel {counts!r}"
        raise ValueError(msg)
    allowed = [integer(count) for count in counts]
    named = ["cancel" if arg.startswith("cancel=") else arg for arg in options]
    values = {"format": one_of(RASTERS), "read": one_of({"warnings"})}
    given = parse(named, OPEN | RENDER | {"part"} | SPLIT, set(), values)
    if given.keys() & SPLIT and "part" not in given:
        msg = "split options need part="
        raise ValueError(msg)
    reads = given.get("read")
    code = expected.isascii() and expected.isalpha()
    if reads is None and not code and not re.fullmatch(PIXELS, expected):
        msg = f"bad expected value {expected!r}"
        raise ValueError(msg)
    chosen = render_options(given)
    document = open_document(source(kind, path), given)
    if "part" in given:
        document = picked(document, given)
    if "counted" in given:
        _ = document.page_count
    shown = document.page(index=integer(given.get("index", "0")))
    if "closed" in given:
        document.close()
    sink = starlightpdf.Sink.in_memory()
    stop = after(allowed[0] if allowed else 0) if "cancel" in given else None
    shown.render(sink, stop, **chosen)
    tokens = [] if code or reads else expected.split(" ")[1:]
    # Only the rows down to the lowest pixel named are unfiltered.
    rows = max(
        (int(token.partition("=")[0].partition(",")[2]) + 1 for token in tokens),
        default=0,
    )
    image = decode.read(sink.take_bytes(), rows)
    if image.jpeg != (given.get("format", "Png") == "Jpeg"):
        msg = "the file is of another format"
        raise ValueError(msg)
    if reads:
        return warnings(document, given)
    size = f"{image.width}x{image.height}"
    return " ".join([size, *(matched(image, token) for token in tokens)])


def compared(made: starlightpdf.Source, options: list[str], expected: str) -> str:
    """Render every page before and after a save, compared as `expected` says.

    `same` or `same~T`: every channel of every pixel within T (default 0) of the
    source's; `grey~T`: every pixel grey and within T of the source's rendered grey
    (10.4.2.2); an error code's name: as `same`. Gives `expected`, `same` for a code,
    when it holds, else what differs.
    """
    code = re.fullmatch("[A-Z][A-Za-z]*", expected) is not None
    if not code and not re.fullmatch("same(?:~[0-9]+)?|grey~[0-9]+", expected):
        msg = f"bad expected value {expected!r}"
        raise ValueError(msg)
    holds = "same" if code else expected
    own = {"resolution", "saved", "usage"}
    ours = [arg for arg in options if arg.partition("=")[0] in own]
    chosen = render_options(parse(ours, own, set()))
    others = [arg for arg in options if arg.partition("=")[0] not in own]
    given = parse(others, OPEN | SAVE | {"set_title"}, set())
    mode, _, allowed = holds.partition("~")
    tolerance = int(allowed) if allowed else 0
    if tolerance > MOST_TOLERANCE:
        msg = f"bad expected value {expected!r}"
        raise ValueError(msg)
    grey = mode == "grey"
    document = open_document(made, given)
    if "set_title" in given:
        document.set_info_dictionary(title=given["set_title"])
    chosen["color_space"] = "Gray" if grey else "Rgb"
    before = every_page(document, chosen)
    saved = reopen(twice(document, given), given)
    chosen["color_space"] = "Rgb"
    after = every_page(saved, chosen)
    if len(before) != len(after):
        return f"{len(after)} pages, not {len(before)}"
    faults = []
    for index, (earlier, later) in enumerate(zip(before, after, strict=True)):
        faults += page_faults(f"page {index}", earlier, later, tolerance, grey=grey)
    return "; ".join(faults) or holds


def page_faults(
    page: str,
    earlier: decode.Image,
    later: decode.Image,
    tolerance: int,
    *,
    grey: bool,
) -> list[str]:
    """Return how `later` differs from `earlier` as `compared` judges it."""
    if (earlier.width, earlier.height) != (later.width, later.height):
        size = f"{earlier.width}x{earlier.height}"
        return [f"{page}: {later.width}x{later.height}, not {size}"]
    faults = []
    coloured = differ = most = 0
    for at in range(later.width * later.height):
        was = earlier.samples[at * earlier.channels : (at + 1) * earlier.channels]
        now = later.samples[at * later.channels : (at + 1) * later.channels]
        if grey and now.count(now[0]) != len(now):
            coloured += 1
            continue
        worst = max(abs(old - new) for old, new in zip(was, now, strict=False))
        if worst > tolerance:
            differ += 1
            most = max(most, worst)
    if coloured:
        faults.append(f"{page}: {coloured} not grey")
    if differ:
        faults.append(f"{page}: {differ} differ by up to {most}")
    return faults


def every_page(
    document: starlightpdf.Document, options: RenderOptions
) -> list[decode.Image]:
    """Return each page of `document` rendered with `options` and read back."""
    images = []
    for index in range(document.page_count):
        sink = starlightpdf.Sink.in_memory()
        document.page(index=index).render(sink, None, **options)
        images.append(decode.read(sink.take_bytes()))
    return images


def sheets(args: list[str], takes: set[str]) -> tuple[list[Sheet], dict[str, str]]:
    """Return each `page=` of `args`, whose path is `-`, and their other keys."""
    path, *options = args
    if path != "-":
        msg = "takes the path -"
        raise ValueError(msg)
    pages = [arg for arg in options if arg.startswith("page=")]
    others = [arg for arg in options if not arg.startswith("page=")]
    return [sheet(arg.removeprefix("page=")) for arg in pages], parse(
        others, takes, set()
    )


def inserted(args: list[str]) -> str:
    """Create a document, insert each `page=[WxH][@I]`, save, reopen: each MediaBox."""
    found, _ = sheets(args, set())
    document = starlightpdf.Document.create()
    for options in found:
        document.insert_blank_page(**options)
    saved = reopen(twice(document, {}), {})
    return ";".join(
        rect(saved.page(index=index).boundary(kind="Media"))
        for index in range(saved.page_count)
    )


def created(args: list[str]) -> str:
    """Create a document of `version=`, insert each `page=[WxH][@I]`: its version.

    With `saved`, it is saved twice and reopened first.
    """
    found, given = sheets(args, {"saved", "version"})
    document = (
        starlightpdf.Document.create(version=pair(given["version"], ".", (U8, U8)))
        if "version" in given
        else starlightpdf.Document.create()
    )
    for options in found:
        document.insert_blank_page(**options)
    if "saved" in given:
        document = reopen(twice(document, {}), {})
    return version(document)


def string_end(syntax: str, at: int) -> int:
    """Return the index after the literal string at `syntax[at]`."""
    depth = 0
    end = at
    while end < len(syntax):
        if syntax[end] == "\\":
            end += 2
            continue
        depth += {"(": 1, ")": -1}.get(syntax[end], 0)
        end += 1
        if depth == 0:
            break
    return end


def tokens(syntax: str) -> list[str]:
    """Split PDF syntax into tokens, comments dropped (ISO 32000-2:2020, 7.2)."""
    found = []
    at = 0
    while at < len(syntax):
        character = syntax[at]
        end = at + 1
        if character == "(":
            end = string_end(syntax, at)
        elif syntax.startswith(("<<", ">>"), at):
            end = at + 2
        elif character == "<":
            end = syntax.find(">", at) + 1 or len(syntax)
        elif character in WHITE:
            at = end
            continue
        elif character == "%":
            while end < len(syntax) and syntax[end] not in "\r\n":
                end += 1
            at = end
            continue
        elif character not in DELIMITERS or character == "/":
            while end < len(syntax) and syntax[end] not in WHITE + DELIMITERS:
                end += 1
        found.append(syntax[at:end])
        at = end
    return found


def parse_object(words: list[str], at: int) -> tuple[Obj, int]:
    """Return the object at `words[at]` and the index after it."""
    first = words[at]
    if first == "<<":
        entries: dict[str, Obj] = {}
        at += 1
        while words[at] != ">>":
            key = words[at]
            if not key.startswith("/"):
                msg = f"a dictionary key without /: {key}"
                raise ValueError(msg)
            value, at = parse_object(words, at + 1)
            # Of two entries of one key, the first counts, as in R.
            entries.setdefault(key[1:], value)
        return entries, at + 1
    if first == "[":
        items: list[Obj] = []
        at += 1
        while words[at] != "]":
            item, at = parse_object(words, at)
            items.append(item)
        return items, at + 1
    if first.startswith("/"):
        return Name(first[1:]), at + 1
    if (
        INTEGER.fullmatch(first)
        and words[at + 1 : at + 2] != []
        and INTEGER.fullmatch(words[at + 1])
        and words[at + 2 : at + 3] == ["R"]
    ):
        return Ref(int(first), int(words[at + 1])), at + 3
    return first, at + 1


def object_at(document: starlightpdf.Document, found: Ref) -> Obj:
    """Return the object `found`, parsed."""
    syntax = document.object(
        starlightpdf.ObjectId(number=found.number, generation=found.generation)
    )
    return parse_object(tokens(syntax), 0)[0]


def resolve(document: starlightpdf.Document, value: Obj | None) -> Obj:
    """Return the object `value` is, read when it is a reference."""
    if value is None:
        msg = "a needed entry is missing"
        raise ValueError(msg)
    return object_at(document, value) if isinstance(value, Ref) else value


def entry(dictionary: Obj, key: str) -> Obj | None:
    """Return the value of `key` in `dictionary`, if any."""
    return dictionary.get(key) if isinstance(dictionary, dict) else None


def text(value: Obj | None) -> str:
    """Return the token `value` is; a name without its slash."""
    if isinstance(value, Name):
        return value.value
    if isinstance(value, str):
        return value
    msg = "a needed name or number is missing"
    raise ValueError(msg)


def string_bytes(token: str) -> bytes:
    """Return the bytes of a string token (ISO 32000-2:2020, 7.3.4)."""
    if token.startswith("<"):
        digits = "".join(token[1:-1].replace("\0", " ").split())
        return bytes.fromhex(digits + "0" * (len(digits) % 2))
    escapes = {"n": b"\n", "r": b"\r", "t": b"\t", "b": b"\b", "f": b"\f"}
    out = bytearray()
    pattern = r"\\(?:[0-7]{1,3}|\r\n|.)|[^\\]"
    for match in re.finditer(pattern, token[1:-1], re.DOTALL):
        part = match.group()
        if not part.startswith("\\"):
            out += part.encode("latin-1")
        elif part[1] in "01234567":
            out.append(int(part[1:], 8) & 0xFF)
        elif part[1:] not in {"\r", "\n", "\r\n"}:
            out += escapes.get(part[1:], part[1:].encode("latin-1"))
    return bytes(out)


def color_space(document: starlightpdf.Document, value: Obj | None) -> str:
    """Return the color space `value` names (ISO 32000-2:2020, 8.6)."""
    resolved = resolve(document, value)
    if not isinstance(resolved, list):
        return text(resolved)
    family = text(resolved[0])
    if family == "ICCBased":
        profile = resolve(document, resolved[1])
        return f"ICCBased {number(float(text(entry(profile, 'N'))))}"
    if family == "Indexed":
        _, base, high, lookup = resolved
        table = (
            stream_bytes(document, as_id(lookup), decode=True)
            if isinstance(lookup, Ref)
            else string_bytes(text(lookup))
        )
        return (
            f"Indexed {color_space(document, base)} "
            f"{number(float(text(high)))} {table.hex()}"
        )
    return family


def icc(document: starlightpdf.Document, value: Obj | None) -> Ref | None:
    """Return the ICC profile of the color space `value` or its `Indexed` base."""
    resolved = resolve(document, value)
    if not isinstance(resolved, list):
        return None
    family = text(resolved[0])
    if family == "ICCBased" and isinstance(resolved[1], Ref):
        return resolved[1]
    return icc(document, resolved[1]) if family == "Indexed" else None


def as_id(found: Ref) -> starlightpdf.ObjectId:
    """`found` as an object identifier."""
    return starlightpdf.ObjectId(number=found.number, generation=found.generation)


def rounded(value: float) -> str:
    """Round `value` to 4 fraction digits; no trailing zeros or point, -0 as 0."""
    fixed = f"{value:.4f}".rstrip("0").rstrip(".")
    return "0" if fixed == "-0" else fixed


def painted(document: starlightpdf.Document, page_object: Obj) -> tuple[str, str]:
    """Return the name the last `Do` paints and the CTM at each `Do` (8.3.4)."""
    contents = entry(page_object, "Contents")
    refs = contents if isinstance(contents, list) else [contents]
    content = b"\n".join(
        stream_bytes(document, as_id(item), decode=True)
        for item in refs
        if isinstance(item, Ref)
    )
    states: list[list[float]] = []
    current = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]
    operands: list[str] = []
    last: str | None = None
    ctms: list[str] = []
    for word in tokens(content.decode("latin-1")):
        if word == "q":
            states.append(current)
        elif word == "Q" and states:
            current = states.pop()
        elif word == "cm":
            ma, mb, mc, md, me, mf = (float(operand) for operand in operands[-6:])
            ca, cb, cc, cd, ce, cf = current
            current = [
                ma * ca + mb * cc,
                ma * cb + mb * cd,
                mc * ca + md * cc,
                mc * cb + md * cd,
                me * ca + mf * cc + ce,
                me * cb + mf * cd + cf,
            ]
        elif word == "Do":
            if not operands or not operands[-1].startswith("/"):
                msg = "a Do without a name"
                raise ValueError(msg)
            last = operands[-1].removeprefix("/")
            ctms.append(" ".join(rounded(value) for value in current))
        if word[:1].isalpha() or word[:1] in {"'", '"'}:
            operands.clear()
        else:
            operands.append(word)
    if last is None:
        msg = "no Do in the page's content"
        raise ValueError(msg)
    return last, ";".join(ctms)


def image_read(document: starlightpdf.Document, index: int, read: str) -> str:
    """Return what `read` gives of the image the last `Do` paints on kid `index`."""
    page_object = kid(document, index)
    label, ctm = painted(document, page_object)
    return image_value(document, xobject(document, page_object, label), read, ctm)


def xobject(document: starlightpdf.Document, page_object: Obj, label: str) -> Ref:
    """Return the XObject `label` names in `page_object`'s resources."""
    resources = resolve(document, entry(page_object, "Resources"))
    found = entry(resolve(document, entry(resources, "XObject")), label)
    if not isinstance(found, Ref):
        msg = f"no XObject /{label} on the page"
        raise TypeError(msg)
    return found


def image_value(
    document: starlightpdf.Document, found: Ref, read: str, ctm: str | None
) -> str:
    """Return what `read` gives of the image `found`; `matrix`, a drawn one's `ctm`."""
    image = object_at(document, found)
    if entry(image, "Subtype") != Name("Image"):
        msg = f"{found.number} {found.generation} is not an image XObject"
        raise TypeError(msg)
    mask = entry(image, "SMask")

    def digest(value: Obj | None, *, decoding: bool = True) -> str:
        if not isinstance(value, Ref):
            return "none"
        return hashlib.sha256(
            stream_bytes(document, as_id(value), decode=decoding)
        ).hexdigest()

    def integer(key: str, of: Obj = image) -> str:
        return number(float(text(entry(of, key))))

    def matrix() -> str:
        if ctm is None:
            msg = "only a drawn image reads matrix"
            raise ValueError(msg)
        return ctm

    def mask_size() -> str:
        if not isinstance(mask, Ref):
            return "none"
        found_mask = object_at(document, mask)
        return f"{integer('Width', found_mask)} {integer('Height', found_mask)}"

    reads: dict[str, Callable[[], str]] = {
        "matrix": matrix,
        "decode": lambda: decode_array(entry(image, "Decode")),
        "size": lambda: f"{integer('Width')} {integer('Height')}",
        "bits": lambda: integer("BitsPerComponent"),
        "color_space": lambda: color_space(document, entry(image, "ColorSpace")),
        "filter": lambda: filters(entry(image, "Filter")),
        "raw_sha256": lambda: digest(found, decoding=False),
        "samples_sha256": lambda: digest(found),
        "mask_samples_sha256": lambda: digest(mask),
        "mask_raw_sha256": lambda: digest(mask, decoding=False),
        "mask_size": mask_size,
        "icc_sha256": lambda: digest(icc(document, entry(image, "ColorSpace"))),
    }
    return reads[read]()


def decode_array(value: Obj | None) -> str:
    """Return the `Decode` numbers, or `none` (ISO 32000-2:2020, 8.9.5.2)."""
    if value is None:
        return "none"
    if not isinstance(value, list):
        msg = "Decode is not an array"
        raise TypeError(msg)
    return " ".join(number(float(text(item))) for item in value)


def filters(value: Obj | None) -> str:
    """Return the `Filter` names, or `none` (ISO 32000-2:2020, 7.4)."""
    if value is None:
        return "none"
    return " ".join(
        text(item) for item in (value if isinstance(value, list) else [value])
    )


IMAGE_READS = {
    "bits",
    "color_space",
    "decode",
    "filter",
    "icc_sha256",
    "mask_raw_sha256",
    "mask_samples_sha256",
    "mask_size",
    "matrix",
    "raw_sha256",
    "samples_sha256",
    "size",
}


class DrawOptions(TypedDict, total=False):
    """The draw options a case gives; the others keep the binding's defaults."""

    x: float
    y: float
    width: float
    height: float
    ignore_orientation: bool
    format: ImageFormat
    frame: int
    opacity: float


# Each draw option's value from its case value.
DRAW_VALUES: dict[str, Callable[[str], object]] = {
    "x": real_number,
    "y": real_number,
    "width": real_number,
    "height": real_number,
    "ignore_orientation": flag,
    "format": str,
    "frame": integer,
    "opacity": real_number,
}


def drawn(args: list[str]) -> str:
    """Draw the image first in `args` `draws=` times on a page; save, reopen, read."""
    path, *options = args
    values = {"format": one_of(FORMATS), "read": one_of(IMAGE_READS)}
    given = parse(options, DRAW, {"read"}, values)
    index = integer(given.get("index", "0"))
    if "on" in given:
        document = open_document(source("bytes", given["on"]), given)
        new = document.page(index=index)
    else:
        document = starlightpdf.Document.create(policy_of(given))
        size = {"page_width": real_number, "page_height": real_number}
        found = chosen(given, size)
        new = document.insert_blank_page(
            **cast(
                "Sheet",
                {key.removeprefix("page_"): value for key, value in found.items()},
            )
        )
    image = source("bytes", path)
    drawing = cast("DrawOptions", chosen(given, DRAW_VALUES))
    for _ in range(max(integer(given.get("draws", "1")), 1)):
        if "mask" in given:
            new.draw_image(image, source("bytes", given["mask"]), **drawing)
        else:
            new.draw_image(image, **drawing)
    return image_read(reopen(twice(document, {}), given), index, given["read"])


ANNOTATE = {"closed", "color", "delete", "height", "index", "kind", "quads", "saved"}
ANNOTATE |= {"width", "x", "y"}
REDACT = {"bytes", "cancel", "cipher", "closed", "do", "except", "index", "marks"}
REDACT |= {"mode", "pages", "read"}
# Each read= of redact, and whether it takes index=.
REDACT_READS = {
    "annotations": True,
    "image_raw": False,
    "image_samples": False,
    "mask_samples": False,
    "ok": False,
    "painted": True,
    "pixels": True,
    "points": True,
    "render": True,
    "text": False,
    "thumb": True,
}
IMAGE_SAMPLES = {"image_raw", "image_samples", "mask_samples"}
DEPTH = 16  # Deepest nesting of forms whose points are counted.
QUAD = 8  # Numbers of a quadrilateral (ISO 32000-2:2020, 12.5.6.10).
PLACE = 4  # Numbers of x,y,w,h.
COLOUR = re.compile("[0-9a-f]{6}")
# An inline image's data, from ID to EI (ISO 32000-2:2020, 8.9.7).
INLINE = re.compile(
    rb"(?:(?<=[\0\t\n\f\r ])|^)ID[\0\t\n\f\r ]"
    rb".*?(?<=[\0\t\n\f\r ])EI(?=[\0\t\n\f\r ]|\Z)",
    re.DOTALL,
)
# The points each path operator takes (ISO 32000-2:2020, 8.5.2.1).
COORDINATES = {"m": 2, "l": 2, "v": 4, "y": 4, "c": 6}
Matrix: TypeAlias = tuple[float, float, float, float, float, float]
IDENTITY: Matrix = (1.0, 0.0, 0.0, 1.0, 0.0, 0.0)
NUMBER = re.compile(r"[+-]?(?:[0-9]+\.?[0-9]*|\.[0-9]+)")
HEX = re.compile("(?:[0-9A-Fa-f]{2})+")
STRING = re.compile(r"\(.*\)|<[0-9A-Fa-f\0\t\n\f\r ]*>", re.DOTALL)


class Area(NamedTuple):
    """An axis-aligned area between two x and two y."""

    left: float
    low: float
    right: float
    high: float

    def holds(self, x: float, y: float) -> bool:
        """Whether `x`, `y` is inside, not on the edge."""
        return self.left < x < self.right and self.low < y < self.high

    def overlaps(self, column: int, row: int) -> bool:
        """Whether the unit square from `column`, `row` overlaps the area."""
        return (
            column + 1 > self.left
            and column < self.right
            and row + 1 > self.low
            and row < self.high
        )

    def user(self, crop: starlightpdf.Rect) -> Area:
        """Map the area to user space of an unrotated page cropped to `crop`."""
        top = crop.y + crop.height
        return Area(
            crop.x + self.left, top - self.high, crop.x + self.right, top - self.low
        )


class Scene(NamedTuple):
    """A document and its marks in default user space, whose points are counted."""

    document: starlightpdf.Document
    marks: list[Area]


class Applied(NamedTuple):
    """A document whose marks were applied, saved and reopened, and what came before."""

    document: starlightpdf.Document
    saved: bytes
    marks: list[Area]
    before: decode.Image | None


def places(text: str) -> list[float]:
    """Return the numbers of `x,y,w,h`."""
    values = reals(text)
    if len(values) != PLACE:
        msg = f"bad area {text!r}"
        raise ValueError(msg)
    return values


def area(place: list[float]) -> Area:
    """Return the area `x,y,w,h`."""
    x, y, width, height = place
    return Area(x, y, x + width, y + height)


def mark(text: str) -> tuple[int, list[float], str]:
    """Return the page, area and `#rrggbb` or empty of `page@x,y,w,h[@rrggbb]`."""
    page_index, place, *colour = text.split("@")
    if len(colour) > 1 or (colour and not COLOUR.fullmatch(colour[0])):
        msg = f"bad mark {text!r}"
        raise ValueError(msg)
    return integer(page_index, U32), places(place), f"#{colour[0]}" if colour else ""


def joined(values: list[float]) -> str:
    """`values` rounded and comma-separated."""
    return ",".join(rounded(value) for value in values)


def listing(document: starlightpdf.Document, index: int) -> tuple[str, list[Area]]:
    """Return page `index`'s annotations as a case gives them, and its marks."""
    items: list[str] = []
    marks: list[Area] = []
    for annotation in document.page(index=index).annotations:
        info = annotation.info
        place = [info.x, info.y, info.width, info.height]
        quads = list(info.quads)
        item = f"{info.kind} {joined(place)}"
        if quads:
            item += f" q={joined(quads)}"
        if info.color:
            item += f" c={info.color.removeprefix('#')}"
        items.append(item)
        if info.kind != "Redact":
            continue
        if not quads:
            marks.append(area(place))
        for start in range(0, len(quads), QUAD):
            xs, ys = (
                quads[start : start + QUAD : 2],
                quads[start + 1 : start + QUAD : 2],
            )
            marks.append(Area(min(xs), min(ys), max(xs), max(ys)))
    return ";".join(items) or "none", marks


def survey(document: starlightpdf.Document) -> tuple[str, list[list[Area]]]:
    """Every page's annotations and marks."""
    found = [listing(document, index) for index in range(document.page_count)]
    return "|".join(shown for shown, _ in found), [marks for _, marks in found]


class MarkOptions(TypedDict, total=False):
    """A mark's options a case gives; the others keep the binding's defaults."""

    x: float
    y: float
    width: float
    height: float
    quads: list[float]
    color: str


# Each mark option's value from its case value.
MARK_VALUES: dict[str, Callable[[str], object]] = {
    "x": real_number,
    "y": real_number,
    "width": real_number,
    "height": real_number,
    "quads": reals,
    "color": str,
}


def annotate(kind: str, args: list[str]) -> str:
    """Add and delete as `args` say, saving if `saved`; page `index=`'s annotations.

    With `closed`, the document closes after getting the page.
    """
    path, *options = args
    given = parse(options, OPEN | ANNOTATE, {"index"})
    adding = {"x", "y", "width", "height", "quads", "color"} & given.keys()
    if (adding and "kind" not in given) or given.get("kind", "Redact") != "Redact":
        msg = "a mark needs kind=Redact"
        raise ValueError(msg)
    document = open_document(source(kind, path), given)
    index = integer(given["index"])
    shown = document.page(index=index)
    if "closed" in given:
        document.close()
    if "kind" in given:
        marking = cast("MarkOptions", chosen(given, MARK_VALUES))
        shown.add_annotation(None, kind="Redact", **marking)
    if "delete" in given:
        present = list(shown.annotations)
        for nth in integers(given["delete"], empty=False):
            if nth >= len(present):
                msg = f"no annotation {nth}"
                raise ValueError(msg)
            present[nth].delete()
    if "saved" in given:
        document = reopen(twice(document, {}), given)
    return listing(document, index)[0]


def unfiltered(names: str, raw: bytes) -> bytes:
    """`raw` decoded through the filters `names`: none or FlateDecode (RFC 1950)."""
    if names == "none":
        return raw
    if names == "FlateDecode":
        return decode.inflate(raw)
    msg = f"a stream filtered by {names}"
    raise ValueError(msg)


def decoded(document: starlightpdf.Document, found: Ref) -> bytes:
    """Return the data of the stream `found`, inflated by the runner."""
    dictionary = object_at(document, found)
    if entry(dictionary, "DecodeParms") is not None:
        msg = "a stream with DecodeParms"
        raise ValueError(msg)
    raw = stream_bytes(document, as_id(found), decode=False)
    return unfiltered(filters(entry(dictionary, "Filter")), raw)


def kept_secret(saved: bytes) -> None:
    """Fail when SECRET is in `saved`, a stream of it or a string either holds.

    Streams are inflated, others searched as stored (7.3.4, 7.3.8, 12.5.6.23).
    """
    found, outside = stored(saved)
    words = tokens(outside.decode("latin-1"))
    places = [saved]
    for names, data in found:
        stream = unfiltered(names, data) if names == "FlateDecode" else data
        words += content_tokens(stream)
        places.append(stream)
    places += [string_bytes(word) for word in words if STRING.fullmatch(word)]
    if any(b"SECRET" in place for place in places):
        msg = "SECRET in the saved file"
        raise ValueError(msg)


def streams(saved: bytes) -> list[bytes]:
    """Return each stream of the file `saved`, decoded by the runner (7.3.8)."""
    return [unfiltered(names, data) for names, data in stored(saved)[0]]


def stored(saved: bytes) -> tuple[list[tuple[str, bytes]], bytes]:
    """Return each stream of `saved`: filters, data as stored; and the rest (7.3.8)."""
    found = []
    outside = bytearray()
    kept = 0
    start_at = 0
    while (at := saved.find(b"stream", start_at)) >= 0:
        after_keyword = start_at = at + len(b"stream")
        head_end = at
        while head_end > 0 and saved[head_end - 1] in b"\t\n\f\r ":
            head_end -= 1
        if not saved.endswith(b">>", 0, head_end):
            continue
        if saved.startswith(b"\r\n", after_keyword):
            begin = after_keyword + len(b"\r\n")
        elif saved.startswith(b"\n", after_keyword):
            begin = after_keyword + len(b"\n")
        else:
            continue
        end = saved.find(b"endstream", begin)
        if end < 0:
            msg = "a stream without endstream"
            raise ValueError(msg)
        start_at = end + len(b"endstream")
        data = saved[begin:end]
        opened = saved.rfind(b"obj", 0, head_end)
        head_start = opened + len(b"obj") if opened >= 0 else 0
        syntax = saved[head_start:head_end].decode("latin-1")
        dictionary = parse_object(tokens(syntax), 0)[0]
        # A direct Length ends the data; else it may end in an end-of-line (7.3.8.1).
        length = entry(dictionary, "Length")
        if isinstance(length, str) and length.isdigit():
            data = data[: int(length)]
        else:
            for eol in (b"\r\n", b"\n", b"\r"):
                if data.endswith(eol):
                    data = data[: -len(eol)]
                    break
        outside += saved[kept:begin]
        kept = end
        found.append((filters(entry(dictionary, "Filter")), data))
    outside += saved[kept:]
    return found, bytes(outside)


def found_text(saved: bytes, needle: bytes) -> str:
    """Tell if `needle` or its hex is in `saved`, a decoded stream or its text."""
    lower = needle.hex().encode()
    forms = (needle, lower, lower.upper())
    places_ = [saved]
    for stream in streams(saved):
        places_ += [shown_text(stream), stream]
    present = any(form in place for place in places_ for form in forms)
    return "present" if present else "absent"


def content_tokens(content: bytes) -> list[str]:
    """Split `content` into tokens, inline images' data left out (8.9.7)."""
    return tokens(INLINE.sub(b"ID EI", content).decode("latin-1"))


def shown_text(content: bytes) -> bytes:
    """Join the strings that Tj, TJ, ' and " in `content` show (9.4.3)."""
    joined = bytearray()
    strings: list[str] = []
    for word in content_tokens(content):
        if is_operator(word):
            if word in {"Tj", "TJ", "'", '"'}:
                joined += b"".join(string_bytes(found) for found in strings)
            strings.clear()
        elif STRING.fullmatch(word):
            strings.append(word)
    return bytes(joined)


def is_operator(word: str) -> bool:
    """Whether `word` is an operator (7.8.2)."""
    return word[:1].isalpha() or word[:1] in {"'", '"'}


def kid(document: starlightpdf.Document, index: int) -> Obj:
    """Return the page object of kid `index` of the root page tree node."""
    catalog = document.catalog
    root = object_at(document, Ref(catalog.number, catalog.generation))
    kids = resolve(document, entry(resolve(document, entry(root, "Pages")), "Kids"))
    if not isinstance(kids, list) or index >= len(kids):
        msg = f"no kid {index}"
        raise ValueError(msg)
    return resolve(document, kids[index])


def contents(document: starlightpdf.Document, value: Obj | None) -> bytes:
    """Return the contents `value` names, decoded, each followed by a newline."""
    items = value if isinstance(value, list) else [value]
    return b"".join(
        decoded(document, item) + b"\n" for item in items if isinstance(item, Ref)
    )


def named(
    document: starlightpdf.Document, resources: Obj | None, category: str, key: str
) -> Obj | None:
    """Return the value `key` names in `category` of `resources`, if any."""
    if resources is None:
        return None
    items = entry(resolve(document, resources), category)
    return None if items is None else entry(resolve(document, items), key)


def numbers(operands: list[str], count: int) -> list[float]:
    """Return the last `count` of `operands` as numbers."""
    if len(operands) < count:
        msg = f"an operator takes {count} numbers"
        raise ValueError(msg)
    return [float(operand) for operand in operands[len(operands) - count :]]


def product(first: Matrix, second: Matrix) -> Matrix:
    """Multiply `first` by `second` (8.3.4)."""
    ma, mb, mc, md, me, mf = first
    ca, cb, cc, cd, ce, cf = second
    return (
        ma * ca + mb * cc,
        ma * cb + mb * cd,
        mc * ca + md * cc,
        mc * cb + md * cd,
        me * ca + mf * cc + ce,
        me * cb + mf * cd + cf,
    )


def real(token: str) -> float:
    """Return the number `token` (7.3.3)."""
    if not NUMBER.fullmatch(token):
        msg = f"not a number: {token}"
        raise ValueError(msg)
    return float(token)


def matrix_of(values: list[float]) -> Matrix:
    """Return the matrix of 6 `values`."""
    ma, mb, mc, md, me, mf = values
    return (ma, mb, mc, md, me, mf)


def path_points(word: str, operands: list[str]) -> list[float]:
    """Return the coordinates of path operator `word`, a corner each of `re`."""
    if word in COORDINATES:
        return numbers(operands, COORDINATES[word])
    if word == "re":
        x, y, width, height = numbers(operands, PLACE)
        return [x, y, x + width, y, x, y + height, x + width, y + height]
    return []


def count(marks: list[Area], ctm: Matrix, coordinates: list[float]) -> int:
    """How many points of `coordinates`, mapped by `ctm`, lie inside `marks`."""
    ma, mb, mc, md, me, mf = ctm
    pairs = zip(coordinates[::2], coordinates[1::2], strict=True)
    return sum(
        any(mark.holds(ma * x + mc * y + me, mb * x + md * y + mf) for mark in marks)
        for x, y in pairs
    )


def walk(
    scene: Scene, content: bytes, resources: Obj | None, ctm: Matrix, depth: int
) -> int:
    """Count the points of `content` inside the marks, through cm and forms."""
    states: list[Matrix] = []
    current = ctm
    operands: list[str] = []
    inside = 0
    for word in content_tokens(content):
        if word == "q":
            states.append(current)
        elif word == "Q" and states:
            current = states.pop()
        elif word == "cm":
            current = product(matrix_of(numbers(operands, len(IDENTITY))), current)
        elif word == "Do":
            label = operands[-1].removeprefix("/") if operands else ""
            inside += form(scene, label, resources, current, depth)
        else:
            inside += count(scene.marks, current, path_points(word, operands))
        if is_operator(word):
            operands.clear()
        else:
            operands.append(word)
    return inside


def form(
    scene: Scene, label: str, resources: Obj | None, ctm: Matrix, depth: int
) -> int:
    """Count the points inside the marks of the form `label` names, if one."""
    found = named(scene.document, resources, "XObject", label)
    if not isinstance(found, Ref):
        msg = f"no XObject /{label}"
        raise TypeError(msg)
    dictionary = object_at(scene.document, found)
    if entry(dictionary, "Subtype") != Name("Form"):
        return 0
    if depth >= DEPTH:
        msg = "forms nest too deep"
        raise ValueError(msg)
    given = entry(dictionary, "Matrix")
    matrix = IDENTITY
    if isinstance(given, list):
        matrix = matrix_of([real(text(item)) for item in given])
    own = entry(dictionary, "Resources")
    inner = own if own is not None else resources
    content = decoded(scene.document, found)
    return walk(scene, content, inner, product(matrix, ctm), depth + 1)


def points(document: starlightpdf.Document, index: int, marks: list[Area]) -> str:
    """Path points of page `index` strictly inside `marks` (8.5.2.1)."""
    shown = document.page(index=index)
    if shown.rotation != 0:
        msg = "points needs an unrotated page"
        raise ValueError(msg)
    crop = shown.boundary(kind="Crop")
    page_object = kid(document, index)
    scene = Scene(document, [found.user(crop) for found in marks])
    content = contents(document, entry(page_object, "Contents"))
    return str(walk(scene, content, entry(page_object, "Resources"), IDENTITY, 0))


def painted_images(
    document: starlightpdf.Document, index: int
) -> tuple[list[tuple[Ref, Obj]], int]:
    """Each image a Do of page `index` paints, and its inline images (8.8, 8.9.7)."""
    page_object = kid(document, index)
    resources = entry(page_object, "Resources")
    operands: list[str] = []
    images: list[tuple[Ref, Obj]] = []
    inline = 0
    for word in content_tokens(contents(document, entry(page_object, "Contents"))):
        if word == "BI":
            inline += 1
        if word == "Do":
            label = operands[-1].removeprefix("/") if operands else ""
            found = named(document, resources, "XObject", label)
            if isinstance(found, Ref):
                image = object_at(document, found)
                if entry(image, "Subtype") == Name("Image"):
                    images.append((found, image))
        if is_operator(word):
            operands.clear()
        else:
            operands.append(word)
    return images, inline


def stencil(dictionary: Obj, samples: bytes) -> bytes:
    """Return a stencil mask's samples, 1 for masked whatever its Decode."""
    ends = entry(dictionary, "Decode")
    if not isinstance(ends, list) or [number(float(text(end))) for end in ends] != [
        "1",
        "0",
    ]:
        return samples
    width = int(text(entry(dictionary, "Width")))
    stride = max((width + 7) // 8, 1)
    flipped = bytearray(samples)
    for start in range(0, len(flipped), stride):
        for column in range(width):
            at = start + column // 8
            if column // 8 < stride and at < len(flipped):
                flipped[at] ^= 0x80 >> (column % 8)
    return bytes(flipped)


def mask_samples(document: starlightpdf.Document, image: Obj, found: Ref) -> str:
    """Return the samples of an image's soft, explicit or stencil mask, or its key."""
    soft = entry(image, "SMask")
    if isinstance(soft, Ref):
        return decoded(document, soft).hex()
    explicit = entry(image, "Mask")
    if isinstance(explicit, Ref):
        return stencil(object_at(document, explicit), decoded(document, explicit)).hex()
    if isinstance(explicit, list):
        return "key " + " ".join(number(float(text(item))) for item in explicit)
    if entry(image, "ImageMask") == "true":
        return stencil(image, decoded(document, found)).hex()
    return "none"


def image_after(document: starlightpdf.Document, given: dict[str, str]) -> str:
    """Read `read=` of the `do=`-th image page 0 paints."""
    images, _ = painted_images(document, 0)
    at = integer(given["do"])
    if at >= len(images):
        msg = f"no image {at}"
        raise ValueError(msg)
    found, image = images[at]
    if given["read"] == "image_raw":
        raw = stream_bytes(document, as_id(found), decode=False)
        return hashlib.sha256(raw).hexdigest()
    if given["read"] == "image_samples":
        return decoded(document, found).hex()
    return mask_samples(document, image, found)


def rendered(document: starlightpdf.Document, index: int) -> decode.Image:
    """Page `index` rendered at the defaults and read back."""
    sink = starlightpdf.Sink.in_memory()
    document.page(index=index).render(sink)
    return decode.read(sink.take_bytes())


def same(applied: Applied, index: int, excluded: list[Area]) -> str:
    """Compare the renders before and after outside `excluded`."""
    earlier, later = applied.before, rendered(applied.document, index)
    size = (later.width, later.height, later.channels)
    if earlier is None or (earlier.width, earlier.height, earlier.channels) != size:
        msg = "no render before, or one of another size"
        raise ValueError(msg)
    differ = sum(
        earlier.pixel(column, row) != later.pixel(column, row)
        for row in range(later.height)
        for column in range(later.width)
        if not any(found.overlaps(column, row) for found in excluded)
    )
    return "same" if differ == 0 else f"{differ} differ"


def snapshot(document: starlightpdf.Document, given: dict[str, str]) -> bytes:
    """Return the bytes `document` saves to with the `cipher` of `given`."""
    sink = starlightpdf.Sink.in_memory()
    save(document, sink, {key: given[key] for key in ("cipher",) if key in given})
    return sink.take_bytes()


def redact_given(options: list[str], expected: str) -> tuple[dict[str, str], int]:
    """Check a redact case's keys; they and the calls `cancel=N` lets through."""
    counts = [
        arg.removeprefix("cancel=") for arg in options if arg.startswith("cancel=")
    ]
    if not all(re.fullmatch("[0-9]+", found) for found in counts):
        msg = f"bad cancel {counts!r}"
        raise ValueError(msg)
    named_ = ["cancel" if arg.startswith("cancel=") else arg for arg in options]
    given = parse(named_, OPEN | REDACT, {"read"}, {"read": one_of(set(REDACT_READS))})
    read = given["read"]
    code = expected.isascii() and expected.isalpha()
    if (
        ("index" in given and not REDACT_READS[read])
        or ("bytes" in given) != (read == "text")
        or ("do" in given) != (read in IMAGE_SAMPLES)
        or ("except" in given and read != "pixels")
        or (read == "render" and not code and not re.fullmatch(PIXELS, expected))
    ):
        msg = f"keys that do not go together, or a bad expected value {expected!r}"
        raise ValueError(msg)
    return given, integer(counts[0]) if counts else 0


def redact_read(applied: Applied, given: dict[str, str], expected: str) -> str:
    """Read `read=` of the document redacted."""
    document, index = applied.document, integer(given.get("index", "0"))
    excluded = [
        area(places(item)) for item in pieces(given.get("except", ""), ";", empty=True)
    ]

    def thumb() -> str:
        return "none" if entry(kid(document, index), "Thumb") is None else "kept"

    def counted() -> str:
        images, inline = painted_images(document, index)
        return f"images={len(images)} inline={inline}"

    def shown() -> str:
        image = rendered(document, index)
        named_pixels = expected.split(" ")[1:]
        size = f"{image.width}x{image.height}"
        return " ".join([size, *(matched(image, token) for token in named_pixels)])

    reads: dict[str, Callable[[], str]] = {
        "ok": lambda: "ok",
        "text": lambda: found_text(applied.saved, bytes.fromhex(given["bytes"])),
        "annotations": lambda: listing(document, index)[0],
        "thumb": thumb,
        "painted": counted,
        "points": lambda: points(document, index, applied.marks),
        "pixels": lambda: same(applied, index, [*applied.marks, *excluded]),
        "render": shown,
    }
    return reads.get(given["read"], lambda: image_after(document, given))()


def redact(kind: str, args: list[str], expected: str) -> str:
    """Add the marks, apply them, save, reopen and read; or the code of a failure.

    With `closed`, the document closes right before applying.
    """
    path, *options = args
    given, allowed = redact_given(options, expected)
    document = open_document(source(kind, path), given)
    marks = [mark(item) for item in pieces(given.get("marks", ""), ";", empty=True)]
    for page_index, (x, y, width, height), colour in marks:
        marking: MarkOptions = {"x": x, "y": y, "width": width, "height": height}
        if colour:
            marking["color"] = colour
        document.page(index=page_index).add_annotation(None, kind="Redact", **marking)
    listed, areas = survey(document)
    index = integer(given.get("index", "0"))
    before = snapshot(document, given)
    shown = rendered(document, index) if given["read"] == "pixels" else None
    progress = bounded(allowed) if "cancel" in given else None
    pages = integers(given["pages"]) if "pages" in given else None
    if "closed" in given:
        document.close()
        document.apply_redactions(progress, pages=pages)
        return "ok"
    try:
        document.apply_redactions(progress, pages=pages)
    except starlightpdf.PdfError as error:
        kept = snapshot(document, given) == before and survey(document)[0] == listed
        return error.code if kept else f"{error.code} changed"
    saved = twice(
        document, {key: given[key] for key in ("cipher", "mode") if key in given}
    )
    kept_secret(saved)
    page_marks = areas[index] if index < len(areas) else []
    applied = Applied(reopen(saved, given), saved, page_marks, shown)
    return redact_read(applied, given, expected)


OPERATIONS: dict[str, Callable[[list[str]], str]] = {
    "header_version": lambda args: header_version(*args),
    "insert_blank_page": inserted,
    "create": created,
    "draw_image": drawn,
    **{
        f"annotate_{kind}": functools.partial(annotate, kind)
        for kind in ("bytes", "file")
    },
    **{
        f"{family}_{kind}": functools.partial(perform, family, kind)
        for family in (*READS, "save", "split")
        for kind in ("bytes", "file")
    },
}

# A render takes what it expects: the pixels to look at.
RENDERS = {"render_bytes": "bytes", "render_file": "file"}
# So does a save, whose read=size and read=warnings compare as it says.
SAVES = {"save_bytes": "bytes", "save_file": "file"}
# So does a redaction, whose read=render looks at pixels too.
REDACTIONS = {"redact_bytes": "bytes", "redact_file": "file"}


class SuiteError(Exception):
    """A case failed."""


def failed(error: starlightpdf.PdfError, expected: str) -> str:
    """`error`'s code, then its known object number and offset if `expected` has any."""
    if not re.match(r"\S+ (?:object|offset)=", expected):
        return error.code
    details = (("object", error.object_number), ("offset", error.offset))
    return error.code + "".join(
        f" {key}={value}" for key, value in details if value is not None
    )


def check(operation: str, args: list[str], expected: str) -> str | None:
    """Return why `operation` on `args` does not give `expected`, or None."""
    if not {operation} & (OPERATIONS.keys() | RENDERS.keys() | REDACTIONS.keys()):
        return f"unknown operation {operation!r}"
    try:
        if operation in RENDERS:
            actual = render(RENDERS[operation], args, expected)
        elif operation in REDACTIONS:
            actual = redact(REDACTIONS[operation], args, expected)
        elif operation in SAVES:
            actual = perform("save", SAVES[operation], args, expected)
        else:
            actual = OPERATIONS[operation](args)
    except starlightpdf.PdfError as error:
        actual = failed(error, expected)
    except (IndexError, OSError, OverflowError, TypeError, ValueError) as error:
        return f"{operation}: {error}"
    if actual != expected:
        return f"{operation}: expected {expected!r}, got {actual!r}"
    return None


def run(suites: list[tuple[str, str]], only: str | None = None) -> None:
    """Run every case, or only the one at `only`, writing each position first.

    Fail naming each bad case and disagreeing pair by `file:line`.
    """
    errors = []
    first: dict[tuple[str, ...], tuple[str, str]] = {}
    found = False
    for name, suite in suites:
        lines = suite.split("\n")
        if lines[-1] == "":
            lines.pop()
        for line_number, raw in enumerate(lines, 1):
            line = raw.removesuffix("\r")
            position = f"{name}:{line_number}"
            if line.startswith("#") or (only is not None and only != position):
                continue
            found = True
            sys.stderr.write(f"{position}\n")
            sys.stderr.flush()
            *head, expected = line.split("\t")
            if not head:
                errors.append(f"{position}: malformed line {line!r}")
                continue
            operation, *args = head
            family = re.sub(r"_(?:bytes|file)\Z", "", operation)
            earlier, wanted = first.setdefault((family, *args), (position, expected))
            if wanted != expected:
                errors.append(
                    f"{position}: expects {expected!r}, {earlier} expects {wanted!r}"
                )
            error = check(operation, args, expected)
            if error:
                errors.append(f"{position}: {error}")
    if not found:
        errors.append("no cases" if only is None else f"no case matches {only}")
    if errors:
        raise SuiteError("\n".join(errors))


def failures(suites: list[tuple[str, str]]) -> set[str]:
    """Return the `file:line` positions a failing run names."""
    try:
        run(suites)
    except SuiteError as error:
        words = (word.rstrip(":,") for word in str(error).split())
        return {word for word in words if re.fullmatch(r"[\w.-]+\.tsv:\d+", word)}
    msg = "the run passed"
    raise AssertionError(msg)


# A saved render case, passing when it expects `same`.
SAVED_RENDER = (
    "render_bytes\ttests/corpus/optimize/objects.pdf\tsaved\t"
    "optimizations=ObjectStreams"
)


class Conformance(unittest.TestCase):
    """The suite and the runner."""

    def test_suite_passes(self) -> None:
        """Every case passes."""
        run(
            [
                (path.name, path.read_bytes().decode())
                for path in sorted(SUITE_DIR.glob("*.tsv"))
            ],
            os.environ.get("STARLIGHTPDF_CASE"),
        )

    def test_unknown_operation_fails(self) -> None:
        """An unknown operation fails."""
        with self.assertRaises(SuiteError):
            run([("s.tsv", "nope\tx\ty\n")])

    def test_unknown_argument_fails(self) -> None:
        """An unknown argument fails."""
        with self.assertRaises(SuiteError):
            run(
                [
                    (
                        "s.tsv",
                        "open_bytes\ttests/corpus/header/version-1.7.pdf\tnope\tok\n",
                    )
                ]
            )

    def test_suite_without_cases_fails(self) -> None:
        """A suite with no cases fails."""
        with self.assertRaises(SuiteError):
            run([("s.tsv", "# operation\targuments\texpected\n")])

    def test_filter_runs_only_its_case(self) -> None:
        """A filter runs only its case; one matching no case fails."""
        text = (
            "# c\n"
            "header_version\ttests/corpus/header/version-2.9.pdf\t1.7\n"
            "header_version\ttests/corpus/header/version-1.7.pdf\t1.7\n"
        )
        suite = [("s.tsv", text)]
        run(suite, "s.tsv:3")
        with self.assertRaisesRegex(SuiteError, r"\Ano case matches s\.tsv:1\Z"):
            run(suite, "s.tsv:1")

    def test_names_every_failing_case(self) -> None:
        """A run names each failing case by file and line."""
        a = (
            "# c\n"
            "header_version\ttests/corpus/header/version-1.7.pdf\t1.7\n"
            "header_version\ttests/corpus/header/version-2.9.pdf\t1.7\n"
        )
        b = "open_bytes\ttests/corpus/header/empty.pdf\tok\n"
        self.assertSetEqual(
            failures([("a.tsv", a), ("b.tsv", b)]), {"a.tsv:3", "b.tsv:1"}
        )

    def test_rejects_expectations_that_differ_by_source(self) -> None:
        """Bytes and file expectations for one corpus file must agree."""
        opened = (
            "open_bytes\ttests/corpus/header/version-1.7.pdf\tok\n"
            "open_file\ttests/corpus/header/version-1.7.pdf\tInvalidHeader\n"
        )
        counted = (
            "page_count_bytes\ttests/corpus/page-count/one-page.pdf\t1\n"
            "page_count_file\ttests/corpus/page-count/one-page.pdf\t2\n"
        )
        self.assertSetEqual(
            failures([("open.tsv", opened), ("page_count.tsv", counted)]),
            {"open.tsv:1", "open.tsv:2", "page_count.tsv:1", "page_count.tsv:2"},
        )

    def test_values_outside_the_grammar_fail(self) -> None:
        """Integers are `[0-9]+`, reals have no `_` or exponent, lists no empty item.

        Each failing case passes with Python's own `int` and `float`, or with
        empty items dropped, as the passing ones show. An integer past the core's
        u32, u16, or u64 within 2^53 - 1 fails too; one at its end passes.
        """
        page = "page_bytes\ttests/corpus/page-count/one-page.pdf"
        # A digit to `int`, not to the grammar.
        arabic_zero = chr(0x660)
        redact = "redact_bytes\ttests/corpus/redact/pages.pdf"
        obj = "object_bytes\ttests/corpus/objects/objects.pdf"
        opened = "open_bytes\ttests/corpus/page-count/one-page.pdf"
        text = (
            f"{page}\tindex=+0\tok\n"
            f"{page}\tindex={arabic_zero}\tok\n"
            "insert_blank_page\t-\tpage=1_0x1e1\t0 0 10 10\n"
            f"{redact}\tpages=0,,1\tread=ok\tok\n"
            f"{page}\tindex=4294967296\tInvalidArgument\n"
            f"{obj}\tid=4 65536\tnull\n"
            f"{opened}\tdecoded_limit=9007199254740992\tok\n"
            f"{page}\tindex=0\tok\n"
            "insert_blank_page\t-\tpage=10x10.\t0 0 10 10\n"
            f"{redact}\tpages=0,1\tread=ok\tok\n"
            f"{page}\tindex=4294967295\tInvalidArgument\n"
            f"{obj}\tid=4 65535\tnull\n"
            f"{opened}\tdecoded_limit=9007199254740991\tok\n"
        )
        self.assertSetEqual(
            failures([("s.tsv", text)]), {f"s.tsv:{line}" for line in range(1, 8)}
        )

    def test_crlf_suite_matches_lf(self) -> None:
        """A CR LF suite passes as its LF form does."""
        text = "# c\r\nheader_version\ttests/corpus/header/version-1.7.pdf\t1.7\r\n"
        run([("s.tsv", text)])

    def test_saved_render_expecting_a_code_fails(self) -> None:
        """A saved render case expecting a code fails where expecting same passes."""
        run([("s.tsv", f"{SAVED_RENDER}\tsame\n")])
        with self.assertRaises(SuiteError):
            run([("s.tsv", f"{SAVED_RENDER}\tLimitExceeded\n")])

    def test_saved_render_with_a_bad_expected_value_fails(self) -> None:
        """A saved render case with a bad expected value fails where same passes."""
        run([("s.tsv", f"{SAVED_RENDER}\tsame\n")])
        with self.assertRaises(SuiteError):
            run([("s.tsv", f"{SAVED_RENDER}\tsmae\n")])

    def test_redaction_leaving_secret_outside_marks_fails(self) -> None:
        """A redaction missing a SECRET word fails (12.5.6.23)."""
        pdf = "tests/corpus/redact/text-embedded.pdf"
        case = f"redact_bytes\t{pdf}\tmarks=0@10,10,20,20"
        read = "read=text\tbytes=53454352455442"
        self.assertSetEqual(
            failures([("s.tsv", f"{case}\t{read}\tpresent\n")]),
            {"s.tsv:1"},
        )
