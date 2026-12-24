"""The signatures cases: the signed fields, or one value of a signature's info or check.

ISO 32000-2:2020, 12.8.
"""

from __future__ import annotations

import hashlib
from typing import TYPE_CHECKING, NamedTuple

from conformance import ROOT, integer, open_document, source

if TYPE_CHECKING:
    from collections.abc import Callable

    import starlightpdf

# Most signatures a case lists: past them the library missed the end.
MOST = 10_000

# Each `read=` value of `Signature.info` and how it is shown.
INFO: dict[str, Callable[[starlightpdf.SignatureInfo], str]] = {
    "certificates": lambda found: (
        hashlib.sha256(found.certificates).hexdigest() if found.certificates else ""
    ),
    "contact": lambda found: found.contact,
    "digest": lambda found: found.digest,
    "field": lambda found: found.field,
    "kind": lambda found: found.kind,
    "location": lambda found: found.location,
    "reason": lambda found: found.reason,
    "signer": lambda found: found.signer,
    "signing_time": lambda found: found.signing_time,
}

# Each `read=` value of `Signature.verify` and how it is shown.
VERIFY: dict[str, Callable[[starlightpdf.Verification], str]] = {
    "changes": lambda found: found.changes,
    "intact": lambda found: str(found.intact).lower(),
    "revocation": lambda found: found.revocation,
    "trusted": lambda found: str(found.trusted).lower(),
}


class Request(NamedTuple):
    """What a case asks: `index=` as `position`, `read=`, `roots=`, `time=`."""

    position: int | None
    read: str | None
    roots: str | None
    time: str | None


def parsed(args: list[str]) -> Request:
    """Read the arguments of a case.

    `index=` and `read=` come both or neither, `time=` exactly with a verify
    read, `roots=` only with one; each key once.
    """
    given: dict[str, str] = {}
    for arg in args:
        key, equals, value = arg.partition("=")
        if not equals or key in given or key not in {"index", "read", "roots", "time"}:
            msg = f"bad argument {arg!r}"
            raise ValueError(msg)
        given[key] = value
    read = given.get("read")
    if read is not None and read not in INFO | VERIFY:
        msg = f"bad read {read!r}"
        raise ValueError(msg)
    verify = read in VERIFY
    if (
        ("index" in given) != (read is not None)
        or ("time" in given) != verify
        or ("roots" in given and not verify)
    ):
        msg = f"bad arguments {args!r}"
        raise ValueError(msg)
    index = integer(given["index"]) if "index" in given else None
    return Request(index, read, given.get("roots"), given.get("time"))


def fields(document: starlightpdf.Document) -> str:
    """Return each signature's field, in order, `,`-joined, or `none`."""
    found: list[str] = []
    for signature in document.signatures:
        if len(found) == MOST:
            msg = f"more than {MOST} signatures"
            raise ValueError(msg)
        found.append(signature.info.field)
    return ",".join(found) or "none"


def nth(document: starlightpdf.Document, index: int) -> starlightpdf.Signature:
    """Return signature `index` of `document`, 0-based."""
    for at, signature in enumerate(document.signatures):
        if at == index:
            return signature
    msg = f"no signature {index}"
    raise ValueError(msg)


def signatures(kind: str, args: list[str]) -> str:
    """List the signed fields of the file first in `args`, or read one value.

    Without `index=` and `read=` the fields, `,`-joined; else the `read=`
    value of signature `index=`, 0-based. Empty is `none`.
    """
    path, *rest = args
    return answer(open_document(source(kind, path), {}), parsed(rest))


def answer(document: starlightpdf.Document, request: Request) -> str:
    """Return the signed fields of `document`, or the value `request` reads."""
    if request.position is None or request.read is None:
        return fields(document)
    signature = nth(document, request.position)
    if request.read in INFO:
        return INFO[request.read](signature.info) or "none"
    roots = (ROOT / request.roots).read_bytes() if request.roots is not None else b""
    verified = signature.verify(roots=roots, time=request.time or "")
    return VERIFY[request.read](verified)
