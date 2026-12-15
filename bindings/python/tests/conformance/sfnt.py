"""Checks a font program's sfnt checksums (ISO/IEC 14496-22, 5.2)."""

from __future__ import annotations

# What a whole sfnt font adds to with head's checkSumAdjustment (ISO/IEC 14496-22).
SFNT_WHOLE = 0xB1B0AFBA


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
