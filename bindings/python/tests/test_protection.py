"""Protecting a saved file with passwords, checked without the library.

Clauses are ISO 32000-2:2020's.
"""

import re
import sys
import unittest
from typing import TYPE_CHECKING

import starlightpdf
from conformance import ROOT, Obj, entry, parse_object, string_bytes, text, tokens

sys.path.append(str(ROOT / "tests" / "corpus-generators"))

from security import derived, hash_2b, owner_key, rounds, unchain, user_entry

if TYPE_CHECKING:
    from starlightpdf import _Cipher, _Permission

ONE_PAGE = ROOT / "tests" / "corpus" / "page-count" / "one-page.pdf"
CIPHERS: tuple["_Cipher", ...] = ("Rc4", "Aes128", "Aes256")
RESTRICTIONS: list["_Permission"] = ["Copy", "Edit"]
# Table 22: all bits set but 1 and 2, reserved, 4 (edit) and 5 (copy).
P = 0xFFFF_FFFF ^ 0b11011
MIN_IDENTIFIER = 16  # Bytes (Table 15).


def protected(
    cipher: "_Cipher",
    user: str = "",
    owner: str = "",
    source: bytes | None = None,
) -> bytes:
    """Return `source`, else one-page.pdf, saved with `RESTRICTIONS` and passwords."""
    document = starlightpdf.Document.open(
        starlightpdf.Source.from_bytes(bytes=source or ONE_PAGE.read_bytes())
    )
    sink = starlightpdf.Sink.in_memory()
    document.save(
        sink,
        cipher=cipher,
        owner_password=owner,
        restrictions=RESTRICTIONS,
        user_password=user,
    )
    return sink.take_bytes()


def trailer(saved: bytes) -> Obj:
    """Return the trailer or cross-reference stream dictionary (7.5.5, 7.5.8.2)."""
    start = int(saved[saved.rindex(b"startxref") :].split()[1])
    syntax = saved[saved.index(b"<<", start) :].decode("latin-1")
    return parse_object(tokens(syntax), 0)[0]


def identifiers(found: Obj) -> list[bytes]:
    """Return the strings of `ID` in the trailer `found` (14.4)."""
    pair = entry(found, "ID")
    return [string_bytes(text(item)) for item in pair] if isinstance(pair, list) else []


class Encrypt:
    """The Encrypt dictionary of a saved file (7.6.2)."""

    def __init__(self, saved: bytes) -> None:
        """Read it, a direct object, and the file identifier."""
        found = trailer(saved)
        self.first = identifiers(found)[0]
        self.entries = entry(found, "Encrypt")

    def value(self, *path: str) -> str:
        """Return the name or number at `path`."""
        found = self.entries
        for key in path:
            found = None if found is None else entry(found, key)
        return text(found)

    def string(self, key: str) -> bytes:
        """Return the bytes of string `key`."""
        return string_bytes(self.value(key))

    def p(self) -> int:
        """Return P as 32 bits (7.6.4.2)."""
        return int(self.value("P")) & 0xFFFF_FFFF

    def user_key(self, password: bytes) -> bytes | None:
        """Return the file key if `password` is the user password.

        Algorithm 6 up to revision 4 (7.6.4.4.5), then 11 (7.6.4.4.10) and 2.A
        (7.6.4.3.3).
        """
        u = self.string("U")
        if self.value("R") == "6":
            if hash_2b(password, u[32:40], b"") != u[:32]:
                return None
            wrapping = hash_2b(password, u[40:48], b"")
            return unchain(wrapping, bytes(16), self.string("UE"))
        key = derived(password, self.string("O"), self.p(), self.first)
        return key if user_entry(key, self.first) == u[:16] else None

    def owner_key(self, password: bytes) -> bytes | None:
        """Return the file key if `password` is the owner password.

        Algorithm 7 up to revision 4 (7.6.4.4.6), then 12 (7.6.4.4.11) and 2.A
        (7.6.4.3.3).
        """
        o, u = self.string("O"), self.string("U")
        if self.value("R") == "6":
            if hash_2b(password, o[32:40], u) != o[:32]:
                return None
            wrapping = hash_2b(password, o[40:48], u)
            return unchain(wrapping, bytes(16), self.string("OE"))
        return self.user_key(rounds(owner_key(password), o))

    def permissions(self, key: bytes) -> bytes:
        """Return Perms decrypted with file `key`, its random end cut (7.6.4.4.12)."""
        return unchain(key, bytes(16), self.string("Perms"))[:12]


class Protection(unittest.TestCase):
    """Protecting a saved file."""

    def test_the_encrypt_dictionary_names_the_cipher(self) -> None:
        """V, R, Length and the crypt filters name the cipher (Tables 20, 21, 25)."""
        rc4 = Encrypt(protected("Rc4", "user"))
        found = [rc4.value(key) for key in ("V", "R", "Length")]
        expected = ["2", "3", "128"]
        self.assertEqual(found, expected)
        cases: list[tuple[_Cipher, list[str]]] = [
            ("Aes128", ["4", "4", "AESV2", "AESV2"]),
            ("Aes256", ["5", "6", "AESV3", "AESV3"]),
        ]
        for cipher, expected in cases:
            with self.subTest(cipher=cipher):
                encrypt = Encrypt(protected(cipher, "user"))
                found = [encrypt.value("V"), encrypt.value("R")]
                found += [
                    encrypt.value("CF", encrypt.value(use), "CFM")
                    for use in ("StmF", "StrF")
                ]
                self.assertEqual(found, expected)

    def test_perms_decrypts_to_p(self) -> None:
        """Perms holds P, 32 set bits, T and adb (7.6.4.4.9, Algorithm 10)."""
        # FIPS 197, C.3 checks the cipher.
        block = bytes.fromhex("8ea2b7ca516745bfeafc49904b496089")
        plain = bytes.fromhex("00112233445566778899aabbccddeeff")
        self.assertEqual(unchain(bytes(range(32)), bytes(16), block), plain)
        encrypt = Encrypt(protected("Aes256", "user", "owner"))
        self.assertEqual(encrypt.p(), P)
        key = encrypt.user_key(b"user")
        if key is None:
            self.fail("the user password does not validate")
        expected = P.to_bytes(4, "little") + b"\xff\xff\xff\xffTadb"
        self.assertEqual(encrypt.permissions(key), expected)

    def test_entries_validate_against_the_passwords(self) -> None:
        """Each password alone validates, and both give one file key (7.6.4.4)."""
        for cipher in CIPHERS:
            with self.subTest(cipher=cipher):
                encrypt = Encrypt(protected(cipher, "user", "owner"))
                key = encrypt.user_key(b"user")
                self.assertIsNotNone(key)
                self.assertEqual(encrypt.owner_key(b"owner"), key)
                for wrong in (b"wrong", b"owner"):
                    self.assertIsNone(encrypt.user_key(wrong))
                for wrong in (b"wrong", b"user"):
                    self.assertIsNone(encrypt.owner_key(wrong))
                if key is not None and cipher == "Aes256":
                    expected = encrypt.p().to_bytes(4, "little")
                    self.assertEqual(encrypt.permissions(key)[:4], expected)

    def test_a_user_password_alone_is_the_owner_password_too(self) -> None:
        """O takes the user password for want of another (Algorithms 3 step a, 9)."""
        for cipher in CIPHERS:
            with self.subTest(cipher=cipher):
                encrypt = Encrypt(protected(cipher, "user"))
                key = encrypt.user_key(b"user")
                self.assertIsNotNone(key)
                self.assertEqual(encrypt.owner_key(b"user"), key)
                self.assertIsNone(encrypt.owner_key(b""))

    def test_a_protected_file_has_an_identifier_and_a_version(self) -> None:
        """A PDF 1.3 file without ID gets one (14.4) and its cipher's version (7.6)."""
        source = ONE_PAGE.read_bytes().replace(b"%PDF-2.0", b"%PDF-1.3", 1)
        self.assertIsNone(entry(trailer(source), "ID"))
        expected = [True, True]
        cases: list[tuple[_Cipher, tuple[int, int]]] = [
            ("Rc4", (1, 4)),
            ("Aes128", (1, 6)),
            ("Aes256", (2, 0)),
        ]
        for cipher, least in cases:
            with self.subTest(cipher=cipher):
                saved = protected(cipher, "user", source=source)
                pair = identifiers(trailer(saved))
                long = [len(item) >= MIN_IDENTIFIER for item in pair]
                self.assertEqual(long, expected)
                header = re.match(rb"%PDF-(\d)\.(\d)", saved)
                if header is None:
                    self.fail("no header")
                version = int(header[1]), int(header[2])
                self.assertGreaterEqual(version, least)
