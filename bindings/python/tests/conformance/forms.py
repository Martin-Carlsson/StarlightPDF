"""The `fields` cases: form fields listed, read, filled, deleted, saved, read back.

ISO 32000-2:2020, 12.7.
"""

from __future__ import annotations

import itertools
import re
from typing import NamedTuple

import starlightpdf

from conformance import (
    INTEGER,
    U32,
    Name,
    Obj,
    Ref,
    entry,
    integer,
    number,
    object_at,
    open_document,
    reopen,
    resolve,
    source,
    string_bytes,
    twice,
)
from conformance.redact import joined, listing, rendered
from conformance.render import PIXELS, matched

# Most fields a case lists: past them the library missed a cycle.
MOST = 10_000
# Deepest chain of references an object read follows.
NESTING = 8
PROPERTIES = {
    "kind",
    "value",
    "choices",
    "read_only",
    "required",
    "tooltip",
    "calculation_script",
    "format_script",
    "validation_script",
    "page",
    "rect",
}
# Bytes of PDFDocEncoding that are ISO Latin-1's (ISO 32000-2:2020, D.2).
LATIN = re.compile(rb"[\t\n\r\x20-\x7e\xa1-\xac\xae-\xff]*")


class Set(NamedTuple):
    """`set=<name>=<value>`."""

    name: str
    value: str


class Delete(NamedTuple):
    """`delete=<name>`."""

    name: str


class Stale(NamedTuple):
    """`stale=<call>`: `info` or `delete` on the field the last delete= deleted."""

    call: str


class Saved(NamedTuple):
    """`saved`: saved twice and reopened."""


Step = Set | Delete | Stale | Saved


class Request(NamedTuple):
    """The open options, steps and read of a case: a read's key and value."""

    given: dict[str, str]
    steps: list[Step]
    read: tuple[str, str]


def unescaped(value: str) -> str:
    r"""Read a `set=` value: `\n` a line feed, `\r` a return, `\\` a backslash."""
    escapes = {"\\n": "\n", "\\r": "\r", "\\\\": "\\"}
    parts = [found.group() for found in re.finditer(r"\\.?|[^\\]+", value, re.DOTALL)]
    if any(part.startswith("\\") and part not in escapes for part in parts):
        msg = f"bad set value {value!r}"
        raise ValueError(msg)
    return "".join(escapes.get(part, part) for part in parts)


def step_of(arg: str) -> Step | None:
    """Return the step `arg` gives, if it is one."""
    key, equals, value = arg.partition("=")
    if key == "set" and "=" in value:
        name, _, given = value.partition("=")
        return Set(name, unescaped(given))
    if key == "delete" and equals:
        return Delete(value)
    if key == "stale" and value in {"info", "delete"}:
        return Stale(value)
    return Saved() if arg == "saved" else None


def read_of(arg: str) -> tuple[str, str] | None:
    """Return the read `arg` gives, if it is one."""
    key, equals, value = arg.partition("=")
    if arg in {"count", "warnings"}:
        return (arg, "")
    if key == "show" and set(value.split(",")) <= PROPERTIES:
        return ("show", value)
    if key == "object" and value:
        return ("object", value)
    if key in {"annotations", "render"} and equals:
        return (key, str(integer(value, U32)))
    return None


def parsed(args: list[str]) -> Request:
    """Read the options, steps and read of a case."""
    request = Request({}, [], ("names", ""))
    for arg in args:
        key, equals, value = arg.partition("=")
        step, read = step_of(arg), read_of(arg)
        if request.read[0] != "names":
            msg = "the read comes last"
            raise ValueError(msg)
        if arg == "strict" and "strict" not in request.given:
            request.given["strict"] = ""
        elif key == "depth_limit" and equals:
            request.given["depth_limit"] = str(integer(value))
        elif step is not None:
            request.steps.append(step)
        elif read is not None:
            request = request._replace(read=read)
        else:
            msg = f"bad argument {arg!r}"
            raise ValueError(msg)
    return request


def fields(kind: str, args: list[str], expected: str) -> str:
    """Run the steps after the path first in `args`, then the read."""
    path, *rest = args
    request = parsed(rest)
    document, failed = stepped(
        open_document(source(kind, path), request.given), request
    )
    if failed is not None:
        return failed
    read, value = request.read
    if read == "annotations":
        return listing(document, int(value))[0]
    if read == "object":
        return reached(document, value)
    if read == "render":
        return shown(document, int(value), expected)
    return listed(document, read, value)


def stepped(
    document: starlightpdf.Document, request: Request
) -> tuple[starlightpdf.Document, str | None]:
    """Run the steps of `request`; the document, saved ones reopened, and any result.

    A failed set= gives its code, then ` changed` when it changed `has_changes` or
    the field's info.
    """
    deleted: starlightpdf.Field | None = None
    for step in request.steps:
        match step:
            case Set(name, value):
                field = find(document, name)
                before = field.info
                changed = document.has_changes
                try:
                    field.set_value(value=value)
                except starlightpdf.PdfError as error:
                    if document.has_changes != changed or field.info != before:
                        return document, f"{error.code} changed"
                    raise
            case Delete(name):
                deleted = find(document, name)
                deleted.delete()
            case Stale(call):
                if deleted is None:
                    msg = "stale= before any delete="
                    raise ValueError(msg)
                if call == "delete":
                    deleted.delete()
                else:
                    _ = deleted.info
            case Saved():
                document = reopen(twice(document, {}, request.given), request.given)
    return document, None


def find(document: starlightpdf.Document, name: str) -> starlightpdf.Field:
    """Return the first field `fields` lists named `name`."""
    for field in itertools.islice(document.fields, MOST):
        if field.info.name == name:
            return field
    msg = f"no field {name}"
    raise ValueError(msg)


def listed(document: starlightpdf.Document, read: str, shows: str) -> str:
    """Each field's name, with `read` show its properties `shows`; count or warnings."""
    found = []
    count = 0
    for field in document.fields:
        count += 1
        if count > MOST:
            msg = f"more than {MOST} fields"
            raise ValueError(msg)
        if read == "names":
            found.append(field.info.name)
        elif read == "show":
            found.append(properties(field.info, shows.split(",")))
        elif read == "warnings":
            _ = field.info
    if read == "count":
        return str(count)
    if read == "warnings":
        return ";".join(warning.clause for warning in document.warnings) or "none"
    return " | ".join(found) or "-"


def escaped(text: str) -> str:
    r"""Double each backslash of `text` and write each line feed as `\n`."""
    return text.replace("\\", "\\\\").replace("\n", "\\n")


def properties(info: starlightpdf.FieldInfo, shows: list[str]) -> str:
    """`info`'s name, then ` <property>=<value>` for each of `shows`."""
    values = {
        "kind": info.kind,
        "value": escaped(info.value),
        "choices": ";".join(escaped(choice) for choice in info.choices),
        "read_only": str(info.read_only).lower(),
        "required": str(info.required).lower(),
        "tooltip": escaped(info.tooltip),
        "calculation_script": escaped(info.calculation_script),
        "format_script": escaped(info.format_script),
        "validation_script": escaped(info.validation_script),
        "page": "-" if info.page is None else str(info.page),
        "rect": joined([info.x, info.y, info.width, info.height]),
    }
    return info.name + "".join(f" {key}={values[key]}" for key in shows)


def decoded(data: bytes) -> str:
    """Decode the text string `data`: UTF-16BE or UTF-8 after its mark, else PDFDoc.

    PDFDocEncoding only as far as it matches ISO Latin-1 (ISO 32000-2:2020, 7.9.2.2).
    """
    if data.startswith(b"\xfe\xff"):
        return data[2:].decode("utf-16-be")
    if data.startswith(b"\xef\xbb\xbf"):
        return data[3:].decode("utf-8")
    if not LATIN.fullmatch(data):
        msg = f"cannot decode the text string {data!r}"
        raise ValueError(msg)
    return data.decode("latin-1")


def displayed(document: starlightpdf.Document, value: Obj, depth: int) -> str:
    """Show `value` as an `object=` read does; a reference as what it refers to."""
    if depth > NESTING:
        msg = "objects nest too deep"
        raise ValueError(msg)
    if isinstance(value, Ref):
        return displayed(document, object_at(document, value), depth + 1)
    if isinstance(value, list):
        return f"[{' '.join(displayed(document, item, depth + 1) for item in value)}]"
    if isinstance(value, dict):
        found = entry(value, "T")
        return f"<<{'' if found is None else title(document, found)}>>"
    if isinstance(value, Name):
        return f"/{value.value}"
    return token(value)


def token(word: str) -> str:
    """Show the token `word`: a string decoded, a number as its shortest decimal."""
    if word.startswith(("(", "<")):
        return f"({escaped(decoded(string_bytes(word)))})"
    try:
        return number(float(word))
    except ValueError:
        return word


def title(document: starlightpdf.Document, value: Obj) -> str:
    """Return the text string `value` is, resolved."""
    found = resolve(document, value)
    if not isinstance(found, str) or not found.startswith(("(", "<")):
        msg = "a T that is no string"
        raise TypeError(msg)
    return decoded(string_bytes(found))


def reached(document: starlightpdf.Document, path: str) -> str:
    """Show what `path`, keys and indices from the catalog, reaches, as `displayed`.

    Past a missing last key it is null (ISO 32000-2:2020, 7.3.9).
    """
    catalog = document.catalog
    value: Obj = Ref(catalog.number, catalog.generation)
    steps = path.split("/")
    for at, step in enumerate(steps, 1):
        held = resolve(document, value)
        found: Obj | None = None
        if isinstance(held, list) and INTEGER.fullmatch(step):
            found = held[int(step)] if int(step) < len(held) else None
        elif isinstance(held, dict):
            found = held.get(step)
        if found is None and at < len(steps):
            msg = f"path {path} misses {step}"
            raise ValueError(msg)
        if found is None:
            return "null"
        value = found
    return displayed(document, value, 0)


def shown(document: starlightpdf.Document, index: int, expected: str) -> str:
    """Page `index` rendered: its size and the pixels `expected` names."""
    code = expected.isascii() and expected.isalpha()
    if not code and not re.fullmatch(PIXELS, expected):
        msg = f"bad expected value {expected!r}"
        raise ValueError(msg)
    image = rendered(document, index)
    tokens = [] if code else expected.split(" ")[1:]
    size = f"{image.width}x{image.height}"
    return " ".join([size, *(matched(image, token) for token in tokens)])
