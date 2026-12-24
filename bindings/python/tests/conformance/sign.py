"""The sign cases: a signature prepared, made by the runner, finalized, then read.

ISO 32000-2:2020, 12.8. The runner signs with the corpus generator's RSA.
"""

from __future__ import annotations

import re
import sys
import tempfile
from pathlib import Path
from typing import TYPE_CHECKING, NamedTuple, TypedDict, cast

import starlightpdf

from conformance import (
    INTEGER,
    ROOT,
    entry,
    object_at,
    open_document,
    reached,
    resolve,
    source,
)
from conformance.forms import reached as shown
from conformance.signatures import Request, answer, parsed

sys.path.append(str(ROOT / "tests" / "corpus-generators"))

from signatures import (
    CONTEXT,
    SEQUENCE,
    SHA1,
    SHA256,
    SHA384,
    SHA512,
    SHORT,
    SIGNED_DATA,
    Rsa,
    oid,
    pkcs1,
)

if TYPE_CHECKING:
    from starlightpdf import _Digest as Digest
    from starlightpdf import _SignatureKind as SignatureKind

CHAIN = "tests/corpus/signatures/signer-chain.der"
KEY = ROOT / "tests" / "corpus" / "signatures" / "signer-key.bin"
TOKEN = ROOT / "tests" / "corpus" / "signatures" / "token.tst"
WIDTH = 256  # Bytes of n and of d in KEY.
OVERSIZED = 1 << 20  # Zero bytes of finalize=oversized's timestamp.
BEFORE = b"%held before\n"  # What the target holds before prepare.
HASHES = {"Sha1": SHA1, "Sha256": SHA256, "Sha384": SHA384, "Sha512": SHA512}
KINDS = {
    "Approval",
    "Certification",
    "CertificationAnnotations",
    "CertificationForms",
    "DocumentTimestamp",
}
TEXTS = {"contact", "field", "location", "reason"}
OPTIONS = {"certificates", "digest", "kind", *TEXTS}
FINALIZES = {"timestamp", "oversized", "bare", "key"}
VERIFY_KEYS = {"index", "read", "roots", "time"}
# Each kind of argument's place in a case: open, sink, prepare, steps, read.
PASSWORD, MEMORY, OPTION, STEP, READ = range(5)
RANGE_ITEMS = 4  # Of a ByteRange [0 a b c].
HEADER = 2  # Bytes of a DER tag and short length.
LENGTH_BYTES = 4  # The most bytes of a long length this runner reads.
# One hexadecimal string (ISO 32000-2:2020, 7.3.4.3).
HEXADECIMAL = re.compile(rb"<[0-9A-Fa-f\0\t\n\f\r ]*>")


class PrepareOptions(TypedDict, total=False):
    """The prepare options of a case."""

    certificates: bytes
    contact: str
    digest: Digest
    field: str
    kind: SignatureKind
    location: str
    reason: str


class Case(NamedTuple):
    """The open options, sink, prepare options, steps and read of a case.

    `steps` holds each finalize's value, empty for a plain one; `read` a read's key
    and value, else `fields`: the signed fields, or what `request` reads.
    """

    opened: dict[str, str]
    memory: bool
    options: PrepareOptions
    steps: list[str]
    read: tuple[str, str]
    request: Request


def place(arg: str) -> int:
    """Return where `arg` goes in a case."""
    key, equals, value = arg.partition("=")
    if key == "password" and equals:
        return PASSWORD
    if arg == "memory":
        return MEMORY
    if key in OPTIONS and equals:
        return OPTION
    if arg == "finalize" or (key == "finalize" and value in FINALIZES):
        return STEP
    if (key in VERIFY_KEYS and equals) or (key in {"object", "gap"} and value):
        return READ
    if arg == "prefix":
        return READ
    msg = f"bad argument {arg!r}"
    raise ValueError(msg)


def case_of(args: list[str]) -> Case:
    """Read a case's arguments, in order, each but a step once, one read at most."""
    opened: dict[str, str] = {}
    given: dict[str, str] = {}
    steps: list[str] = []
    reads: list[str] = []
    read = ("fields", "")
    memory = False
    at = PASSWORD
    for arg in args:
        where = place(arg)
        key, _, value = arg.partition("=")
        repeated = key in opened or key in given or (where == MEMORY and memory)
        if where < at or repeated:
            msg = f"argument {arg!r} out of order or repeated"
            raise ValueError(msg)
        at = where
        if where == PASSWORD:
            opened[key] = value
        elif where == MEMORY:
            memory = True
        elif where == OPTION:
            given[key] = value
        elif where == STEP:
            steps.append(value)
        elif key in VERIFY_KEYS and read[0] == "fields":
            reads.append(arg)
        elif not reads and read[0] == "fields":
            read = (key, value)
        else:
            msg = f"more than one read in {args!r}"
            raise ValueError(msg)
    return Case(opened, memory, options_of(given), steps, read, parsed(reads))


def options_of(given: dict[str, str]) -> PrepareOptions:
    """Return the prepare options `given`; certificates CHAIN unless given."""
    chain = given.get("certificates", CHAIN)
    options = PrepareOptions(
        certificates=(ROOT / chain).read_bytes() if chain else b"",
        contact=given.get("contact", ""),
        field=given.get("field", ""),
        location=given.get("location", ""),
        reason=given.get("reason", ""),
    )
    if "digest" in given:
        options["digest"] = cast("Digest", chosen(given["digest"], set(HASHES)))
    if "kind" in given:
        options["kind"] = cast("SignatureKind", chosen(given["kind"], KINDS))
    return options


def chosen(value: str, names: set[str]) -> str:
    """Return `value`, one of `names`."""
    if value not in names:
        msg = f"bad name {value!r}"
        raise ValueError(msg)
    return value


def key() -> Rsa:
    """Return the key in KEY: n, then d, big-endian."""
    data = KEY.read_bytes()
    return Rsa(int.from_bytes(data[:WIDTH]), int.from_bytes(data[WIDTH : 2 * WIDTH]))


def sign(kind: str, args: list[str]) -> str:
    """Prepare the file first in `args`, run the steps, then read what was written.

    The sink is in memory with `memory`, else over a file that already holds bytes.
    """
    path, *rest = args
    case = case_of(rest)
    document = open_document(source(kind, path), case.opened)
    if case.memory:
        return run(document, case, path, starlightpdf.Sink.in_memory(), None)
    with tempfile.TemporaryDirectory() as directory:
        target = Path(directory) / "signed.pdf"
        target.write_bytes(BEFORE)
        sink = starlightpdf.Sink.from_file(target)
        return run(document, case, path, sink, target)


def run(
    document: starlightpdf.Document,
    case: Case,
    path: str,
    sink: starlightpdf.Sink,
    target: Path | None,
) -> str:
    """Prepare `document`, from the file at `path`, to `sink` over `target`; then on.

    A failed prepare or finalize gives its code, then ` changed` when `target`
    differs from before that call.
    """

    def held() -> bytes:
        return b"" if target is None else target.read_bytes()

    hashing = HASHES[case.options.get("digest", "Sha256")]
    signature = b""
    before = held()
    try:
        pending = document.prepare_signature(sink, **case.options)
        for step in case.steps:
            if step not in {"bare", "key"} and not signature:
                signature = pkcs1(key(), hashing).sign(pending.to_sign())
            before = held()
            finalized(pending, step, signature)
    except starlightpdf.PdfError as error:
        return error.code + (" changed" if held() != before else "")
    return read(case, path, sink.take_bytes() if target is None else held())


def finalized(
    pending: starlightpdf.PendingSignature, step: str, signature: bytes
) -> None:
    """Finalize `pending` as `step` says, with `signature` where it signs."""
    if step == "bare":
        pending.finalize()
    elif step == "key":
        pending.finalize(private_key=KEY.read_bytes())
    elif step == "timestamp":
        pending.finalize(signature=signature, timestamp=TOKEN.read_bytes())
    elif step == "oversized":
        pending.finalize(signature=signature, timestamp=bytes(OVERSIZED))
    else:
        pending.finalize(signature=signature)


def read(case: Case, path: str, data: bytes) -> str:
    """Read `data`, written from the file at `path`, as `case` says."""
    kind, value = case.read
    if kind == "prefix":
        return str(data.startswith((ROOT / path).read_bytes())).lower()
    document = open_document(starlightpdf.Source.from_bytes(bytes=data), case.opened)
    if kind == "object":
        return shown(document, value)
    if kind == "gap":
        return gap(document, value, data)
    return answer(document, case.request)


def gap(document: starlightpdf.Document, path: str, data: bytes) -> str:
    """Name what bytes a to b of `data` are, of the ByteRange [0 a b c] at `path`."""
    found = entry(object_at(document, reached(document, path)), "ByteRange")
    items = resolve(document, found) if found is not None else []
    listed = items if isinstance(items, list) else []
    numbers = [
        int(item)
        for item in listed
        if isinstance(item, str) and INTEGER.fullmatch(item)
    ]
    if len(numbers) != len(listed) or len(numbers) != RANGE_ITEMS:
        return "bad-range"
    start, a, b, c = numbers
    if start != 0 or not 0 < a < b or b + c != len(data):
        return "bad-range"
    if not HEXADECIMAL.fullmatch(data[a:b]):
        return "not-a-string"
    digits = re.sub(rb"[^0-9A-Fa-f]", b"", data[a:b])
    if not digits.strip(b"0"):
        return "zeros"
    padded = digits + b"0" * (len(digits) % 2)
    return "signed-data" if signed_data(bytes.fromhex(padded.decode())) else "other"


def signed_data(data: bytes) -> bool:
    """Whether `data` begins a DER ContentInfo of SignedData (RFC 5652, 3, 5.1)."""
    if len(data) < HEADER or data[0] != SEQUENCE:
        return False
    size, start = data[1], HEADER
    if size > SHORT:
        count = size & SHORT
        if not 0 < count <= LENGTH_BYTES:
            return False
        size, start = int.from_bytes(data[HEADER : HEADER + count]), HEADER + count
    if start + size > len(data):
        return False
    kind = oid(SIGNED_DATA)
    content = data[start : start + size]
    return content.startswith(kind) and content[len(kind) : len(kind) + 1] == bytes(
        [CONTEXT]
    )
