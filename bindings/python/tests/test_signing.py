"""Signing with a signature the caller makes, checked without the library.

Clauses are ISO 32000-2:2020's. Keys, certificates, signatures and expected bytes come
from the corpus generator, hashlib and pow.
"""

from __future__ import annotations

import re
import sys
import tempfile
import unittest
from pathlib import Path
from typing import TYPE_CHECKING, NamedTuple

import starlightpdf
from conformance import ROOT, Name, Obj, entry, parse_object, string_bytes, text, tokens

sys.path.append(str(ROOT / "tests" / "corpus-generators"))

from signatures import (
    CONTENT_TYPE,
    CONTEXT,
    DATA,
    MESSAGE_DIGEST,
    NULL,
    SET,
    SHA256,
    SHA384,
    SHA512,
    SHORT,
    SIGNED_DATA,
    SIGNING_CERTIFICATE_V2,
    E,
    Hash,
    Pki,
    Signer,
    attribute,
    build,
    ecdsa,
    integer,
    octets,
    oid,
    pkcs1,
    seq,
    set_of,
    tlv,
    token,
)

if TYPE_CHECKING:
    from collections.abc import Callable

    from starlightpdf import _Digest as Digest

ONE_PAGE = ROOT / "tests" / "corpus" / "page-count" / "one-page.pdf"
SIGNED = ROOT / "tests" / "corpus" / "save" / "signed.pdf"
ROOTS = ROOT / "tests" / "corpus" / "signatures" / "root.der"
# Within the signer's validity (RFC 5280, 4.1.2.5).
TIME = "2026-06-01T00:00:00Z"
# id-aa-signatureTimeStampToken (RFC 3161, Appendix A).
STAMP_ATTRIBUTE = "1.2.840.113549.1.9.16.2.14"
HASHES: dict[Digest, Hash] = {"Sha256": SHA256, "Sha384": SHA384, "Sha512": SHA512}
UNSIGNED = CONTEXT | 1  # SignerInfo's [1] unsignedAttrs (RFC 5652, 5.3).
RANGE_ITEMS = 4  # Of a ByteRange [0 a b c].
HEADER = 2  # Bytes of a DER tag and short length.
# An indirect object's start (7.3.10); only from a run of digits' first, so linear.
OBJECT = re.compile(rb"(?<!\d)\d+\s+\d+\s+obj\b")
CACHE: dict[str, Pki] = {}


def pki() -> Pki:
    """Return the generator's keys and certificates, built once."""
    if "pki" not in CACHE:
        CACHE["pki"] = build()
    return CACHE["pki"]


class Element(NamedTuple):
    """A DER element: its tag, contents and whole encoding (X.690, 8.1)."""

    tag: int
    content: bytes
    encoding: bytes


def element(data: bytes) -> Element:
    """Return the DER element at the start of `data`, of a one-byte tag."""
    size, start = data[1], HEADER
    if size > SHORT:
        count = size & SHORT
        size, start = int.from_bytes(data[HEADER : HEADER + count]), HEADER + count
    end = start + size
    if end > len(data):
        msg = "a DER element past its data"
        raise ValueError(msg)
    return Element(data[0], data[start:end], data[:end])


def children(parent: Element) -> list[Element]:
    """Return the elements within `parent`, in order."""
    found: list[Element] = []
    rest = parent.content
    while rest:
        found.append(element(rest))
        rest = rest[len(found[-1].encoding) :]
    return found


def prepared(
    source: Path,
    target: Path,
    certificates: bytes,
    digest: Digest = "Sha256",
    field: str = "",
) -> starlightpdf.PendingSignature:
    """Prepare the file at `source` to a file sink over `target`."""
    document = starlightpdf.Document.open(
        starlightpdf.Source.from_bytes(bytes=source.read_bytes())
    )
    return document.prepare_signature(
        starlightpdf.Sink.from_file(target),
        certificates=certificates,
        digest=digest,
        field=field,
    )


def dictionary(data: bytes, start: int) -> tuple[Obj, range]:
    """Return the dictionary of SubFilter ETSI.CAdES.detached after `start`.

    Also the span of its bytes, from its << to its endobj.
    """
    at = data.index(b"/ETSI.CAdES.detached", start)
    opened = list(OBJECT.finditer(data, start, at))[-1].end()
    begin = data.index(b"<<", opened)
    end = data.index(b"endobj", at)
    return parse_object(tokens(data[begin:end].decode("latin-1")), 0)[0], range(
        begin, end
    )


def byte_range(found: Obj) -> tuple[int, int, int]:
    """Return a, b and c of the ByteRange [0 a b c] of `found` (12.8.1)."""
    items = entry(found, "ByteRange")
    if not isinstance(items, list) or len(items) != RANGE_ITEMS:
        msg = f"no ByteRange of four: {items!r}"
        raise AssertionError(msg)
    start, a, b, c = (int(text(item)) for item in items)
    if start != 0:
        msg = f"a ByteRange from {start}"
        raise AssertionError(msg)
    return a, b, c


def covered(data: bytes, start: int) -> bytes:
    """Return the bytes the ByteRange of the signature after `start` covers."""
    a, b, c = byte_range(dictionary(data, start)[0])
    return data[:a] + data[b : b + c]


def signer_info(data: bytes, start: int) -> list[Element]:
    """Return the fields of the SignerInfo in the Contents of the signature.

    The signature's dictionary is after `start`; Contents holds a ContentInfo of
    SignedData, its one SignerInfo last (RFC 5652, 3, 5.1, 5.3).
    """
    held = string_bytes(text(entry(dictionary(data, start)[0], "Contents")))
    _, wrapped = children(element(held))
    signer_infos = children(children(wrapped)[0])[-1]
    (info,) = children(signer_infos)
    return children(info)


def emsa_pkcs1(hashing: Hash, message: bytes, size: int) -> bytes:
    """Return EMSA-PKCS1-v1_5 of `message`, `size` bytes (RFC 8017, 9.2)."""
    info = seq(seq(oid(hashing.oid), NULL), octets(hashing.digest(message)))
    return b"\0\1" + b"\xff" * (size - len(info) - 3) + b"\0" + info


def verified(data: bytes, roots: bytes) -> starlightpdf.Verification:
    """Return the library's check of the one signature of `data` at TIME."""
    document = starlightpdf.Document.open(starlightpdf.Source.from_bytes(bytes=data))
    (signature,) = list(document.signatures)
    return signature.verify(roots=roots, time=TIME)


class Signing(unittest.TestCase):
    """Preparing a signature, the bytes to sign and the signature written."""

    def test_the_byte_range_leaves_out_only_contents(self) -> None:
        """The ByteRange [0 a b c] covers the file but Contents' hex string (12.8.1).

        A new field, or the unsigned Witness (12.7.5.5), gets a signature dictionary
        of SubFilter ETSI.CAdES.detached (12.8.3.4) in an incremental update (7.5.6);
        bytes a to b are its Contents, a hexadecimal string (7.3.4.3).
        """
        chain = pki().signer.der + pki().ca.der
        for source, field in ((ONE_PAGE, ""), (SIGNED, "Witness")):
            with (
                self.subTest(source=source.name),
                tempfile.TemporaryDirectory() as directory,
            ):
                target = Path(directory) / "signed.pdf"
                prepared(source, target, chain, field=field)
                data = target.read_bytes()
                original = source.read_bytes()
                self.assertEqual(data[: len(original)], original)
                found, span = dictionary(data, len(original))
                self.assertEqual(entry(found, "SubFilter"), Name("ETSI.CAdES.detached"))
                a, b, c = byte_range(found)
                self.assertLess(0, a)
                self.assertLess(a, b)
                self.assertEqual(b + c, len(data))
                self.assertIn(a, span)
                self.assertLessEqual(b, span.stop)
                self.assertTrue(data[span.start : a].rstrip().endswith(b"/Contents"))
                contents = text(entry(found, "Contents"))
                self.assertTrue(contents.startswith("<"))
                self.assertEqual(data[a:b], contents.encode("latin-1"))

    def test_to_sign_equals_the_attributes_built_without_the_library(self) -> None:
        """to_sign is the DER SET OF the signed attributes (RFC 5652, 5.3, 5.4).

        Content type id-data (11.1), the message digest of the ByteRange bytes (11.2)
        and signing-certificate-v2 of one ESSCertIDv2 without issuerSerial, whose
        hashAlgorithm is left out at its default SHA-256 (RFC 5035, 3; X.690, 11.5),
        in DER's order (X.690, 11.6). Each call gives the same bytes.
        """
        signer = pki().signer
        chain = signer.der + pki().ca.der
        for digest, hashing in HASHES.items():
            with (
                self.subTest(digest=digest),
                tempfile.TemporaryDirectory() as directory,
            ):
                target = Path(directory) / "signed.pdf"
                pending = prepared(ONE_PAGE, target, chain, digest)
                data = target.read_bytes()
                signed = covered(data, len(ONE_PAGE.read_bytes()))
                algorithm = [] if hashing == SHA256 else [seq(oid(hashing.oid))]
                certificate = seq(*algorithm, octets(hashing.digest(signer.der)))
                expected = set_of(
                    attribute(CONTENT_TYPE, oid(DATA)),
                    attribute(MESSAGE_DIGEST, octets(hashing.digest(signed))),
                    attribute(SIGNING_CERTIFICATE_V2, seq(seq(certificate))),
                )
                self.assertEqual(pending.to_sign(), expected)
                self.assertEqual(pending.to_sign(), expected)

    def test_a_finalized_signature_verifies_without_the_library(self) -> None:
        """Contents holds a CMS SignedData whose signature checks (RFC 5652, 5).

        A ContentInfo of SignedData (3, 5.1) holding the chain given, its SignerInfo
        naming the signer by issuer and serial number (5.3), its signed attributes,
        as a SET, to_sign, their message digest that of the ByteRange bytes (5.4,
        11.2), and RSASSA-PKCS1-v1_5 over them that RSAVP1 checks (RFC 8017, 8.2.2).
        The library's check agrees, trusted with the chain's root (RFC 5280, 6.1).
        """
        found = pki()
        chain = found.signer.der + found.ca.der
        with tempfile.TemporaryDirectory() as directory:
            target = Path(directory) / "signed.pdf"
            pending = prepared(ONE_PAGE, target, chain)
            attributes = pending.to_sign()
            pending.finalize(signature=pkcs1(found.key, SHA256).sign(attributes))
            data = target.read_bytes()
        start = len(ONE_PAGE.read_bytes())
        held = string_bytes(text(entry(dictionary(data, start)[0], "Contents")))
        kind, wrapped = children(element(held))
        self.assertEqual(kind.encoding, oid(SIGNED_DATA))
        self.assertEqual(wrapped.tag, CONTEXT)
        certificates = [
            field for field in children(children(wrapped)[0]) if field.tag == CONTEXT
        ]
        self.assertEqual(len(certificates), 1)
        self.assertEqual(certificates[0].content, chain)
        info = signer_info(data, start)
        self.assertEqual(
            info[1].encoding, seq(found.signer.issuer, integer(found.signer.serial))
        )
        self.assertEqual(info[3].tag, CONTEXT)
        self.assertEqual(bytes([SET]) + info[3].encoding[1:], attributes)
        digests = [
            children(values)[0].content
            for name, values in map(children, children(element(attributes)))
            if name.encoding == oid(MESSAGE_DIGEST)
        ]
        self.assertEqual(len(digests), 1)
        self.assertEqual(digests[0], SHA256.digest(covered(data, start)))
        size = (found.key.n.bit_length() + 7) // 8
        s = int.from_bytes(info[5].content)
        self.assertEqual(
            pow(s, E, found.key.n).to_bytes(size),
            emsa_pkcs1(SHA256, attributes, size),
        )
        verification = verified(data, ROOTS.read_bytes())
        self.assertTrue(verification.intact)
        self.assertTrue(verification.trusted)

    def test_the_algorithm_follows_the_key(self) -> None:
        """The signature algorithm is the signer key's, under the digest asked.

        sha*WithRSAEncryption, parameters NULL, for an RSA key (RFC 5754, 3.2);
        ecdsa-with-SHA*, no parameters, for P-256 and P-384 (3.3); digestAlgorithm
        without parameters (2). The library's check finds each intact.
        """
        found = pki()
        p256, p256_cert = found.p256
        p384, p384_cert = found.p384
        keys: list[tuple[str, bytes, Callable[[Hash], Signer], Callable[[Hash], bytes]]]
        keys = [
            (
                "RSA",
                found.signer.der,
                lambda hashing: pkcs1(found.key, hashing),
                lambda hashing: seq(oid(hashing.rsa), NULL),
            ),
            (
                "P-256",
                p256_cert.der,
                lambda hashing: ecdsa(p256, hashing),
                lambda hashing: seq(oid(hashing.ecdsa)),
            ),
            (
                "P-384",
                p384_cert.der,
                lambda hashing: ecdsa(p384, hashing),
                lambda hashing: seq(oid(hashing.ecdsa)),
            ),
        ]
        for label, certificate, signer, algorithm in keys:
            for digest, hashing in HASHES.items():
                with (
                    self.subTest(key=label, digest=digest),
                    tempfile.TemporaryDirectory() as directory,
                ):
                    target = Path(directory) / "signed.pdf"
                    chain = certificate + found.ca.der
                    pending = prepared(ONE_PAGE, target, chain, digest)
                    attributes = pending.to_sign()
                    pending.finalize(signature=signer(hashing).sign(attributes))
                    data = target.read_bytes()
                    info = signer_info(data, len(ONE_PAGE.read_bytes()))
                    self.assertEqual(info[2].encoding, seq(oid(hashing.oid)))
                    self.assertEqual(info[4].encoding, algorithm(hashing))
                    self.assertTrue(verified(data, b"").intact)

    def test_the_timestamp_is_stored_as_an_attribute(self) -> None:
        """The timestamp is the unsigned attribute signatureTimeStampToken, as given.

        SignerInfo's last field is [1] unsignedAttrs (RFC 5652, 5.3) of the one
        attribute id-aa-signatureTimeStampToken (RFC 3161, Appendix A).
        """
        found = pki()
        stamp = token(found, b"a time-stamp of the signature")
        chain = found.signer.der + found.ca.der
        with tempfile.TemporaryDirectory() as directory:
            target = Path(directory) / "signed.pdf"
            pending = prepared(ONE_PAGE, target, chain)
            signature = pkcs1(found.key, SHA256).sign(pending.to_sign())
            pending.finalize(signature=signature, timestamp=stamp)
            data = target.read_bytes()
        info = signer_info(data, len(ONE_PAGE.read_bytes()))
        self.assertEqual(
            info[-1].encoding, tlv(UNSIGNED, attribute(STAMP_ATTRIBUTE, stamp))
        )
