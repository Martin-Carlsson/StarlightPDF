"""Corpus files of the standard security handler (ISO 32000-2:2020, 7.6)."""

import hashlib
import pathlib
import stringprep
import struct
import unicodedata
from collections.abc import Callable, Sequence
from itertools import pairwise

from pdf import BINARY, document, stream
from xref import TREE

# The padding string (7.6.4.3.2, Algorithm 2 step a).
PAD = bytes.fromhex("28BF4E5E4E758A4164004E56FFFA01082E2E00B6D0683E802F0CA9FE6453697A")
ID = bytes(range(16))
# Table 22: bits 3 (print) and 4 (modify) granted, 7, 8 and 13 to 32 set, others not.
P = -3892
KEY = 16
IV = bytes(range(32, 48))
AESV2 = "/CF << /StdCF << /CFM /AESV2 /Length 16 >> >> /StmF /StdCF /StrF /StdCF"
HERE = pathlib.Path(__file__).parent
R6 = HERE.parent / "corpus/encryption/r6-aes-256.pdf"


def rc4(key: bytes, data: bytes) -> bytes:
    """Return `data` with the RC4 keystream of `key` combined in."""
    state = list(range(256))
    j = 0
    for i in range(256):
        j = (j + state[i] + key[i % len(key)]) % 256
        state[i], state[j] = state[j], state[i]
    out = bytearray()
    i = j = 0
    for byte in data:
        i = (i + 1) % 256
        j = (j + state[i]) % 256
        state[i], state[j] = state[j], state[i]
        out.append(byte ^ state[(state[i] + state[j]) % 256])
    return bytes(out)


def sbox() -> list[int]:
    """Return the AES S-box: GF(2^8) inverses, affine mapped (FIPS 197, 5.1.1)."""
    out = []
    for value in range(256):
        inverse = next((i for i in range(1, 256) if gmul(value, i) == 1), 0)
        byte = inverse
        for shift in range(1, 5):
            byte ^= ((inverse << shift) | (inverse >> (8 - shift))) & 0xFF
        out.append(byte ^ 0x63)
    return out


def gmul(left: int, right: int) -> int:
    """Return `left` times `right` in GF(2^8) modulo x^8 + x^4 + x^3 + x + 1."""
    product = 0
    while right:
        if right & 1:
            product ^= left
        left = ((left << 1) ^ (0x11B if left & 0x80 else 0)) & 0x1FF
        right >>= 1
    return product


SBOX = sbox()


def tables() -> list[list[int]]:
    """Return a byte's column after SubBytes and MixColumns, per row (FIPS 197, 5.1)."""
    first = [gmul(b, 2) << 24 | b << 16 | b << 8 | gmul(b, 3) for b in SBOX]
    return [
        [(t >> 8 * r | t << 32 - 8 * r) & 0xFFFF_FFFF for t in first] for r in range(4)
    ]


TABLES = tables()


def schedule(key: bytes) -> list[list[int]]:
    """Return the round keys, four words each, of AES `key` (FIPS 197, 5.2)."""
    size = len(key) // 4
    words = [list(key[i : i + 4]) for i in range(0, len(key), 4)]
    rcon = 1
    for i in range(size, 4 * size + 28):
        word = list(words[i - 1])
        if i % size == 0:
            word = [SBOX[b] for b in word[1:] + word[:1]]
            word[0] ^= rcon
            rcon = gmul(rcon, 2)
        elif i % size == size - 4:
            # AES-256 only: AES-128 took this word above.
            word = [SBOX[b] for b in word]
        words.append([a ^ b for a, b in zip(words[i - size], word, strict=True)])
    numbers = [int.from_bytes(bytes(word), "big") for word in words]
    return [numbers[r : r + 4] for r in range(0, len(numbers), 4)]


def aes(keys: list[list[int]], block: int) -> int:
    """Return `block` encrypted with the round `keys` (FIPS 197, 5.1)."""
    a, b, c, d = (block >> 96 - 32 * i & 0xFFFF_FFFF ^ keys[0][i] for i in range(4))
    t, u, v, w = TABLES
    for k in keys[1:-1]:
        a, b, c, d = (
            k[0] ^ t[a >> 24] ^ u[b >> 16 & 0xFF] ^ v[c >> 8 & 0xFF] ^ w[d & 0xFF],
            k[1] ^ t[b >> 24] ^ u[c >> 16 & 0xFF] ^ v[d >> 8 & 0xFF] ^ w[a & 0xFF],
            k[2] ^ t[c >> 24] ^ u[d >> 16 & 0xFF] ^ v[a >> 8 & 0xFF] ^ w[b & 0xFF],
            k[3] ^ t[d >> 24] ^ u[a >> 16 & 0xFF] ^ v[b >> 8 & 0xFF] ^ w[c & 0xFF],
        )
    state, out = (a, b, c, d), 0
    for i, key in enumerate(keys[-1]):
        rows = (state[(i + r) % 4] >> 24 - 8 * r & 0xFF for r in range(4))
        out = out << 32 | int.from_bytes(bytes(SBOX[b] for b in rows), "big") ^ key
    return out


def chain(key: bytes, iv: bytes, data: bytes) -> bytes:
    """Return `data`, whole blocks, AES-CBC encrypted (NIST SP 800-38A, 6.2)."""
    keys, out, previous = schedule(key), bytearray(), int.from_bytes(iv, "big")
    for at in range(0, len(data), 16):
        previous = aes(keys, int.from_bytes(data[at : at + 16], "big") ^ previous)
        out += previous.to_bytes(16, "big")
    return bytes(out)


def cbc(key: bytes, iv: bytes, data: bytes) -> bytes:
    """Return `data` padded (RFC 8018, 6.1.1) and AES-CBC encrypted, `iv` first."""
    pad = 16 - len(data) % 16
    return iv + chain(key, iv, data + bytes([pad]) * pad)


def md5(data: bytes) -> bytes:
    """Return the MD5 digest of `data` (RFC 1321)."""
    return hashlib.md5(data, usedforsecurity=False).digest()


def rounds(key: bytes, data: bytes) -> bytes:
    """Return `data` through RC4 with `key`, each byte combined with 0 to 19 in turn."""
    for step in range(20):
        data = rc4(bytes(byte ^ step for byte in key), data)
    return data


def owner_entry() -> bytes:
    """Return O for owner password owner, user user (7.6.4.4, Algorithm 3)."""
    digest = md5((b"owner" + PAD)[:32])
    for _ in range(50):
        digest = md5(digest)
    return rounds(digest[:KEY], (b"user" + PAD)[:32])


def file_key(identifier: bytes = ID) -> bytes:
    """Return the file encryption key of user password user (Algorithm 2)."""
    permissions = (P & 0xFFFF_FFFF).to_bytes(4, "little")
    digest = md5((b"user" + PAD)[:32] + owner_entry() + permissions + identifier)
    for _ in range(50):
        digest = md5(digest[:KEY])
    return digest[:KEY]


def encrypted(
    revision: int,
    extra: str,
    bodies: Sequence[str | bytes],
    identifier: bytes | None = ID,
) -> bytes:
    """Return a file of `bodies`, its Encrypt dictionary last, with `extra` (7.6.4).

    Revision 3 is version 2; 4 is 4. Without `identifier` the key takes an empty one.
    """
    first = identifier or b""
    user = rounds(file_key(first), md5(PAD + first)) + bytes(16)
    encrypt = (
        f"<< /Filter /Standard /V {revision // 2 * 2} /R {revision} "
        f"/Length 128 {extra} /P {P} /O <{owner_entry().hex()}> /U <{user.hex()}> >>"
    )
    pair = "" if identifier is None else f" /ID [<{first.hex()}> <{first.hex()}>]"
    trailer = f"<< /Size {{size}} /Root 1 0 R /Encrypt {len(bodies) + 1} 0 R{pair} >>"
    header = b"%PDF-1.7\n" + BINARY
    return document([*bodies, encrypt], header=header, eol=b" \n", trailer=trailer)


def object_key(number: int, identifier: bytes = ID, *, aes: bool = True) -> bytes:
    """Return the key of object `number`, AESV2's or RC4's (7.6.3.3, Algorithm 1)."""
    salt = b"sAlT" if aes else b""
    return md5(file_key(identifier) + number.to_bytes(3, "little") + b"\0\0" + salt)


def sealed(number: int, text: bytes, identifier: bytes = ID) -> str:
    """Return `text` of object `number` AESV2-encrypted, a hexadecimal string."""
    return f"<{cbc(object_key(number, identifier), IV, text).hex()}>"


def hexed(number: int, text: bytes) -> str:
    """Return `text` of object `number` RC4-encrypted, a hexadecimal string."""
    key = md5(file_key() + number.to_bytes(3, "little") + b"\0\0")
    return f"<{rc4(key, text).hex()}>"


def signature() -> bytes:
    """Return a file whose signature dictionaries' Contents alone are plain (7.6.2)."""
    contents = "<3082000a06092a864886f70d010702>"
    sig = "/ByteRange [0 10 20 30] /Contents " + contents
    nested = "/ByteRange [0 1 2 3] /Contents " + contents
    bodies = [
        "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [6 0 R] >> >>",
        TREE[1],
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Annots [5 0 R] >>",
        f"<< /Type /Sig {sig} /Reason {hexed(4, b'Approved')} >>",
        f"<< /Type /Annot /Subtype /Text /Contents {hexed(5, b'Note')} >>",
        f"<< /FT /Sig /T {hexed(6, b'Sig1')} /V << {nested} /M {hexed(6, b'D')} >> >>",
    ]
    return encrypted(3, "", bodies)


def aes_long() -> bytes:
    """Return an AESV2 file of content decrypting to 8,192 bytes, a block of padding.

    Its cipher is checked against FIPS 197, C.1 first (7.6.3.1).
    """
    plain = bytes.fromhex("00112233445566778899aabbccddeeff")
    expected = bytes.fromhex("69c4e0d86a7b0430d8cdb78070b4c55a")
    if chain(bytes(range(16)), bytes(16), plain) != expected:
        raise ValueError(expected)
    key = md5(file_key() + (4).to_bytes(3, "little") + b"\0\0" + b"sAlT")
    content = b"".join(f"{i % 1000:03d} 0 m S\n".encode() for i in range(1024))
    data = cbc(key, bytes(range(32, 48)), content[:8192])
    stream = f"<< /Length {len(data)} >>\nstream\n".encode() + data + b"\nendstream"
    bodies: list[str | bytes] = [
        TREE[0],
        TREE[1],
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R >>",
    ]
    filters = "/CF << /StdCF << /CFM /AESV2 /Length 16 >> >> /StmF /StdCF /StrF /StdCF"
    return encrypted(4, filters, [*bodies, stream])


def rc4_long() -> bytes:
    """Return a revision 3 RC4 file of content 8,192 bytes long (7.6.3.1)."""
    content = b"".join(f"{i % 1000:03d} 0 m S\n".encode() for i in range(1024))
    bodies: list[str | bytes] = [
        TREE[0],
        TREE[1],
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R >>",
        stream("<< ", rc4(object_key(4, aes=False), content[:8192])),
    ]
    return encrypted(3, "", bodies)


def chained() -> bytes:
    """Return an AESV2 file whose content Identity leaves plain before ASCIIHex (7.6.6).

    It shows "Not encrypted" eight times, then "Named filter", which a crypt filter
    the content names, RC4, encrypts.
    """
    content = b"BT /F1 24 Tf 72 700 Td (Not encrypted) Tj ET\n" * 8
    filters = (
        "<< /Filter [/Crypt /ASCIIHexDecode] /DecodeParms "
        "[<< /Type /CryptFilterDecodeParms /Name /Identity >> null] "
    )
    named = b"BT /F1 24 Tf 72 670 Td (Named filter) Tj ET"
    bodies: list[str | bytes] = [
        TREE[0],
        TREE[1],
        (
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] "
            "/Contents [4 0 R 5 0 R] >>"
        ),
        stream(filters, content.hex().encode() + b">"),
        stream(
            "<< /Filter /Crypt /DecodeParms << /Name /RC4CF >> ",
            rc4(object_key(5, aes=False), named),
        ),
    ]
    encrypt = (
        "/CF << /StdCF << /CFM /AESV2 /Length 16 >> "
        "/RC4CF << /CFM /V2 /Length 16 >> >> /StmF /StdCF /StrF /StdCF"
    )
    return encrypted(4, encrypt, bodies)


def referenced() -> bytes:
    """Return an AESV2 file whose Encrypt dictionary gives CF and StmF by reference.

    CF's two crypt filters are one object. StmF, taken as absent, leaves the
    content, "Plain", unencrypted; StrF encrypts the Title "Secret title" (7.6.6).
    """
    bodies: list[str | bytes] = [
        TREE[0],
        TREE[1],
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R >>",
        stream("<< ", b"BT /F1 24 Tf 72 700 Td (Plain) Tj ET"),
        f"<< /Title {sealed(5, b'Secret title')} >>",
        "<< /StdCF 7 0 R /Other 7 0 R >>",
        "<< /CFM /AESV2 /Length 16 >>",
        "/StdCF",
    ]
    out = encrypted(4, "/CF 6 0 R /StmF 8 0 R /StrF /StdCF", bodies)
    return out.replace(b"/Root 1 0 R", b"/Root 1 0 R /Info 5 0 R", 1)


def crypt_filter(filters: str) -> bytes:
    """Return a file whose StmF and StrF name StdCF of `filters` (7.6.6)."""
    bodies = [*TREE, "<< /Title (Plain title) >>"]
    out = encrypted(4, f"/CF << {filters} >> /StmF /StdCF /StrF /StdCF", bodies)
    return out.replace(b"/Root 1 0 R", b"/Root 1 0 R /Info 4 0 R", 1)


def r6(old: bytes, new: bytes) -> bytes:
    """Return r6-aes-256.pdf with `old` replaced by `new`, as long."""
    data = R6.read_bytes()
    if len(old) != len(new) or data.count(old) != 1:
        raise ValueError(old)
    return data.replace(old, new)


def short_user() -> bytes:
    """Return r6-aes-256.pdf with its U cut to 40 bytes (7.6.4.4, Table 21)."""
    data = R6.read_bytes()
    start = data.index(b"/U <") + 4
    old = data[start : data.index(b">", start)]
    return r6(old, old[:80].ljust(len(old)))


PROHIBITED = (
    stringprep.in_table_c12,
    stringprep.in_table_c21_c22,
    stringprep.in_table_c3,
    stringprep.in_table_c4,
    stringprep.in_table_c5,
    stringprep.in_table_c6,
    stringprep.in_table_c7,
    stringprep.in_table_c8,
    stringprep.in_table_c9,
)


def saslprep(text: str) -> bytes:
    """Return `text` prepared (RFC 4013, 2; RFC 3454, 6), UTF-8, cut to 127 bytes.

    Unassigned code points are kept, as in a query (RFC 3454, 7).
    """
    mapped = "".join(
        " " if stringprep.in_table_c12(c) else "" if stringprep.in_table_b1(c) else c
        for c in text
    )
    out = unicodedata.ucd_3_2_0.normalize("NFKC", mapped)
    if any(table(c) for c in out for table in PROHIBITED):
        raise ValueError(text)
    if any(map(stringprep.in_table_d1, out)) and (
        any(map(stringprep.in_table_d2, out))
        or not stringprep.in_table_d1(out[0])
        or not stringprep.in_table_d1(out[-1])
    ):
        raise ValueError(text)
    return out.encode()[:127]


MIN_ROUNDS = 64


def hash_2b(password: bytes, salt: bytes, user: bytes) -> bytes:
    """Return the hash of `password` (7.6.4.3.4, Algorithm 2.B)."""
    digest = hashlib.sha256(password + salt + user).digest()
    done = 0
    while True:
        out = chain(digest[:16], digest[16:32], (password + digest + user) * 64)
        algorithm = ("sha256", "sha384", "sha512")[int.from_bytes(out[:16], "big") % 3]
        digest = hashlib.new(algorithm, out).digest()
        done += 1
        if done >= MIN_ROUNDS and out[-1] <= done - 32:
            return digest[:32]


def hash_5(password: bytes, salt: bytes, user: bytes) -> bytes:
    """Return the revision 5 hash of `password`: SHA-256 once (Algorithm 2.B a)."""
    return hashlib.sha256(password + salt + user).digest()


def aes_256(
    user: str,
    owner: str = "owner",
    prepare: Callable[[str], bytes] = saslprep,
    revision: int = 6,
    *,
    identified: bool = True,
) -> bytes:
    """Return a revision 5 or 6 file of passwords `user` and `owner` (Algorithm 8-10).

    Its Info dictionary's Title is "Secret title"; its trailer has an ID when
    `identified`. Its cipher is checked against FIPS 197, C.3 first.
    """
    plain = bytes.fromhex("00112233445566778899aabbccddeeff")
    expected = bytes.fromhex("8ea2b7ca516745bfeafc49904b496089")
    if chain(bytes(range(32)), bytes(16), plain) != expected:
        raise ValueError(expected)
    key = hashlib.sha256(b"file key").digest()
    user_salts, owner_salts = bytes(range(16)), bytes(range(16, 32))
    hashed = {5: hash_5, 6: hash_2b}[revision]
    prepared = prepare(user)
    u = hashed(prepared, user_salts[:8], b"") + user_salts
    ue = chain(hashed(prepared, user_salts[8:], b""), bytes(16), key)
    prepared = prepare(owner)
    o = hashed(prepared, owner_salts[:8], u) + owner_salts
    oe = chain(hashed(prepared, owner_salts[8:], u), bytes(16), key)
    permissions = (P & 0xFFFF_FFFF).to_bytes(4, "little") + b"\xff\xff\xff\xffTadbperm"
    perms = chain(key, bytes(16), permissions)
    title = cbc(key, bytes(range(32, 48)), b"Secret title")
    filters = "/CF << /StdCF << /CFM /AESV3 /AuthEvent /DocOpen /Length 32 >> >>"
    encrypt = (
        f"<< /Filter /Standard /V 5 /R {revision} /Length 256 {filters} "
        "/StmF /StdCF /StrF /StdCF "
        f"/O <{o.hex()}> /U <{u.hex()}> /OE <{oe.hex()}> /UE <{ue.hex()}> /P {P} "
        f"/Perms <{perms.hex()}> >>"
    )
    pair = f" /ID [<{ID.hex()}> <{ID.hex()}>]" if identified else ""
    trailer = f"<< /Size {{size}} /Root 1 0 R /Info 4 0 R /Encrypt 5 0 R{pair} >>"
    bodies = [*TREE, f"<< /Title <{title.hex()}> >>", encrypt]
    return document(bodies, header=b"%PDF-2.0\n" + BINARY, eol=b" \n", trailer=trailer)


def unidentified() -> bytes:
    """Return an AESV2 file without ID, its Title "Secret title" (7.6.4.3.2, 14.4)."""
    bodies = [*TREE, f"<< /Title {sealed(4, b'Secret title', b'')} >>"]
    out = encrypted(4, AESV2, bodies, None)
    return out.replace(b"/Root 1 0 R", b"/Root 1 0 R /Info 4 0 R", 1)


def attached() -> bytes:
    """Return an AESV2 file whose named embedded file an RC4 EFF encrypts (7.6.6).

    The file, under the catalog's Names (7.11.4), holds "Attached file".
    """
    name = b"attached.txt"
    bodies: list[str | bytes] = [
        "<< /Type /Catalog /Pages 2 0 R /Names << /EmbeddedFiles 4 0 R >> >>",
        *TREE[1:],
        f"<< /Names [{sealed(4, name)} 5 0 R] >>",
        (
            f"<< /Type /Filespec /F {sealed(5, name)} /UF {sealed(5, name)} "
            "/EF << /F 6 0 R >> >>"
        ),
        stream(
            "<< /Type /EmbeddedFile ",
            rc4(object_key(6, aes=False), b"Attached file"),
        ),
    ]
    filters = (
        "/CF << /StdCF << /CFM /AESV2 /Length 16 >> "
        "/EmbCF << /CFM /V2 /Length 16 >> >> /StmF /StdCF /StrF /StdCF /EFF /EmbCF"
    )
    return encrypted(4, filters, bodies)


def glyph(points: Sequence[tuple[int, int]]) -> bytes:
    """Return a glyph of one contour through on-curve `points`, padded to 4 bytes."""
    xs, ys = [x for x, _ in points], [y for _, y in points]
    deltas = [b - a for a, b in (*pairwise([0, *xs]), *pairwise([0, *ys]))]
    count = len(points)
    out = struct.pack(">5h2H", 1, min(xs), min(ys), max(xs), max(ys), count - 1, 0)
    out += bytes([1] * count) + struct.pack(f">{2 * count}h", *deltas)
    return out + bytes(-len(out) % 4)


def truetype() -> bytes:
    """Return a TrueType program whose A is a square and B a triangle (glyphs 1, 2)."""
    shapes = [
        b"",
        glyph([(100, 0), (100, 800), (900, 800), (900, 0)]),
        glyph([(100, 0), (500, 800), (900, 0)]),
    ]
    starts = [sum(len(shape) for shape in shapes[:i]) for i in range(len(shapes) + 1)]
    tables = {
        b"cmap": struct.pack(
            ">4HI7H2HH2H2h2H",
            *(0, 1, 3, 1, 12, 4, 32, 0, 4, 4, 1, 0),
            *(0x42, 0xFFFF, 0, 0x41, 0xFFFF, 1 - 0x41, 1, 0, 0),
        ),
        b"glyf": b"".join(shapes),
        b"head": struct.pack(
            ">4I2H16x4h2H3h",
            *(0x10000, 0x10000, 0, 0x5F0F3CF5, 3, 1000),
            *(100, 0, 900, 800, 0, 8, 2, 1, 0),
        ),
        b"hhea": struct.pack(
            ">I3hH3h3h8xhH", 0x10000, 800, 0, 0, 1000, 0, 100, 900, 1, 0, 0, 0, 3
        ),
        b"hmtx": struct.pack(">6H", 1000, 0, 1000, 100, 1000, 100),
        b"loca": struct.pack(">4I", *starts),
        b"maxp": struct.pack(">I14H", 0x10000, 3, 4, 1, 0, 0, 2, *[0] * 8),
        b"post": struct.pack(">2I2h5I", 0x30000, 0, 0, 0, 0, 0, 0, 0, 0),
    }
    out = struct.pack(">I4H", 0x10000, len(tables), 128, 3, 0)
    body = b""
    for tag, data in sorted(tables.items()):
        padded = data + bytes(-len(data) % 4)
        total = sum(int.from_bytes(padded[i : i + 4]) for i in range(0, len(padded), 4))
        at = 12 + 16 * len(tables) + len(body)
        out += tag + struct.pack(">3I", total & 0xFFFF_FFFF, at, len(data))
        body += padded
    return out + body


def edited() -> bytes:
    """Return an AESV2 page to edit (8.9.5, 9.9, 12.5.6.23).

    It draws a 64 by 64 RGB image over 72 by 72 points, SECRET and Public in
    Helvetica, A of an embedded TrueType font that also has a B, and two equal forms.
    """
    pixels = bytes(v for y in range(64) for x in range(64) for v in (4 * x, 4 * y, 128))
    page = (
        b"q 72 0 0 72 72 500 cm /Im0 Do Q "
        b"BT /F1 24 Tf 72 700 Td (SECRET) Tj ET BT /F1 24 Tf 72 300 Td (Public) Tj ET "
        b"BT /F2 24 Tf 72 200 Td (A) Tj ET /Fm0 Do /Fm1 Do"
    )
    form = b"0 0 10 10 re f"
    font = truetype()
    resources = (
        "/Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> "
        "/F2 5 0 R >> /XObject << /Im0 8 0 R /Fm0 9 0 R /Fm1 10 0 R >>"
    )
    bodies: list[str | bytes] = [
        TREE[0],
        TREE[1],
        (
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R "
            f"/Resources << {resources} >> >>"
        ),
        stream("<< ", cbc(object_key(4), IV, page)),
        (
            "<< /Type /Font /Subtype /TrueType /BaseFont /SLSquare /FirstChar 65 "
            "/LastChar 66 /Widths [1000 1000] /FontDescriptor 6 0 R >>"
        ),
        (
            "<< /Type /FontDescriptor /FontName /SLSquare /Flags 32 /FontBBox [0 0 "
            "1000 800] /ItalicAngle 0 /Ascent 800 /Descent 0 /CapHeight 800 /StemV 80 "
            "/FontFile2 7 0 R >>"
        ),
        stream(f"<< /Length1 {len(font)} ", cbc(object_key(7), IV, font)),
        stream(
            "<< /Type /XObject /Subtype /Image /Width 64 /Height 64 "
            "/ColorSpace /DeviceRGB /BitsPerComponent 8 ",
            cbc(object_key(8), IV, pixels),
        ),
        *(
            stream(
                "<< /Type /XObject /Subtype /Form /BBox [0 0 10 10] ",
                cbc(object_key(number), IV, form),
            )
            for number in (9, 10)
        ),
    ]
    return encrypted(4, AESV2, bodies)


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    none = "/StdCF << /CFM /None >>"
    return {
        "encryption/r3-rc4-128-signature.pdf": signature(),
        "encryption/r4-aes-128-long.pdf": aes_long(),
        "encryption/r3-rc4-128-long.pdf": rc4_long(),
        "encryption/r4-aes-128-crypt-filter-chained.pdf": chained(),
        "encryption/r4-aes-128-referenced-entries.pdf": referenced(),
        "encryption/r4-aes-128-no-id.pdf": unidentified(),
        "encryption/r4-aes-128-embedded-file-named.pdf": attached(),
        "encryption/r4-aes-128-image-font.pdf": edited(),
        "encryption/r6-aes-256-no-id.pdf": aes_256("user", identified=False),
        "encryption/r4-crypt-filter-none.pdf": crypt_filter(none),
        "encryption/r4-crypt-filter-no-cfm.pdf": crypt_filter("/StdCF << >>"),
        "encryption/r4-crypt-filter-missing.pdf": crypt_filter("/Other << >>"),
        "encryption/r6-aes-256-perms-mismatch.pdf": r6(b"/P -292", b"/P -260"),
        "encryption/r6-aes-256-user-short.pdf": short_user(),
        # RFC 4013, 2.1: U+00A0 is mapped to a space and U+00AD to nothing.
        "encryption/r6-no-break-space-password.pdf": aes_256("pass\u00a0word"),
        "encryption/r6-soft-hyphen-password.pdf": aes_256("pass\u00adword"),
        # RFC 4013, 2.2: NFKC composes e and U+0301 and maps U+2168 to IX.
        "encryption/r6-decomposed-password.pdf": aes_256("cafe\u0301", "\u2168"),
        # Writers that skip RFC 4013; U+1F600 is unassigned in Unicode 3.2 (RFC 3454).
        "encryption/r6-unassigned-password.pdf": aes_256(
            "smile\U0001f600", prepare=str.encode
        ),
        "encryption/r6-decomposed-raw-password.pdf": aes_256(
            "cafe\u0301", prepare=str.encode
        ),
        # A query keeps U+1F600, unassigned in Unicode 3.2 (RFC 3454, 7), maps U+00A0.
        "encryption/r6-unassigned-mapped-password.pdf": aes_256(
            "pass\u00a0word\U0001f600"
        ),
        "encryption/r5-unassigned-mapped-password.pdf": aes_256(
            "pass\u00a0word\U0001f600", "\u2168", revision=5
        ),
        # A writer that skips RFC 4013, which prohibits U+2FF0 (RFC 3454, C.7).
        "encryption/r6-prohibited-password.pdf": aes_256(
            "a\u2ff0b", prepare=str.encode
        ),
        "encryption/r6-prohibited-unassigned-password.pdf": aes_256(
            "a\u2ff0b\U0001f600", prepare=str.encode
        ),
    }
