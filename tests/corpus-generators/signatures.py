"""Corpus files under signatures/: signed files, their certificates and CMS (12.8).

Clauses are ISO 32000-2:2020. Keys derive from fixed labels. Certificates follow
RFC 5280, CMS SignedData RFC 5652, RSA RFC 8017, ECDSA FIPS 186-5 with RFC 6979 nonces,
Ed25519 RFC 8032. A root and its intermediate CA, of path length 0, are valid 2020 to
9999; the CA's signers 2024 to 2030.
"""

import hashlib
import hmac
import math
from collections.abc import Callable, Sequence
from dataclasses import dataclass

from pdf import V20, numbered, objects, packed, stream, write
from security import AESV2, IV, cbc, encrypted, object_key, sealed
from xref import FREE, ending, member, used

# DER tags and the longest length of one byte (X.690, 8.1.2, 8.1.3).
BOOLEAN, INTEGER, BIT_STRING, OCTET_STRING, NULL_TAG, OID = 1, 2, 3, 4, 5, 6
UTF8, PRINTABLE, UTC_TIME, GENERALIZED_TIME = 0x0C, 0x13, 0x17, 0x18
SEQUENCE, SET, CONTEXT = 0x30, 0x31, 0xA0
SHORT = 0x7F
NULL = bytes([NULL_TAG, 0])
TRUE = bytes([BOOLEAN, 1, 0xFF])

RSA_ENCRYPTION = "1.2.840.113549.1.1.1"
MGF1 = "1.2.840.113549.1.1.8"
RSASSA_PSS = "1.2.840.113549.1.1.10"
EC_PUBLIC_KEY = "1.2.840.10045.2.1"
ED25519 = "1.3.101.112"
DATA = "1.2.840.113549.1.7.1"
SIGNED_DATA = "1.2.840.113549.1.7.2"
CONTENT_TYPE = "1.2.840.113549.1.9.3"
MESSAGE_DIGEST = "1.2.840.113549.1.9.4"
TST_INFO = "1.2.840.113549.1.9.16.1.4"
SIGNING_CERTIFICATE_V2 = "1.2.840.113549.1.9.16.2.47"
# A time-stamp policy under the example arc (X.660, A.2).
POLICY = "2.999.1"
COMMON_NAME, COUNTRY, LOCALITY = "2.5.4.3", "2.5.4.6", "2.5.4.7"
ORGANIZATION, UNIT = "2.5.4.10", "2.5.4.11"
SUBJECT_KEY, KEY_USAGE, BASIC_CONSTRAINTS = "2.5.29.14", "2.5.29.15", "2.5.29.19"
AUTHORITY_KEY, EXTENDED_KEY_USAGE = "2.5.29.35", "2.5.29.37"
TIME_STAMPING = "1.3.6.1.5.5.7.3.8"
# keyUsage bits (RFC 5280, 4.2.1.3).
DIGITAL_SIGNATURE, NON_REPUDIATION, KEY_CERT_SIGN, CRL_SIGN = 0, 1, 5, 6


def tlv(tag: int, content: bytes) -> bytes:
    """Return `content` under `tag`, its length definite (X.690, 8.1)."""
    size = len(content)
    if size <= SHORT:
        return bytes([tag, size]) + content
    length = size.to_bytes((size.bit_length() + 7) // 8)
    return bytes([tag, 0x80 | len(length)]) + length + content


def seq(*items: bytes) -> bytes:
    """Return a SEQUENCE of `items`."""
    return tlv(SEQUENCE, b"".join(items))


def set_of(*items: bytes) -> bytes:
    """Return a SET OF `items`, in DER's order (X.690, 11.6)."""
    return tlv(SET, b"".join(sorted(items)))


def explicit(number: int, item: bytes) -> bytes:
    """Return `item` under context tag `number`."""
    return tlv(CONTEXT | number, item)


def integer(value: int) -> bytes:
    """Return the INTEGER `value`, at least 0, in the fewest bytes (X.690, 8.3)."""
    return tlv(INTEGER, value.to_bytes(value.bit_length() // 8 + 1))


def oid(dotted: str) -> bytes:
    """Return the OBJECT IDENTIFIER `dotted` (X.690, 8.19)."""
    first, second, *rest = map(int, dotted.split("."))
    out = bytearray()
    for arc in (40 * first + second, *rest):
        chunk = [arc & 0x7F]
        high = arc >> 7
        while high:
            chunk.append(0x80 | high & 0x7F)
            high >>= 7
        out += bytes(reversed(chunk))
    return tlv(OID, bytes(out))


def octets(data: bytes) -> bytes:
    """Return the OCTET STRING `data`."""
    return tlv(OCTET_STRING, data)


def bits(data: bytes, unused: int = 0) -> bytes:
    """Return the BIT STRING `data`, its last `unused` bits not counted."""
    return tlv(BIT_STRING, bytes([unused]) + data)


def named_bits(*positions: int) -> bytes:
    """Return a BIT STRING of the bits at `positions`, no trailing 0 (X.690, 11.2.2)."""
    last = max(positions)
    value = sum(1 << 7 - at % 8 << 8 * (last // 8 - at // 8) for at in positions)
    return bits(value.to_bytes(last // 8 + 1), 7 - last % 8)


@dataclass(frozen=True)
class Hash:
    """A digest algorithm: hashlib's name and its OIDs, alone, with RSA, with ECDSA."""

    name: str
    oid: str
    rsa: str
    ecdsa: str

    def digest(self, data: bytes) -> bytes:
        """Return the digest of `data`."""
        return hashlib.new(self.name, data).digest()

    def identifier(self, parameters: bytes = b"") -> bytes:
        """Return its AlgorithmIdentifier, of `parameters`."""
        return seq(oid(self.oid), parameters)


SHA1 = Hash("sha1", "1.3.14.3.2.26", "1.2.840.113549.1.1.5", "1.2.840.10045.4.1")
SHA224 = Hash(
    "sha224", "2.16.840.1.101.3.4.2.4", "1.2.840.113549.1.1.14", "1.2.840.10045.4.3.1"
)
SHA256 = Hash(
    "sha256", "2.16.840.1.101.3.4.2.1", "1.2.840.113549.1.1.11", "1.2.840.10045.4.3.2"
)
SHA384 = Hash(
    "sha384", "2.16.840.1.101.3.4.2.2", "1.2.840.113549.1.1.12", "1.2.840.10045.4.3.3"
)
SHA512 = Hash(
    "sha512", "2.16.840.1.101.3.4.2.3", "1.2.840.113549.1.1.13", "1.2.840.10045.4.3.4"
)


@dataclass(frozen=True)
class Public:
    """A public key: its AlgorithmIdentifier and the bits of its subjectPublicKey."""

    algorithm: bytes
    key: bytes

    def info(self) -> bytes:
        """Return its SubjectPublicKeyInfo (RFC 5280, 4.1.2.7)."""
        return seq(self.algorithm, bits(self.key))

    def identifier(self) -> bytes:
        """Return its key identifier, the SHA-1 of its bits (RFC 5280, 4.2.1.2)."""
        return hashlib.sha1(self.key, usedforsecurity=False).digest()


@dataclass(frozen=True)
class Signer:
    """A way to sign: its AlgorithmIdentifier and the signature of a message."""

    algorithm: bytes
    sign: Callable[[bytes], bytes]


E = 65537
# A modulus wider than verification takes (RFC 8017, 3.1).
LARGE_BITS = 4104
SMALL = [n for n in range(2, 2000) if all(n % d for d in range(2, math.isqrt(n) + 1))]
WITNESSES = 24


def probable(n: int) -> bool:
    """Return whether odd `n`, over 2000, passes Miller-Rabin (FIPS 186-5, B.3)."""
    if any(n % p == 0 for p in SMALL):
        return False
    odd, twos = n - 1, 0
    while odd % 2 == 0:
        odd //= 2
        twos += 1
    for witness in SMALL[:WITNESSES]:
        x = pow(witness, odd, n)
        if x in {1, n - 1}:
            continue
        for _ in range(twos - 1):
            x = x * x % n
            if x == n - 1:
                break
        else:
            return False
    return True


def expand(label: str, size: int) -> bytes:
    """Return `size` bytes: the SHA-512 of `label`, then of each 64 bytes before."""
    out = hashlib.sha512(label.encode()).digest()
    while len(out) < size:
        out += hashlib.sha512(out[-64:]).digest()
    return out[:size]


def prime(label: str) -> int:
    """Return the first 1024-bit prime p from `label`'s digest on, gcd(E, p - 1) 1."""
    seed = hashlib.sha512(label.encode()).digest()
    candidate = int.from_bytes(seed + hashlib.sha512(seed).digest()) | 3 << 1022 | 1
    while (candidate - 1) % E == 0 or not probable(candidate):
        candidate += 2
    return candidate


def junk_key(label: str, width: int, exponent: int = E) -> Public:
    """Return an RSA public key of `exponent`, its modulus of `width` bits junk."""
    modulus = int.from_bytes(b"\xff" + expand(label, width // 8 - 1)) | 1
    return Public(
        seq(oid(RSA_ENCRYPTION), NULL), seq(integer(modulus), integer(exponent))
    )


def junk(label: str, width: int) -> Signer:
    """Return RSA with SHA-256, its signature of `width` bits junk.

    The signature is below any junk_key() modulus as wide.
    """

    def sign(_message: bytes) -> bytes:
        return b"\1" + expand(label, width // 8 - 1)

    return Signer(seq(oid(SHA256.rsa), NULL), sign)


@dataclass(frozen=True)
class Rsa:
    """An RSA key of 2048 bits, its modulus and private exponent (RFC 8017, 3)."""

    n: int
    d: int

    @staticmethod
    def derive(label: str) -> "Rsa":
        """Return the key of primes from `label`."""
        p, q = prime(label + " p"), prime(label + " q")
        return Rsa(p * q, pow(E, -1, (p - 1) * (q - 1)))

    def public(self) -> Public:
        """Return its public key (RFC 8017, A.1.1)."""
        key = seq(integer(self.n), integer(E))
        return Public(seq(oid(RSA_ENCRYPTION), NULL), key)

    def raw(self, encoded: bytes) -> bytes:
        """Return RSASP1 of `encoded` (RFC 8017, 5.2.1)."""
        size = (self.n.bit_length() + 7) // 8
        return pow(int.from_bytes(encoded), self.d, self.n).to_bytes(size)


def pkcs1(key: Rsa, digest: Hash, *, plain: bool = False) -> Signer:
    """Return RSASSA-PKCS1-v1_5 with `digest`, as rsaEncryption if `plain` (8.2)."""

    def sign(message: bytes) -> bytes:
        info = seq(digest.identifier(NULL), octets(digest.digest(message)))
        size = (key.n.bit_length() + 7) // 8
        return key.raw(b"\0\1" + b"\xff" * (size - len(info) - 3) + b"\0" + info)

    return Signer(seq(oid(RSA_ENCRYPTION if plain else digest.rsa), NULL), sign)


def mgf1(digest: Hash, seed: bytes, length: int) -> bytes:
    """Return `length` bytes of MGF1 over `seed` (RFC 8017, B.2.1)."""
    out = b""
    for counter in range(-(-length // len(digest.digest(b"")))):
        out += digest.digest(seed + counter.to_bytes(4))
    return out[:length]


def pss(key: Rsa, digest: Hash) -> Signer:
    """Return RSASSA-PSS with `digest`, MGF1 of it and a fixed salt as long (8.1)."""
    salt = digest.digest(b"salt")
    if digest == SHA1:
        # Every parameter its default (RFC 8017, A.2.3).
        parameters = seq()
    else:
        mask = seq(oid(MGF1), digest.identifier(NULL))
        parameters = seq(
            explicit(0, digest.identifier(NULL)),
            explicit(1, mask),
            explicit(2, integer(len(salt))),
        )

    def sign(message: bytes) -> bytes:
        # EMSA-PSS-ENCODE (RFC 8017, 9.1.1).
        width = key.n.bit_length() - 1
        size = (width + 7) // 8
        hashed = digest.digest(bytes(8) + digest.digest(message) + salt)
        block = bytes(size - len(salt) - len(hashed) - 2) + b"\1" + salt
        mask = mgf1(digest, hashed, len(block))
        masked = bytearray(a ^ b for a, b in zip(block, mask, strict=True))
        masked[0] &= 0xFF >> (8 * size - width)
        return key.raw(bytes(masked) + hashed + b"\xbc")

    return Signer(seq(oid(RSASSA_PSS), parameters), sign)


@dataclass(frozen=True)
class Curve:
    """A curve y^2 = x^3 - 3x + b over GF(p), its OID, base point and order."""

    oid: str
    p: int
    b: int
    base: tuple[int, int]
    n: int


# NIST SP 800-186, 3.2.1.
P256 = Curve(
    "1.2.840.10045.3.1.7",
    2**256 - 2**224 + 2**192 + 2**96 - 1,
    0x5AC635D8AA3A93E7B3EBBD55769886BC651D06B0CC53B0F63BCE3C3E27D2604B,
    (
        0x6B17D1F2E12C4247F8BCE6E563A440F277037D812DEB33A0F4A13945D898C296,
        0x4FE342E2FE1A7F9B8EE7EB4A7C0F9E162BCE33576B315ECECBB6406837BF51F5,
    ),
    0xFFFFFFFF00000000FFFFFFFFFFFFFFFFBCE6FAADA7179E84F3B9CAC2FC632551,
)
P384 = Curve(
    "1.3.132.0.34",
    2**384 - 2**128 - 2**96 + 2**32 - 1,
    int(
        "B3312FA7E23EE7E4988E056BE3F82D19181D9C6EFE8141120314088F5013875A"
        "C656398D8A2ED19D2A85C8EDD3EC2AEF",
        16,
    ),
    (
        int(
            "AA87CA22BE8B05378EB1C71EF320AD746E1D3B628BA79B9859F741E082542A38"
            "5502F25DBF55296C3A545E3872760AB7",
            16,
        ),
        int(
            "3617DE4A96262C6F5D9E98BF9292DC29F8F41DBD289A147CE9DA3113B5F0B8C0"
            "0A60B1CE1D7E819D7A431D7C90EA0E5F",
            16,
        ),
    ),
    int(
        "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFC7634D81F4372DDF"
        "581A0DB248B0A77AECEC196ACCC52973",
        16,
    ),
)
P521 = Curve(
    "1.3.132.0.35",
    2**521 - 1,
    int(
        "0051953EB9618E1C9A1F929A21A0B68540EEA2DA725B99B315F3B8B489918EF1"
        "09E156193951EC7E937B1652C0BD3BB1BF073573DF883D2C34F1EF451FD46B50"
        "3F00",
        16,
    ),
    (
        int(
            "00C6858E06B70404E9CD9E3ECB662395B4429C648139053FB521F828AF606B4D"
            "3DBAA14B5E77EFE75928FE1DC127A2FFA8DE3348B3C1856A429BF97E7E31C2E5"
            "BD66",
            16,
        ),
        int(
            "011839296A789A3BC0045C8A5FB42C7D1BD998F54449579B446817AFBD17273E"
            "662C97EE72995EF42640C550B9013FAD0761353C7086A272C24088BE94769FD1"
            "6650",
            16,
        ),
    ),
    int(
        "01FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF"
        "FFFA51868783BF2F966B7FCC0148F709A5D03BB5C9B8899C47AEBB6FB71E9138"
        "6409",
        16,
    ),
)

Point = tuple[int, int] | None


def add(curve: Curve, one: Point, two: Point) -> Point:
    """Return `one` + `two` on `curve`, None the point at infinity."""
    if one is None:
        return two
    if two is None:
        return one
    (x1, y1), (x2, y2), p = one, two, curve.p
    if x1 == x2:
        if (y1 + y2) % p == 0:
            return None
        slope = (3 * x1 * x1 - 3) * pow(2 * y1, -1, p)
    else:
        slope = (y2 - y1) * pow(x2 - x1, -1, p)
    x3 = (slope * slope - x1 - x2) % p
    return x3, (slope * (x1 - x3) - y1) % p


def times(curve: Curve, scalar: int, point: tuple[int, int]) -> tuple[int, int]:
    """Return `scalar` times `point`, for 0 < `scalar` < the order."""
    out: Point = None
    for bit in f"{scalar:b}":
        out = add(curve, out, out)
        if bit == "1":
            out = add(curve, out, point)
    if out is None:
        message = "scalar is a multiple of the order"
        raise ValueError(message)
    return out


def leftmost(digest: bytes, width: int) -> int:
    """Return the leftmost `width` bits of `digest` (RFC 6979, 2.3.2)."""
    value = int.from_bytes(digest)
    return value >> max(0, 8 * len(digest) - width)


@dataclass(frozen=True)
class Ec:
    """An ECDSA key: its curve and private scalar."""

    curve: Curve
    d: int

    @staticmethod
    def derive(curve: Curve, label: str) -> "Ec":
        """Return the key of `curve` from `label`."""
        seed = hashlib.sha512(label.encode()).digest()
        value = int.from_bytes(seed + hashlib.sha512(seed).digest())
        return Ec(curve, value % (curve.n - 1) + 1)

    def public(self) -> Public:
        """Return its public key, uncompressed (SEC 1, 2.3.3; RFC 5480, 2)."""
        size = (self.curve.p.bit_length() + 7) // 8
        x, y = times(self.curve, self.d, self.curve.base)
        point = b"\4" + x.to_bytes(size) + y.to_bytes(size)
        return Public(seq(oid(EC_PUBLIC_KEY), oid(self.curve.oid)), point)

    def nonce(self, digest: Hash, hashed: bytes) -> int:
        """Return k for `hashed`, of `digest` (RFC 6979, 3.2)."""
        order = self.curve.n
        width = order.bit_length()
        size = (width + 7) // 8

        def mac(key: bytes, data: bytes) -> bytes:
            return hmac.new(key, data, digest.name).digest()

        seed = self.d.to_bytes(size) + (leftmost(hashed, width) % order).to_bytes(size)
        v = b"\1" * len(hashed)
        k = mac(b"\0" * len(hashed), v + b"\0" + seed)
        v = mac(k, v)
        k = mac(k, v + b"\1" + seed)
        v = mac(k, v)
        while True:
            t = b""
            while len(t) < size:
                v = mac(k, v)
                t += v
            candidate = leftmost(t, width)
            if 0 < candidate < order:
                return candidate
            k = mac(k, v + b"\0")
            v = mac(k, v)


def ecdsa(key: Ec, digest: Hash) -> Signer:
    """Return ECDSA with `digest` (FIPS 186-5, 6.4.1; RFC 5758, 3.2)."""

    def sign(message: bytes) -> bytes:
        hashed = digest.digest(message)
        order = key.curve.n
        k = key.nonce(digest, hashed)
        r = times(key.curve, k, key.curve.base)[0] % order
        e = leftmost(hashed, order.bit_length())
        s = pow(k, -1, order) * (e + r * key.d) % order
        return seq(integer(r), integer(s))

    return Signer(seq(oid(digest.ecdsa)), sign)


# edwards25519 (RFC 8032, 5.1).
ED_P = 2**255 - 19
ED_D = -121665 * pow(121666, -1, ED_P) % ED_P
ED_L = 2**252 + 27742317777372353535851937790883648493


def ed_add(one: tuple[int, int], two: tuple[int, int]) -> tuple[int, int]:
    """Return `one` + `two` on edwards25519 (RFC 8032, 5.1.4)."""
    (x1, y1), (x2, y2) = one, two
    t = ED_D * x1 * x2 * y1 * y2 % ED_P
    x3 = (x1 * y2 + x2 * y1) * pow(1 + t, -1, ED_P) % ED_P
    return x3, (y1 * y2 + x1 * x2) * pow(1 - t, -1, ED_P) % ED_P


def ed_times(scalar: int, point: tuple[int, int]) -> tuple[int, int]:
    """Return `scalar` times `point` on edwards25519."""
    out = (0, 1)
    for bit in f"{scalar:b}":
        out = ed_add(out, out)
        if bit == "1":
            out = ed_add(out, point)
    return out


def ed_base() -> tuple[int, int]:
    """Return B, of y 4/5 and x even (RFC 8032, 5.1, 5.1.3)."""
    y = 4 * pow(5, -1, ED_P) % ED_P
    u = (y * y - 1) * pow(ED_D * y * y + 1, -1, ED_P) % ED_P
    x = pow(u, (ED_P + 3) // 8, ED_P)
    if (x * x - u) % ED_P:
        x = x * pow(2, (ED_P - 1) // 4, ED_P) % ED_P
    return (ED_P - x if x % 2 else x), y


def ed_encode(point: tuple[int, int]) -> bytes:
    """Return `point` as 32 bytes (RFC 8032, 5.1.2)."""
    x, y = point
    return (y | (x & 1) << 255).to_bytes(32, "little")


@dataclass(frozen=True)
class Ed:
    """An Ed25519 key: its 32-byte secret."""

    secret: bytes

    def expanded(self) -> tuple[int, bytes]:
        """Return the scalar s and the prefix (RFC 8032, 5.1.5)."""
        hashed = hashlib.sha512(self.secret).digest()
        scalar = int.from_bytes(hashed[:32], "little") & (1 << 254) - 8 | 1 << 254
        return scalar, hashed[32:]

    def point(self) -> bytes:
        """Return its public key A."""
        return ed_encode(ed_times(self.expanded()[0], ed_base()))

    def public(self) -> Public:
        """Return its public key (RFC 8410, 4)."""
        return Public(seq(oid(ED25519)), self.point())


def eddsa(key: Ed) -> Signer:
    """Return Ed25519 of the message itself (RFC 8032, 5.1.6; RFC 8419, 3)."""

    def sign(message: bytes) -> bytes:
        scalar, prefix = key.expanded()
        r = int.from_bytes(hashlib.sha512(prefix + message).digest(), "little") % ED_L
        point = ed_encode(ed_times(r, ed_base()))
        k = hashlib.sha512(point + key.point() + message).digest()
        s = (r + int.from_bytes(k, "little") * scalar) % ED_L
        return point + s.to_bytes(32, "little")

    return Signer(seq(oid(ED25519)), sign)


def name(*attributes: tuple[str, str]) -> bytes:
    """Return a Name of an RDN per attribute, most general first (RFC 5280, 4.1.2.4)."""
    rdns = []
    for kind, value in attributes:
        tag = PRINTABLE if kind == COUNTRY else UTF8
        rdns.append(set_of(seq(oid(kind), tlv(tag, value.encode()))))
    return seq(*rdns)


def tests(common: str) -> bytes:
    """Return the Name C=SE, O=StarlightPDF Tests, CN=`common`."""
    return name(
        (COUNTRY, "SE"), (ORGANIZATION, "StarlightPDF Tests"), (COMMON_NAME, common)
    )


@dataclass(frozen=True)
class Cert:
    """A certificate: its DER, subject, issuer, serial number and key identifier."""

    der: bytes
    subject: bytes
    issuer: bytes
    serial: int
    key: bytes


@dataclass(frozen=True)
class Authority:
    """Who signs a certificate: its certificate, None for itself, and its signer."""

    cert: Cert | None
    signer: Signer


def extension(kind: str, value: bytes, *, critical: bool) -> bytes:
    """Return an Extension (RFC 5280, 4.1); `critical` FALSE is left out (DER)."""
    return seq(oid(kind), *([TRUE] if critical else []), octets(value))


def authority(path: int | None = None) -> list[bytes]:
    """Return a CA's extensions: basicConstraints of `path`, keyUsage to sign them."""
    limit = [] if path is None else [integer(path)]
    return [
        extension(BASIC_CONSTRAINTS, seq(TRUE, *limit), critical=True),
        extension(KEY_USAGE, named_bits(KEY_CERT_SIGN, CRL_SIGN), critical=True),
    ]


# The keyUsage of a signer (RFC 5280, 4.2.1.3).
SIGNING = extension(
    KEY_USAGE, named_bits(DIGITAL_SIGNATURE, NON_REPUDIATION), critical=True
)
FOREVER = (tlv(UTC_TIME, b"200101000000Z"), tlv(GENERALIZED_TIME, b"99991231235959Z"))
SIGNER_YEARS = (tlv(UTC_TIME, b"240101000000Z"), tlv(UTC_TIME, b"300101000000Z"))


def certify(
    subject: bytes,
    public: Public,
    issuer: Authority,
    validity: tuple[bytes, bytes],
    extensions: Sequence[bytes],
) -> Cert:
    """Return a v3 certificate, with key identifiers (RFC 5280, 4.1, 4.2.1.1-2).

    Its serial number, of 16 bytes and the high bit set, derives from `subject`.
    """
    serial = int.from_bytes(hashlib.sha256(subject).digest()[:16]) | 1 << 127
    identifier = public.identifier()
    own = [extension(SUBJECT_KEY, octets(identifier), critical=False)]
    names = subject
    if issuer.cert is not None:
        names = issuer.cert.subject
        key = seq(tlv(0x80, issuer.cert.key))
        own.append(extension(AUTHORITY_KEY, key, critical=False))
    body = seq(
        explicit(0, integer(2)),
        integer(serial),
        issuer.signer.algorithm,
        names,
        seq(*validity),
        subject,
        public.info(),
        explicit(3, seq(*extensions, *own)),
    )
    der = seq(body, issuer.signer.algorithm, bits(issuer.signer.sign(body)))
    return Cert(der, subject, names, serial, identifier)


@dataclass(frozen=True)
class Pki:
    """The fixed keys and certificates."""

    root: Cert
    other: Cert
    ca: Cert
    key: Rsa
    signer: Cert
    not_ca: Cert
    orphan: Cert
    tsa: Cert
    p256: tuple[Ec, Cert]
    p384: tuple[Ec, Cert]
    p521: tuple[Ec, Cert]
    ed: tuple[Ed, Cert]
    large: Cert


def build() -> Pki:
    """Return the keys and certificates.

    The root and other root are self-signed. The root issues the CA and Not A CA, whose
    certificate has keyUsage keyCertSign but no basicConstraints; Not A CA issues the
    orphan. The CA issues the RSA signer, the TSA, the other curves' signers and the
    large signer, whose key of LARGE_BITS bits is junk: its size alone matters.
    """
    root_key, other_key = Rsa.derive("root"), Rsa.derive("other root")
    ca_key, not_ca_key = Rsa.derive("intermediate CA"), Rsa.derive("not a CA")
    key = Rsa.derive("signer")
    root_name = tests("StarlightPDF Test Root")
    root = certify(
        root_name,
        root_key.public(),
        Authority(None, pkcs1(root_key, SHA256)),
        FOREVER,
        authority(),
    )
    other = certify(
        name(
            (COUNTRY, "SE"), (ORGANIZATION, "Other Tests"), (COMMON_NAME, "Other Root")
        ),
        other_key.public(),
        Authority(None, pkcs1(other_key, SHA256)),
        FOREVER,
        authority(),
    )
    by_root = Authority(root, pkcs1(root_key, SHA256))
    ca = certify(
        tests("StarlightPDF Test CA"), ca_key.public(), by_root, FOREVER, authority(0)
    )
    usage = named_bits(DIGITAL_SIGNATURE, KEY_CERT_SIGN, CRL_SIGN)
    not_ca = certify(
        tests("Not A CA"),
        not_ca_key.public(),
        by_root,
        FOREVER,
        [extension(KEY_USAGE, usage, critical=True)],
    )
    orphan = certify(
        tests("Orphan Signer"),
        key.public(),
        Authority(not_ca, pkcs1(not_ca_key, SHA256)),
        SIGNER_YEARS,
        [SIGNING],
    )
    by_ca = Authority(ca, pkcs1(ca_key, SHA256))
    subject = name(
        (COUNTRY, "SE"),
        (LOCALITY, "Stockholm"),
        (ORGANIZATION, "Example Signers, Ltd."),
        (UNIT, "Approvals"),
        (COMMON_NAME, "Ada Signer"),
    )
    signer = certify(subject, key.public(), by_ca, SIGNER_YEARS, [SIGNING])
    stamping = extension(EXTENDED_KEY_USAGE, seq(oid(TIME_STAMPING)), critical=True)
    only = extension(KEY_USAGE, named_bits(DIGITAL_SIGNATURE), critical=True)
    tsa = certify(
        tests("StarlightPDF Test TSA"),
        key.public(),
        by_ca,
        SIGNER_YEARS,
        [only, stamping],
    )

    def curve(label: str, chosen: Curve) -> tuple[Ec, Cert]:
        own = Ec.derive(chosen, label)
        subject = tests(label + " Signer")
        return own, certify(subject, own.public(), by_ca, SIGNER_YEARS, [SIGNING])

    large = certify(
        tests("Large Signer"),
        junk_key("large signer", LARGE_BITS),
        by_ca,
        SIGNER_YEARS,
        [SIGNING],
    )
    ed = Ed(hashlib.sha256(b"Ed25519 Signer").digest())
    ed_cert = certify(
        tests("Ed25519 Signer"), ed.public(), by_ca, SIGNER_YEARS, [SIGNING]
    )
    return Pki(
        root,
        other,
        ca,
        key,
        signer,
        not_ca,
        orphan,
        tsa,
        curve("P-256", P256),
        curve("P-384", P384),
        curve("P-521", P521),
        (ed, ed_cert),
        large,
    )


def attribute(kind: str, value: bytes) -> bytes:
    """Return an Attribute of one value (RFC 5652, 5.3)."""
    return seq(oid(kind), set_of(value))


@dataclass(frozen=True)
class Signing:
    """A CMS signer: how, its certificate, digest and the certificates as stored.

    `ess` adds the signing-certificate-v2 attribute (RFC 5035, 3).
    """

    signer: Signer
    cert: Cert
    digest: Hash
    chain: Sequence[Cert]
    ess: bool = False

    def cms(self, content: bytes, *, kind: str = DATA, attached: bool = False) -> bytes:
        """Return a ContentInfo of SignedData over `content` (RFC 5652, 3, 5).

        Signed attributes content-type `kind` and message-digest; `content` within when
        `attached`, else detached.
        """
        attributes = [
            attribute(CONTENT_TYPE, oid(kind)),
            attribute(MESSAGE_DIGEST, octets(self.digest.digest(content))),
        ]
        if self.ess:
            hashed = hashlib.sha256(self.cert.der).digest()
            certs = seq(seq(seq(octets(hashed))))
            attributes.append(attribute(SIGNING_CERTIFICATE_V2, certs))
        signed = set_of(*attributes)
        info = seq(
            integer(1),
            seq(self.cert.issuer, integer(self.cert.serial)),
            self.digest.identifier(),
            bytes([CONTEXT]) + signed[1:],
            self.signer.algorithm,
            octets(self.signer.sign(signed)),
        )
        encapsulated = [explicit(0, octets(content))] if attached else []
        data = seq(
            integer(1 if kind == DATA else 3),
            set_of(self.digest.identifier()),
            seq(oid(kind), *encapsulated),
            explicit(0, b"".join(cert.der for cert in self.chain)),
            set_of(info),
        )
        return seq(oid(SIGNED_DATA), explicit(0, data))


# Bytes of each /Contents, and a ByteRange before it is known.
SIZE = 3072
PLACEHOLDER = " ".join(["?" * 10] * 4)
CONTENT = b"1 0 0 RG 20 20 m 180 180 l S"
REPAINT = b"0 0 1 RG 20 180 m 180 20 l S"
TREE = "<< /Type /Pages /Kids [3 0 R] /Count 1 >>"
PAGE = (
    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources << >> "
    "/Contents 4 0 R /Annots [{}] >>"
)
WIDGET = "/Type /Annot /Subtype /Widget /Rect [0 0 0 0] /F 132 /P 3 0 R"
FORM = "/AcroForm << /Fields [5 0 R] /SigFlags 3 >>"
SIGNED_AT = " /M (D:20250101120000Z)"
APPROVAL = (
    " /Reason (I approve this document) /Location (Malm\\366) "
    "/ContactInfo (signer@example.com) /M (D:20250615103000+02'00')"
)


def signature(
    entries: str = "",
    *,
    kind: str = "Sig",
    subfilter: str = "adbe.pkcs7.detached",
    size: int = SIZE,
) -> str:
    """Return a signature dictionary of `size` bytes of Contents, then `entries`."""
    return (
        f"<< /Type /{kind} /Filter /Adobe.PPKLite /SubFilter /{subfilter} "
        f"/ByteRange [{PLACEHOLDER}] /Contents <{'0' * 2 * size}>{entries} >>"
    )


def seal(
    data: bytes, sign: Callable[[bytes], bytes], until: bytes = b">", size: int = SIZE
) -> tuple[bytes, bytes]:
    """Return `data` signed by `sign` of its signed bytes, and that signature.

    The ByteRange placeholder gets the range up to the next /Contents, of `size` bytes,
    and from the end of `until` on.
    """
    at = data.index(PLACEHOLDER.encode())
    start = data.index(b"<", at)
    end = data.index(until, start) + len(until)
    ranges = " ".join(f"{n:010d}" for n in (0, start, end, len(data) - end))
    data = data.replace(PLACEHOLDER.encode(), ranges.encode())
    der = sign(data[:start] + data[end:])
    if len(der) > size:
        message = f"a signature of {len(der)} bytes passes {size}"
        raise ValueError(message)
    filled = der.hex().encode().ljust(2 * size, b"0")
    return data[: start + 1] + filled + data[start + 1 + 2 * size :], der


def update(data: bytes, bodies: dict[int, str | bytes]) -> bytes:
    """Return `data` and an incremental update of `bodies` by number (7.5.6)."""
    previous = int(data[data.rindex(b"startxref") :].split()[1])
    size = int(data[data.rindex(b"/Size ") :].split()[1])
    out = bytearray(data)
    numbers = sorted(bodies)
    offsets = numbered(out, [(number, bodies[number]) for number in numbers])
    start = len(out)
    out += b"xref\n"
    runs: list[list[tuple[int, int]]] = []
    for number, offset in zip(numbers, offsets, strict=True):
        if runs and runs[-1][-1][0] == number - 1:
            runs[-1].append((number, offset))
        else:
            runs.append([(number, offset)])
    for run in runs:
        out += f"{run[0][0]} {len(run)}\n".encode()
        out += b"".join(f"{offset:010d} 00000 n \n".encode() for _, offset in run)
    size = max(size, numbers[-1] + 1)
    out += f"trailer\n<< /Size {size} /Root 1 0 R /Prev {previous} >>\n".encode()
    out += f"startxref\n{start}\n%%EOF\n".encode()
    return bytes(out)


def single(dictionary: str, field: str = "Signature") -> bytes:
    """Return a page of a signature field `field` whose value is `dictionary`."""
    return write(
        [
            f"<< /Type /Catalog /Pages 2 0 R {FORM} >>",
            TREE,
            PAGE.format("5 0 R"),
            stream("<< ", CONTENT),
            f"<< /FT /Sig /T ({field}) /V 6 0 R {WIDGET} >>",
            dictionary,
        ]
    )


def text_field(value: str, appearance: int) -> str:
    """Return the text field Name of `value` and normal appearance `appearance`."""
    shown = f" /V ({value})" if value else ""
    return (
        f"<< /FT /Tx /T (Name){shown} /DA (/Helv 12 Tf 0 g) /Type /Annot "
        "/Subtype /Widget /Rect [20 150 180 170] /F 4 /P 3 0 R "
        f"/AP << /N {appearance} 0 R >> >>"
    )


def appearance(value: str) -> bytes:
    """Return the text field's appearance stream showing `value` (12.7.4.3)."""
    shown = f" BT /Helv 12 Tf 0 g 2 5 Td ({value}) Tj ET" if value else ""
    keys = (
        "<< /Type /XObject /Subtype /Form /BBox [0 0 160 20] "
        "/Resources << /Font << /Helv 8 0 R >> >> "
    )
    return stream(keys, f"/Tx BMC{shown} EMC".encode())


def docmdp(transform: str) -> str:
    """Return the signature references of a DocMDP of `transform` (12.8.1, 12.8.2.2)."""
    return (
        "/Reference [<< /Type /SigRef /TransformMethod /DocMDP /TransformParams "
        f"<< /Type /TransformParams {transform}/V /1.2 >> >>]"
    )


def form(references: str = "", permissions: str = "") -> list[str | bytes]:
    """Return the objects of a page of the fields Certifier, Name and Approver.

    Certifier (5) is signed by object 10, of `references`; Name (6) is a text field
    without a value; Approver (7) is unsigned. `permissions` are of the catalog.
    """
    fields = (
        "/AcroForm << /Fields [5 0 R 6 0 R 7 0 R] /SigFlags 3 "
        "/DR << /Font << /Helv 8 0 R >> >> /DA (/Helv 0 Tf 0 g) >>"
    )
    return [
        f"<< /Type /Catalog /Pages 2 0 R {fields}{permissions} >>",
        TREE,
        PAGE.format("5 0 R 6 0 R 7 0 R"),
        stream("<< ", CONTENT),
        f"<< /FT /Sig /T (Certifier) /V 10 0 R {WIDGET} >>",
        text_field("", 9),
        f"<< /FT /Sig /T (Approver) {WIDGET} >>",
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
        appearance(""),
        signature(f"{SIGNED_AT}{references}"),
    ]


def certified(transform: str, page: str = PAGE, content: bytes = CONTENT) -> bytes:
    """Return form() on `page`, drawing `content`, certified of DocMDP `transform`.

    (12.8.2.2).
    """
    bodies = form(f" {docmdp(transform)}", " /Perms << /DocMDP 10 0 R >>")
    bodies[2] = page.format("5 0 R 6 0 R 7 0 R")
    bodies[3] = stream("<< ", content)
    return write(bodies)


def replaced(bodies: dict[int, str | bytes]) -> bytes:
    """Return form() with `bodies` for its objects by number, those past it added."""
    filled = {**dict(enumerate(form(), 1)), **bodies}
    return write([filled[at] for at in sorted(filled)])


# The signature reference that locks all fields (12.8.2.4).
LOCK = (
    "<< /Type /SigRef /TransformMethod /FieldMDP /TransformParams "
    "<< /Type /TransformParams /Action /All /V /1.2 >> >>"
)


def disguised() -> dict[str, bytes]:
    """Return form() by file, what tells that Name is not free to fill easily misread.

    After the empty name (7.3.5) `name-lock` has LOCK, `name-value` a V that is no text,
    `name-shown` an appearance that shows text. `chain-lock` and `chain-kids` have LOCK,
    and a widget that shows text, in an array two references away (7.3.10); so has
    `kids` a widget that is blank, as only its Name is free. `repeated` gives V twice
    (7.3.7). `uneven` shows text over a V of only a byte order mark (7.9.2.2), beside a
    field of a value and two kids of which one has no name. `inherited` has a V that is
    no text from the field above (12.7.4.1). `nested` shows text by a form XObject
    (8.10).
    """
    name, shown = text_field("", 9), appearance("Ada Lovelace")
    chain = {11: "12 0 R", 12: "[13 0 R]"}
    kids: dict[int, str | bytes] = {
        **chain,
        3: PAGE.format("5 0 R 13 0 R 7 0 R"),
        6: "<< /FT /Tx /T (Name) /DA (/Helv 12 Tf 0 g) /Kids 11 0 R >>",
        13: (
            "<< /Parent 6 0 R /Type /Annot /Subtype /Widget /Rect [20 150 180 170] "
            "/F 4 /P 3 0 R /AP << /N 9 0 R >> >>"
        ),
    }
    bodies: dict[str, dict[int, str | bytes]] = {
        "name-lock": {10: signature(f"{SIGNED_AT} / 0 /Reference [{LOCK}]")},
        "name-value": {6: name.replace(" /DA", " / 0 /V 1815 /DA")},
        "name-shown": {6: name.replace("/AP", "/ 0 /AP"), 9: shown},
        "chain-lock": {
            10: signature(f"{SIGNED_AT} /Reference 11 0 R"),
            **chain,
            13: LOCK,
        },
        "chain-kids": {**kids, 9: shown},
        "repeated": {6: name.replace(" /DA", " /V 1815 /V () /DA")},
        "uneven": {
            1: str(form()[0]).replace("6 0 R", "6 0 R 11 0 R"),
            6: name.replace(" /DA", " /V <FEFF> /DA"),
            9: shown,
            11: "<< /FT /Tx /T (Group) /V (abc) /Kids [12 0 R 13 0 R] >>",
            12: "<< /Parent 11 0 R /T (One) /DA (/Helv 12 Tf 0 g) >>",
            13: "<< /Parent 11 0 R /DA (/Helv 12 Tf 0 g) >>",
        },
        "inherited": {
            1: str(form()[0]).replace("6 0 R", "11 0 R"),
            6: name.replace("/T (Name)", "/T (Name) /TU (Name) /Parent 11 0 R"),
            11: "<< /T (Group) /FT /Tx /V 1815 /Kids [6 0 R] >>",
        },
        "nested": {
            9: stream(
                "<< /Type /XObject /Subtype /Form /BBox [0 0 160 20] "
                "/Resources << /XObject << /Fm 11 0 R >> >> ",
                b"/Tx BMC /Fm Do EMC",
            ),
            11: shown,
        },
        "kids": kids,
    }
    return {kind: replaced(its) for kind, its in bodies.items()}


def locked() -> bytes:
    """Return form() whose signature locks all fields (12.8.2.4).

    Its reference, object 13, is in object stream 11 (7.5.7).
    """
    out = bytearray(V20)
    bodies = [*form(" /Reference [13 0 R]"), packed([(13, LOCK)], " ", 9)]
    rows = b"".join(used(offset) for offset in objects(out, bodies))
    return ending(out, FREE + rows, member(11, 0))


def encrypted_page() -> bytes:
    """Return single() encrypted by AESV2 under the user password user (7.6)."""
    content = cbc(object_key(4), IV, CONTENT)
    return encrypted(
        4,
        AESV2,
        [
            f"<< /Type /Catalog /Pages 2 0 R {FORM} >>",
            TREE,
            PAGE.format("5 0 R"),
            stream("<< ", content),
            f"<< /FT /Sig /T {sealed(5, b'Signature')} /V 6 0 R {WIDGET} >>",
            signature(),
        ],
    )


# Later updates of certified(): fill Name, add a text annotation, replace the page's
# content stream.
FILL: dict[int, str | bytes] = {
    6: text_field("Ada Lovelace", 11),
    11: appearance("Ada Lovelace"),
}
ANNOTATE: dict[int, str | bytes] = {
    3: PAGE.format("5 0 R 6 0 R 7 0 R 11 0 R"),
    11: (
        "<< /Type /Annot /Subtype /Text /Rect [150 20 170 40] /Contents (Looks good) >>"
    ),
}
REDRAW: dict[int, str | bytes] = {4: stream("<< ", REPAINT)}


def signed(signing: Signing, subfilter: str = "adbe.pkcs7.detached") -> bytes:
    """Return single() signed by `signing`, with M."""
    return seal(single(signature(SIGNED_AT, subfilter=subfilter)), signing.cms)[0]


def token(pki: Pki, content: bytes) -> bytes:
    """Return an RFC 3161 TimeStampToken by the TSA over `content` (RFC 3161, 2.4.2)."""
    signing = Signing(
        pkcs1(pki.key, SHA256), pki.tsa, SHA256, [pki.tsa, pki.ca], ess=True
    )
    imprint = seq(SHA256.identifier(), octets(SHA256.digest(content)))
    when = tlv(GENERALIZED_TIME, b"20250301120000Z")
    info = seq(integer(1), oid(POLICY), imprint, integer(1), when)
    return signing.cms(info, kind=TST_INFO, attached=True)


def timestamp(pki: Pki) -> bytes:
    """Return a page whose field Timestamp is a document time-stamp (12.8.5)."""
    dictionary = signature(kind="DocTimeStamp", subfilter="ETSI.RFC3161")
    return seal(single(dictionary, "Timestamp"), lambda data: token(pki, data))[0]


def key_file(key: Rsa) -> bytes:
    """Return `key` as signatures/signer-key.bin holds it: n, then d, 256 bytes each."""
    return key.n.to_bytes(256) + key.d.to_bytes(256)


def x509(pki: Pki) -> bytes:
    """Return a page signed as adbe.x509.rsa_sha1, of a PKCS #1 signature (12.8.3.2)."""
    certs = f" /Cert [<{pki.signer.der.hex()}> <{pki.ca.der.hex()}>]{SIGNED_AT}"
    sign = pkcs1(pki.key, SHA1).sign
    dictionary = signature(certs, subfilter="adbe.x509.rsa_sha1")
    return seal(single(dictionary), lambda content: octets(sign(content)))[0]


def pkcs7_sha1(pki: Pki) -> bytes:
    """Return a page signed as adbe.pkcs7.sha1: SignedData of the SHA-1 (12.8.3.3.1)."""
    signing = Signing(pkcs1(pki.key, SHA1), pki.signer, SHA1, [pki.signer, pki.ca])
    dictionary = signature(SIGNED_AT, subfilter="adbe.pkcs7.sha1")
    return seal(
        single(dictionary),
        lambda content: signing.cms(SHA1.digest(content), attached=True),
    )[0]


# Issuers a crowded signer's certificate names, more than one path search checks (RFC
# 5280, 6.1), their moduli of 4096 bits and exponent of 256 (FIPS 186-4, B.3.1), and
# fields that share its signature dictionary.
CROWD = 33
CROWD_BITS = 4096
CROWD_EXPONENT = 2**256 - 1
CROWD_FIELDS = 8


def crowded(pki: Pki) -> bytes:
    """Return a page of fields sharing one signature dictionary, signed by a crowd.

    The signer's key is the RSA signer's, its certificate's signature junk, its issuer
    the name of CROWD self-issued CA certificates stored before it. Their moduli are
    junk of CROWD_BITS bits, over the signature's value, and their signatures junk.
    """
    issuer = tests("Crowded CA")
    cas = []
    for at in range(CROWD):
        label = f"crowded CA {at}"
        key = junk_key(label, CROWD_BITS, CROWD_EXPONENT)
        by = Authority(None, junk(label, CROWD_BITS))
        cas.append(certify(issuer, key, by, FOREVER, authority()))
    cert = certify(
        tests("Crowded Signer"),
        pki.key.public(),
        Authority(cas[0], junk("crowded signer", CROWD_BITS)),
        SIGNER_YEARS,
        [SIGNING],
    )
    signing = Signing(pkcs1(pki.key, SHA256), cert, SHA256, [*cas, cert])
    numbers: list[int] = [5, *range(7, 6 + CROWD_FIELDS)]
    kids = " ".join(f"{number} 0 R" for number in numbers)
    size = 1536 * CROWD
    fields = [
        f"<< /FT /Sig /T (Signature{at}) /V 6 0 R {WIDGET} >>"
        for at in range(1, CROWD_FIELDS + 1)
    ]
    form = f"/AcroForm << /Fields [{kids}] /SigFlags 3 >>"
    bodies: list[str | bytes] = [
        f"<< /Type /Catalog /Pages 2 0 R {form} >>",
        TREE,
        PAGE.format(kids),
        stream("<< ", CONTENT),
        fields[0],
        signature(SIGNED_AT, size=size),
        *fields[1:],
    ]
    return seal(write(bodies), signing.cms, size=size)[0]


def body(data: bytes, number: int) -> bytes:
    """Return the body of the last definition of object `number` in `data`."""
    head = f"\n{number} 0 obj\n".encode()
    start = data.rindex(head) + len(head)
    return data[start : data.index(b"\nendobj", start)]


def stripped(data: bytes, transform: str) -> bytes:
    """Return `data`, certified of DocMDP `transform`, then an update stripping it.

    The update repaints the page and writes the signature dictionary again without
    the DocMDP (12.8.2.2).
    """
    signed_body = body(data, 10)
    references = f" {docmdp(transform)}".encode()
    if references not in signed_body:
        message = "no DocMDP to strip"
        raise ValueError(message)
    return update(data, {10: signed_body.replace(references, b""), **REDRAW})


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    pki = build()
    chain = [pki.signer, pki.ca]
    rsa = Signing(pkcs1(pki.key, SHA256), pki.signer, SHA256, chain)
    first = Signing(pkcs1(pki.key, SHA256, plain=True), pki.signer, SHA256, chain[::-1])
    approval, cms = seal(single(signature(APPROVAL)), first.cms)
    wide = single(signature(" /Reason (Outside the signed bytes)" + SIGNED_AT))
    blank = seal(write(form()), rsa.cms)[0]
    fonts = "/Resources << /Font << /Helv 8 0 R >> >>"
    words = {
        3: PAGE.format("5 0 R 6 0 R 7 0 R").replace("/Resources << >>", fonts),
        4: stream("<< ", b"BT /Helv 12 Tf 20 100 Td (Two parties) Tj ET"),
    }
    worded = seal(replaced(words), rsa.cms)[0]
    later = {7: f"<< /FT /Sig /T (Approver) /V 11 0 R {WIDGET} >>"}
    approver = signature(" /Reason (Approved) /M (D:20250201120000Z)")
    out = {
        "signatures/root.der": pki.root.der,
        "signatures/other-root.der": pki.other.der,
        "signatures/approval.p7s": cms,
        "signatures/signer-chain.der": pki.signer.der + pki.ca.der,
        "signatures/signer-key.bin": key_file(pki.key),
        "signatures/token.tst": token(pki, b"signature"),
        "signatures/approval.pdf": approval,
        "signatures/byte-changed.pdf": approval.replace(b"180 180 l", b"180 181 l"),
        "signatures/wide-gap.pdf": seal(wide, rsa.cms, b"signed bytes)")[0],
        "signatures/approval-encrypted.pdf": seal(encrypted_page(), rsa.cms)[0],
        "signatures/approval-form.pdf": blank,
        "signatures/approval-form-locked.pdf": seal(locked(), rsa.cms)[0],
        # Name shows text without a value; has a value that is no text (12.7.5.3).
        "signatures/approval-form-shown.pdf": seal(
            replaced({9: appearance("Ada Lovelace")}), rsa.cms
        )[0],
        "signatures/approval-form-number.pdf": seal(
            replaced({6: text_field("", 9).replace(" /DA", " /V 1815 /DA")}), rsa.cms
        )[0],
        "signatures/approval-twice.pdf": seal(
            update(worded, {**later, 11: approver}), rsa.cms
        )[0],
        "signatures/approval-changed.pdf": update(approval, REDRAW),
        "signatures/issuer-not-ca.pdf": signed(
            Signing(rsa.signer, pki.orphan, SHA256, [pki.orphan, pki.not_ca])
        ),
        "signatures/timestamp.pdf": timestamp(pki),
        "signatures/subfilter-pkcs7-sha1.pdf": pkcs7_sha1(pki),
        "signatures/subfilter-x509-rsa-sha1.pdf": x509(pki),
        "signatures/digest-sha224.pdf": signed(
            Signing(pkcs1(pki.key, SHA224), pki.signer, SHA224, chain)
        ),
        "signatures/crowded-issuers.pdf": crowded(pki),
    }
    # An update whose trailer has no Prev, so the signed revision is out of reach.
    changed = update(approval, REDRAW)
    prev = changed.rindex(b" /Prev ")
    out["signatures/approval-unchained.pdf"] = (
        changed[:prev] + changed[changed.index(b" >>", prev) :]
    )
    out["signatures/key-rsa-4104.pdf"] = signed(
        Signing(
            junk("large signer", LARGE_BITS), pki.large, SHA256, [pki.large, pki.ca]
        )
    )
    ed, ed_cert = pki.ed
    out["signatures/ed25519-chain.der"] = ed_cert.der + pki.ca.der
    out["signatures/key-ed25519.pdf"] = signed(
        Signing(eddsa(ed), ed_cert, SHA512, [ed_cert, pki.ca])
    )
    p521, p521_cert = pki.p521
    out["signatures/curve-p521.pdf"] = signed(
        Signing(ecdsa(p521, SHA512), p521_cert, SHA512, [p521_cert, pki.ca])
    )
    for digest in (SHA1, SHA256, SHA384, SHA512):
        tag = digest.name
        out[f"signatures/rsa-pkcs1-{tag}.pdf"] = signed(
            Signing(pkcs1(pki.key, digest), pki.signer, digest, chain)
        )
        out[f"signatures/rsa-pss-{tag}.pdf"] = signed(
            Signing(pss(pki.key, digest), pki.signer, digest, chain)
        )
        for curve, (key, cert) in (("p256", pki.p256), ("p384", pki.p384)):
            signing = Signing(
                ecdsa(key, digest), cert, digest, [cert, pki.ca], ess=True
            )
            out[f"signatures/ecdsa-{curve}-{tag}.pdf"] = signed(
                signing, "ETSI.CAdES.detached"
            )
    by_p = {p: seal(certified(p), rsa.cms)[0] for p in ("/P 1 ", "", "/P 2 ", "/P 3 ")}
    out |= {
        "signatures/certification-p1.pdf": by_p["/P 1 "],
        "signatures/certification-p2.pdf": by_p[""],
        "signatures/certification-p3.pdf": by_p["/P 3 "],
        "signatures/p1-changed.pdf": update(by_p["/P 1 "], FILL),
        "signatures/p2-filled.pdf": update(by_p["/P 2 "], FILL),
        "signatures/p2-signed.pdf": seal(
            update(by_p["/P 2 "], {**later, 11: approver}), rsa.cms
        )[0],
        "signatures/p2-annotated.pdf": update(by_p["/P 2 "], ANNOTATE),
        "signatures/p3-annotated.pdf": update(by_p["/P 3 "], ANNOTATE),
        "signatures/p3-page-changed.pdf": update(by_p["/P 3 "], REDRAW),
        "signatures/p1-docmdp-stripped.pdf": stripped(by_p["/P 1 "], "/P 1 "),
        "signatures/p2-docmdp-stripped.pdf": stripped(by_p["/P 2 "], "/P 2 "),
    }
    out |= {
        f"signatures/approval-form-{kind}.pdf": seal(data, rsa.cms)[0]
        for kind, data in disguised().items()
    }
    # The signed page draws object 12, which does not exist until a later update.
    resources = "/Resources << /XObject << /X 12 0 R >> >>"
    page = PAGE.replace("/Resources << >>", resources)
    dangling = seal(certified("/P 2 ", page, CONTENT + b" /X Do"), rsa.cms)[0]
    drawn = stream("<< /Type /XObject /Subtype /Form /BBox [0 0 200 200] ", REPAINT)
    out["signatures/p2-dangling-filled.pdf"] = update(dangling, {12: drawn})
    return out
