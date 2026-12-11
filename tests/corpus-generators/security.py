"""Corpus files of the standard security handler (ISO 32000-2:2020, 7.6)."""

import hashlib
import pathlib

from pdf import BINARY, document
from xref import TREE

# The padding string (7.6.4.3.2, Algorithm 2 step a).
PAD = bytes.fromhex("28BF4E5E4E758A4164004E56FFFA01082E2E00B6D0683E802F0CA9FE6453697A")
ID = bytes(range(16))
# Table 22: bits 3 (print) and 4 (modify) granted, 7, 8 and 13 to 32 set, others not.
P = -3892
KEY = 16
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


def file_key() -> bytes:
    """Return the file encryption key of user password user (Algorithm 2)."""
    permissions = (P & 0xFFFF_FFFF).to_bytes(4, "little")
    digest = md5((b"user" + PAD)[:32] + owner_entry() + permissions + ID)
    for _ in range(50):
        digest = md5(digest[:KEY])
    return digest[:KEY]


def encrypted(revision: int, extra: str, bodies: list[str]) -> bytes:
    """Return a file of `bodies`, its Encrypt dictionary last, with `extra` (7.6.4).

    Revision 3 is version 2; 4 is 4.
    """
    user = rounds(file_key(), md5(PAD + ID)) + bytes(16)
    encrypt = (
        f"<< /Filter /Standard /V {revision // 2 * 2} /R {revision} "
        f"/Length 128 {extra} /P {P} /O <{owner_entry().hex()}> /U <{user.hex()}> >>"
    )
    identifier = f"<{ID.hex()}>"
    trailer = (
        f"<< /Size {{size}} /Root 1 0 R /Encrypt {len(bodies) + 1} 0 R "
        f"/ID [{identifier} {identifier}] >>"
    )
    header = b"%PDF-1.7\n" + BINARY
    return document([*bodies, encrypt], header=header, eol=b" \n", trailer=trailer)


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


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    none = "/StdCF << /CFM /None >>"
    return {
        "encryption/r3-rc4-128-signature.pdf": signature(),
        "encryption/r4-crypt-filter-none.pdf": crypt_filter(none),
        "encryption/r4-crypt-filter-no-cfm.pdf": crypt_filter("/StdCF << >>"),
        "encryption/r4-crypt-filter-missing.pdf": crypt_filter("/Other << >>"),
        "encryption/r6-aes-256-perms-mismatch.pdf": r6(b"/P -292", b"/P -260"),
        "encryption/r6-aes-256-user-short.pdf": short_user(),
    }
