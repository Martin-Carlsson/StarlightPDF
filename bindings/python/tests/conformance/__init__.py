"""The conformance runner's shared parts: case values, documents and PDF syntax."""

from __future__ import annotations

import decimal
import functools
import hashlib
import itertools
import math
import pathlib
import re
from typing import TYPE_CHECKING, NamedTuple, TypeAlias, TypedDict, cast

import starlightpdf

from conformance import decode, lzw
from conformance.sfnt import sfnt_checksums

if TYPE_CHECKING:
    from collections.abc import Callable, Iterator, Mapping

    # The stub's names of each kind.
    from starlightpdf import (
        _BlockUnit as BlockUnit,
    )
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
        _Imposition as Imposition,
    )
    from starlightpdf import (
        _Optimization as Optimization,
    )
    from starlightpdf import (
        _Permission as Permission,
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


ROOT = pathlib.Path(__file__).resolve().parents[4]
SUITE_DIR = ROOT / "tests" / "conformance"
LIMITS = (
    "cache_limit",
    "decoded_limit",
    "depth_limit",
    "memory_budget",
    "object_limit",
    "warning_limit",
)
OPEN = {"cmaps", "strict", "password", *LIMITS}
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
    "imposed",
    "inflate",
    "popup",
    "reading_order",
    "redacted",
    "saved",
    "sfnt_checksums",
    "sha256",
    "strict",
    "under",
    "unlzw",
    "whole",
}
BOXES = {"Art", "Bleed", "Crop", "Media", "Trim"}
UNITS = {"Character", "Column", "Line", "Paragraph", "Word"}
# The names each case key takes, as R's tables give them.
SPLITS = {"Bookmarks", "Pages", "Ranges", "Size"}
CIPHERS = {"Aes128", "Aes256", "Rc4", "Unencrypted"}
COLOR_SPACES = {"Cmyk", "Gray", "Rgb"}
IMPOSITIONS = {"Booklet", "NUp", "Poster", "Tile"}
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
I32 = 2**31 - 1  # The largest of the core's i32.
REAL = re.compile(r"-?(?:[0-9]+(?:\.[0-9]*)?|\.[0-9]+)")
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
    "saved_password",  # Opens what was saved, instead of `password=`.
    "standards",
    "user_password",
    "version",
}
SPLIT = {"allow_loss", "by", "count", "starts"}
IMPOSE = {
    "allow_loss",
    "columns",
    "kind",
    "margin",
    "rows",
    "sheet_height",
    "sheet_width",
}
IMPOSED = IMPOSE | {"imposed"}  # The keys reading an imposed result.
# Page edits: `rotate_by=I@D`, `scale_by=I@S`, `set_boundary=I@Kind@x,y,w,h`,
# `set_rotation=I@D`.
EDITS = {"rotate_by", "scale_by", "set_boundary", "set_rotation"}
IDENTITY = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]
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


def failed(error: starlightpdf.PdfError, expected: str) -> str:
    """`error`'s code, then its known object number and offset if `expected` has any."""
    if not re.match(r"\S+ (?:object|offset)=", expected):
        return error.code
    details = (("object", error.object_number), ("offset", error.offset))
    return error.code + "".join(
        f" {key}={value}" for key, value in details if value is not None
    )


def header_version(path: str) -> str:
    """Header version of the file at `path`."""
    major, minor = starlightpdf.header_version((ROOT / path).read_bytes())
    return f"{major}.{minor}"


def object_id(given: dict[str, str]) -> starlightpdf.ObjectId:
    """Name the one object `id=` gives."""
    found = object_ids(given)
    if len(found) != 1:
        msg = "takes one id="
        raise ValueError(msg)
    return found[0]


def object_ids(given: dict[str, str]) -> list[starlightpdf.ObjectId]:
    """Name each object of `id=`, in order."""
    return [
        starlightpdf.ObjectId(number=number, generation=generation)
        for number, generation in ids(given["id"])
    ]


def ids(text: str) -> list[tuple[int, int]]:
    """Read `id=`: a comma list of object numbers and generations."""
    return [pair(item, " ", (U32, U16)) for item in pieces(text, ",", empty=False)]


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


def blocks(document: starlightpdf.Document, given: dict[str, str], close: Close) -> str:
    """Give each block of the page in `unit=` as `TEXT X Y WIDTH HEIGHT`, or `none`.

    Without `unit=`, in the default unit. TEXT is its code points as `U+XXXX`
    joined by `+`, each number rounded to 4 fraction digits, then ` heading=N`
    unless its heading is 0; `close` before.
    """
    shown = page(document, given)
    close()
    found = []
    listed = (
        shown.blocks(unit=cast("BlockUnit", given["unit"]))
        if "unit" in given
        else shown.blocks()
    )
    for block in listed:
        text = "+".join(f"U+{ord(character):04X}" for character in block.text)
        numbers = (block.x, block.y, block.width, block.height)
        heading = f" heading={block.heading}" if block.heading else ""
        found.append(" ".join([text, *map(rounded, numbers)]) + heading)
    return ";".join(found) or "none"


def hit_text(hit: starlightpdf.Hit) -> str:
    """`hit` as `PAGE TEXT X Y WIDTH HEIGHT`.

    TEXT is its code points as `U+XXXX` joined by `+`, each number rounded to 4
    fraction digits.
    """
    text = "+".join(f"U+{ord(character):04X}" for character in hit.text)
    numbers = (hit.x, hit.y, hit.width, hit.height)
    return " ".join([str(hit.page), text, *map(rounded, numbers)])


def spans(document: starlightpdf.Document, given: dict[str, str], close: Close) -> str:
    """Give each span of the page as `TEXT [FONT] SIZE [COLOR] OPACITY X Y W H`.

    Or `none`; with `reading_order` in reading order. TEXT is its code points as
    `U+XXXX` joined by `+`, each number rounded to 4 fraction digits; a span with a
    layer fails; `close` before.
    """
    shown = page(document, given)
    close()
    found = []
    for span in shown.text(reading_order="reading_order" in given):
        layer: object = span.layer
        if layer is not None:
            msg = "a span with a layer"
            raise ValueError(msg)
        characters = "+".join(f"U+{ord(character):04X}" for character in span.text)
        numbers = (span.x, span.y, span.width, span.height)
        found.append(
            " ".join(
                [
                    characters,
                    f"[{span.font}]",
                    rounded(span.font_size),
                    f"[{span.color}]",
                    rounded(span.opacity),
                    *map(rounded, numbers),
                ]
            )
        )
    return ";".join(found) or "none"


def rotation(
    document: starlightpdf.Document, given: dict[str, str], close: Close
) -> str:
    """Give the page's rotation; `close` before."""
    shown = page(document, given)
    close()
    return str(shown.rotation)


def page_size(
    document: starlightpdf.Document, given: dict[str, str], close: Close
) -> str:
    """Give the page's size as `width height`; `close` before.

    With `read=warnings`, `warnings` after it instead.
    """
    if given.get("read", "warnings") != "warnings" or (
        "details" in given and "read" not in given
    ):
        msg = "size takes read=warnings, and details only with it"
        raise ValueError(msg)
    shown = page(document, given)
    close()
    found = shown.size
    if "read" in given:
        return warnings(document, given)
    return f"{number(found.width)} {number(found.height)}"


def user_space_matrix(
    document: starlightpdf.Document, given: dict[str, str], close: Close
) -> str:
    """Give the page's user space matrix as `a b c d e f`, `rounded`; `close` before."""
    shown = page(document, given)
    close()
    found = shown.user_space_matrix
    numbers = (found.m11, found.m12, found.m21, found.m22, found.dx, found.dy)
    return " ".join(rounded(value) for value in numbers)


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
    """Count the pages, read each object of `id=` and any stream data, in order.

    Stream data is decoded with `decode`.
    """
    _ = document.page_count
    for found in object_ids(given) if "id" in given else []:
        document.object(found)
        try:
            stream_bytes(document, found, decode="decode" in given)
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
        data = lzw.unlzw(data)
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
    "object": ({"closed", "id", "path", *EDITS}, set(), read_object),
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
    "blocks": ({"index", "unit"}, {"index"}, blocks),
    "text": ({"index", "reading_order"}, {"index"}, spans),
    "boundary": (
        {"box", "closed", "counted", "index", *EDITS},
        {"index", "box"},
        boundary,
    ),
    "rotation": ({"closed", "counted", "index", *EDITS}, {"index"}, rotation),
    "size": (
        {"closed", "counted", "details", "index", "read", *EDITS},
        {"index"},
        page_size,
    ),
    "user_space_matrix": (
        {"closed", "counted", "index", *EDITS},
        {"index"},
        user_space_matrix,
    ),
    "page_id": ({"closed", "counted", "index"}, {"index"}, page_id),
    "encryption": ({"closed"}, set(), encryption),
    "warnings": ({"closed", "decode", "details", "id", *EDITS}, set(), warnings),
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


def signed(text: str) -> int:
    """Read the case value `text`, `-?[0-9]+` within the core's i32."""
    magnitude = text.removeprefix("-")
    negative = magnitude != text
    value = integer(magnitude, I32 + 1 if negative else I32)
    return -value if negative else value


def edit_number(text: str) -> float:
    """Read a page edit's number: `REAL`, optionally `e` and a `signed` exponent.

    Or `inf`, `-inf` or `nan`.
    """
    if text in {"inf", "-inf", "nan"}:
        return float(text)
    mantissa, e, exponent = text.partition("e")
    if not REAL.fullmatch(mantissa):
        msg = f"bad number {text!r}"
        raise ValueError(msg)
    signed(exponent if e else "0")
    return float(text)


def page_edit(key: str, text: str) -> tuple[int, Callable[[starlightpdf.Page], None]]:
    """Read the page edit `key=text`: a page index and the edit of that page.

    `rotate_by=I@D` and `set_rotation=I@D` take degrees, `signed` for `rotate_by`,
    else up to U16; `scale_by=I@S` and `set_boundary=I@Kind@x,y,w,h` `edit_number`s.
    """
    index, at, rest = text.partition("@")
    if not at:
        msg = f"bad page edit {text!r}"
        raise ValueError(msg)
    if key == "rotate_by":
        degrees = signed(rest)
        return integer(index, U32), lambda shown: shown.rotate_by(degrees=degrees)
    if key == "set_rotation":
        degrees = integer(rest, U16)
        return integer(index, U32), lambda shown: shown.set_rotation(degrees=degrees)
    if key == "scale_by":
        scale = edit_number(rest)
        return integer(index, U32), lambda shown: shown.scale_by(scale=scale)
    kind, at, numbers = rest.partition("@")
    values = [edit_number(item) for item in numbers.split(",")]
    if not at or kind not in BOXES or len(values) != PLACE:
        msg = f"bad page edit {text!r}"
        raise ValueError(msg)
    x, y, width, height = values
    return integer(index, U32), lambda shown: shown.set_boundary(
        kind=cast("Boundary", kind), x=x, y=y, width=width, height=height
    )


def real_number(text: str) -> float:
    """Read the case value `text`, a finite real of the grammar `REAL`."""
    value = float(text) if REAL.fullmatch(text) else math.inf
    if not math.isfinite(value):
        msg = f"bad number {text!r}"
        raise ValueError(msg)
    return value


def any_real(text: str) -> float:
    """Read the case value `text`, as `real_number` or one that is not finite."""
    named = text in {"-Infinity", "Infinity", "NaN"}
    return float(text) if named else real_number(text)


def extended(text: str) -> float:
    """Read the case value `text`: a `REAL`, `inf`, `-inf` or `nan`."""
    special = {"inf": math.inf, "-inf": -math.inf, "nan": math.nan}
    if text in special:
        return special[text]
    if not REAL.fullmatch(text):
        msg = f"bad number {text!r}"
        raise ValueError(msg)
    return float(text)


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
    "id": ids,
    "key": one_of(set(INFO)),
    "marks": lambda text: [mark(item) for item in pieces(text, ";", empty=False)],
    "mode": one_of(MODES),
    "optimizations": all_of(OPTIMIZATIONS),
    "page": sheet,
    "pages": functools.partial(integers, most=U32),
    **{key: functools.partial(page_edit, key) for key in EDITS},
    "prefix": hex_bytes,
    "quads": reals,
    "recipients": functools.partial(hex_bytes, empty=True),
    "restrictions": all_of(PERMISSIONS),
    "standards": all_of(STANDARDS),
    "starts": functools.partial(integers, most=U32),
    "unit": one_of(UNITS),
    "usage": one_of(USAGES),
    "version": lambda text: pair(text, ".", (U8, U8)),
    **dict.fromkeys(
        ("cache_limit", "decoded_limit", "do", "memory_budget", "object_limit"), integer
    ),
    **dict.fromkeys(("image_quality", "quality"), functools.partial(integer, most=U8)),
    **dict.fromkeys(
        (
            "columns",
            "count",
            "depth_limit",
            "draws",
            "fit",
            "frame",
            "image_resolution",
            "index",
            "part",
            "resolution",
            "rows",
            "warning_limit",
        ),
        functools.partial(integer, most=U32),
    ),
    **dict.fromkeys(
        ("height", "page_height", "page_width", "width", "x", "y"),
        real_number,
    ),
    "opacity": any_real,
    **dict.fromkeys(("margin", "sheet_height", "sheet_width"), extended),
}


# `kind=` where the impose options are taken; an annotation's is its own.
IMPOSE_KIND = {"kind": one_of(IMPOSITIONS)}


def parse(
    options: list[str],
    takes: set[str],
    needs: set[str],
    values: dict[str, Callable[[str], object]] | None = None,
) -> dict[str, str]:
    """Return the keys and values of `options`: keys of `takes`, `needs` among them.

    Only a page edit's key may repeat; its last value is the one given.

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
        repeated = key in given and key not in EDITS
        if key not in takes or flag == bool(equals) or repeated:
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
    """Fail unless save options have `saved` or `part=`, split ones `part=`.

    Impose options need `imposed`; at most one of `saved`, `part=` and `imposed`.
    """
    saved = "saved" in given
    part = "part" in given
    imposed = "imposed" in given

    def lone(keys: set[str]) -> bool:
        return any(key in given for key in keys - {"allow_loss"})

    if (
        saved + part + imposed > 1
        or (lone(SAVE) and not saved and not part)
        or (lone(SPLIT) and not part)
        or (lone(IMPOSE) and not imposed)
        or ("allow_loss" in given and not saved and not part and not imposed)
    ):
        msg = (
            "save options need saved or part=, split options part=, impose options "
            "imposed, and one of them at most"
        )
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


def twice(
    document: starlightpdf.Document,
    given: dict[str, str],
    opening: dict[str, str] | None = None,
) -> bytes:
    """Save `document` twice to memory; the bytes, failing unless both are the same.

    AES output differs by its random initialization vectors (ISO 32000-2:2020,
    7.6.3), so it need only be the same once reopened with the open options
    `opening`, else `given`, and saved unencrypted.
    """
    saved = []
    for _ in range(2):
        sink = starlightpdf.Sink.in_memory()
        save(document, sink, given)
        saved.append(sink.take_bytes())
    if saved[0] != saved[1]:
        plain = [
            decrypted(data, given if opening is None else opening) for data in saved
        ]
        if plain[0] is None or plain[0] != plain[1]:
            msg = "two saves give different bytes"
            raise ValueError(msg)
    return saved[0]


def decrypted(data: bytes, given: dict[str, str]) -> bytes | None:
    """Return `data` reopened with `given` and saved unencrypted; None unless AES."""
    document = reopen(data, given)
    if document.encryption.cipher not in {"Aes128", "Aes256"}:
        return None
    sink = starlightpdf.Sink.in_memory()
    document.save(sink, None, cipher="Unencrypted")
    return sink.take_bytes()


class OpenOptions(TypedDict, total=False):
    """The open options a case gives; the others keep the binding's defaults."""

    strict: bool
    password: str
    cmap_names: list[str]
    cmaps: list[starlightpdf.Source]


def policy_of(given: dict[str, str]) -> starlightpdf.ResourcePolicy | None:
    """Return a policy of the limits `given`, if any."""
    limits = {key: integer(given[key]) for key in LIMITS if key in given}
    return starlightpdf.ResourcePolicy(**limits) if limits else None


def open_document(
    made: starlightpdf.Source, given: dict[str, str]
) -> starlightpdf.Document:
    """Open `made` with the open options `given`, only those."""
    options = cast("OpenOptions", chosen(given, {"strict": flag, "password": str}))
    if "cmaps" in given:
        options["cmap_names"], options["cmaps"] = [], []
        for each in given["cmaps"].split(";"):
            name, at, path = each.partition("@")
            if not at:
                msg = f"bad cmaps {given['cmaps']!r}"
                raise ValueError(msg)
            options["cmap_names"].append(name)
            options["cmaps"].append(starlightpdf.Source.from_file(ROOT / path))
    return starlightpdf.Document.open(made, policy_of(given), **options)


def reopen(data: bytes, given: dict[str, str]) -> starlightpdf.Document:
    """Open the saved `data` with the open options `given`.

    `saved_password=` stands for `password=`; empty opens without a password.
    """
    if "saved_password" in given:
        given = given | {"password": given["saved_password"]}
    return open_document(starlightpdf.Source.from_bytes(bytes=data), given)


class SplitOptions(TypedDict, total=False):
    """The split options a case gives; the others keep the binding's defaults."""

    allow_loss: bool
    by: SplitBy
    count: int
    starts: list[int]


def split(
    document: starlightpdf.Document, given: dict[str, str]
) -> Iterator[starlightpdf.Document]:
    """Give the parts of `document` split as `given` says, only those."""
    values: dict[str, Callable[[str], object]] = {
        "allow_loss": flag,
        "by": str,
        "count": integer,
        "starts": integers,
    }
    return iter(document.split(**cast("SplitOptions", chosen(given, values))))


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


class ImposeOptions(TypedDict, total=False):
    """The impose options a case gives; the others keep the binding's defaults."""

    allow_loss: bool
    columns: int
    kind: Imposition
    margin: float
    rows: int
    sheet_height: float
    sheet_width: float


# Each impose option's value from its case value.
IMPOSE_VALUES: dict[str, Callable[[str], object]] = {
    "allow_loss": flag,
    "columns": integer,
    "kind": str,
    "margin": extended,
    "rows": integer,
    "sheet_height": extended,
    "sheet_width": extended,
}


def imposed(
    document: starlightpdf.Document,
    given: dict[str, str],
    progress: Callable[[int, int], bool] | None = None,
) -> starlightpdf.Document:
    """Return `document` imposed as `given` says, saved twice and reopened strict.

    Fail if imposing changed `document` or the result warns.
    """

    def state() -> tuple[bool, int]:
        return document.has_changes, document.page_count

    def unchanged() -> None:
        if state() != before:
            msg = "imposing changed the source"
            raise ValueError(msg)

    before = state()
    try:
        result = document.impose(
            progress, **cast("ImposeOptions", chosen(given, IMPOSE_VALUES))
        )
    except starlightpdf.PdfError:
        unchanged()
        raise
    unchanged()
    found = open_document(
        starlightpdf.Source.from_bytes(bytes=twice(result, {}, given)),
        {**given, "strict": ""},
    )
    boxes(found)
    deviation = next(iter(found.warnings), None)
    if deviation is not None:
        msg = f"the imposed document warns: {deviation.clause}"
        raise ValueError(msg)
    return found


def boxes(document: starlightpdf.Document) -> str:
    """Each page's `MediaBox` of `document`, `;`-separated."""
    return ";".join(
        rect(document.page(index=index).boundary(kind="Media"))
        for index in range(document.page_count)
    )


def set_info(document: starlightpdf.Document, given: dict[str, str]) -> None:
    """Set the document information the `set_<key>` options give, if any."""
    if any(f"set_{key}" in given for key in INFO):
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


def turned(document: starlightpdf.Document, options: list[str]) -> None:
    """Apply the page edits among `options` in order.

    A failed one must change nothing; after one that succeeds, its page handle
    must give the id a new handle gives.
    """
    for arg in options:
        key, _, value = arg.partition("=")
        if key not in EDITS:
            continue
        index, change = page_edit(key, value)
        before = document.has_changes
        shown = document.page(index=index)
        try:
            change(shown)
        except starlightpdf.PdfError as error:
            if document.has_changes != before:
                msg = f"failing with {error.code}, the edit changed the document"
                raise ValueError(msg) from error
            raise
        if shown.id != document.page(index=index).id:
            msg = "the edit left its page another object"
            raise ValueError(msg)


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
    return boxes(reopen(twice(document, {}), {}))


def created(args: list[str]) -> str:
    """Create a document of `version=`, insert each `page=[WxH][@I]`: its version.

    With `saved`, it is saved twice with its `mode=` and reopened first.
    """
    found, given = sheets(args, {"mode", "saved", "version"})
    if "mode" in given and "saved" not in given:
        msg = "mode= needs saved"
        raise ValueError(msg)
    document = (
        starlightpdf.Document.create(version=pair(given["version"], ".", (U8, U8)))
        if "version" in given
        else starlightpdf.Document.create()
    )
    for options in found:
        document.insert_blank_page(**options)
    if "saved" in given:
        saving = {key: value for key, value in given.items() if key == "mode"}
        document = reopen(twice(document, saving), {})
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


def content(document: starlightpdf.Document, page_object: Obj) -> str:
    """Return the page's content, its streams joined by line feeds (7.8.2)."""
    streams = entry(page_object, "Contents")
    refs = streams if isinstance(streams, list) else [streams]
    return b"\n".join(
        stream_bytes(document, as_id(item), decode=True)
        for item in refs
        if isinstance(item, Ref)
    ).decode("latin-1")


def painted(syntax: str, current: list[float]) -> list[tuple[str, list[float]]]:
    """Return the name each `Do` in `syntax` paints and the CTM at it (8.3.4).

    The CTM starts as `current`.
    """
    states: list[list[float]] = []
    operands: list[str] = []
    found: list[tuple[str, list[float]]] = []
    for word in tokens(syntax):
        if word == "q":
            states.append(current)
        elif word == "Q" and states:
            current = states.pop()
        elif word == "cm":
            current = within_ctm(operands[-6:], current)
        elif word == "Do":
            if not operands or not operands[-1].startswith("/"):
                msg = "a Do without a name"
                raise ValueError(msg)
            found.append((operands[-1].removeprefix("/"), current))
        if word[:1].isalpha() or word[:1] in {"'", '"'}:
            operands.clear()
        else:
            operands.append(word)
    if not found:
        msg = "no Do in the content"
        raise ValueError(msg)
    return found


def within_ctm(operands: list[str], ctm: list[float]) -> list[float]:
    """Return the matrix `operands` are, concatenated to `ctm` (8.3.4)."""
    ma, mb, mc, md, me, mf = (float(operand) for operand in operands)
    ca, cb, cc, cd, ce, cf = ctm
    return [
        ma * ca + mb * cc,
        ma * cb + mb * cd,
        mc * ca + md * cc,
        mc * cb + md * cd,
        me * ca + mf * cc + ce,
        me * cb + mf * cd + cf,
    ]


def shown(ctm: list[float]) -> str:
    """`ctm` as its six numbers, rounded."""
    return " ".join(rounded(value) for value in ctm)


def image_read(document: starlightpdf.Document, index: int, read: str) -> str:
    """Return what `read` gives of the image the last `Do` paints on kid `index`.

    `form_` and a read: what `form` gives of the form it paints.
    """
    page_object = kid(document, index)
    paints = painted(content(document, page_object), IDENTITY)
    label, ctm = paints[-1]
    found = xobject(document, page_object, label)
    if read.startswith("form_"):
        return form(document, found, read.removeprefix("form_"), ctm)
    ctms = ";".join(shown(at) for _, at in paints)
    return image_value(document, found, read, ctms)


def form(
    document: starlightpdf.Document, found: Ref, read: str, ctm: list[float]
) -> str:
    """Return what `read` gives of each image the form `found` paints, `;`-separated.

    `ctm` is in effect at the form's `Do`; its `Matrix` counts into `matrix` (8.10.1).
    """
    dictionary = object_at(document, found)
    if entry(dictionary, "Subtype") != Name("Form"):
        msg = f"{found.number} {found.generation} is not a form XObject"
        raise TypeError(msg)
    given = entry(dictionary, "Matrix")
    if given is not None:
        matrix = resolve(document, given)
        if not isinstance(matrix, list):
            msg = "Matrix is not an array"
            raise TypeError(msg)
        ctm = within_ctm([text(item) for item in matrix], ctm)
    syntax = stream_bytes(document, as_id(found), decode=True).decode("latin-1")
    return ";".join(
        image_value(document, xobject(document, dictionary, label), read, shown(at))
        for label, at in painted(syntax, ctm)
    )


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


PLACE = 4  # Numbers of x,y,w,h.
COLOUR = re.compile("[0-9a-f]{6}")
HEX = re.compile("(?:[0-9A-Fa-f]{2})+")


def places(text: str) -> list[float]:
    """Return the numbers of `x,y,w,h`."""
    values = reals(text)
    if len(values) != PLACE:
        msg = f"bad area {text!r}"
        raise ValueError(msg)
    return values


def mark(text: str) -> tuple[int, list[float], str]:
    """Return the page, area and `#rrggbb` or empty of `page@x,y,w,h[@rrggbb]`."""
    page_index, place, *colour = text.split("@")
    if len(colour) > 1 or (colour and not COLOUR.fullmatch(colour[0])):
        msg = f"bad mark {text!r}"
        raise ValueError(msg)
    return integer(page_index, U32), places(place), f"#{colour[0]}" if colour else ""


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
