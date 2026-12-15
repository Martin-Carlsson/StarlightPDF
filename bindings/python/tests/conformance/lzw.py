"""Reads the LZW streams a save writes, sharing no code with the library.

Only `EarlyChange` 1 (ISO 32000-2:2020, 7.4.4.2), which the writer makes.
"""

from __future__ import annotations

from conformance.decode import require

CLEAR, EOD, FIRST = 256, 257, 258  # LZW's codes (ISO 32000-2:2020, 7.4.4.2).
NARROWEST, WIDEST, TABLE = 9, 12, 4096


def unlzw(data: bytes) -> bytes:
    """Decode `LZWDecode` data of `EarlyChange` 1 (ISO 32000-2:2020, 7.4.4.2).

    Codes are 9 to 12 bits; 256 clears the table and 257 ends the data.
    """
    bits = int.from_bytes(data, "big")
    left = 8 * len(data)
    table: list[bytes] = []
    before: bytes | None = None
    out = bytearray()
    code = CLEAR
    while code != EOD:
        # One code early, as the decoder makes each entry a code after the encoder.
        width = min(WIDEST, max(NARROWEST, (FIRST + len(table) + 1).bit_length()))
        require(left >= width, "LZW data without EOD")
        left -= width
        code = (bits >> left) & ((1 << width) - 1)
        if code == CLEAR:
            table, before = [], None
        elif code != EOD:
            string = lzw_string(table, before, code)
            if before is not None and FIRST + len(table) < TABLE:
                table.append(before + string[:1])
            out += string
            before = string
    return bytes(out)


def lzw_string(table: list[bytes], before: bytes | None, code: int) -> bytes:
    """Return the string of LZW `code`, given entries from 258 and the last string."""
    if code < CLEAR:
        return bytes([code])
    if code - FIRST < len(table):
        return table[code - FIRST]
    if code == FIRST + len(table) and before is not None:
        return before + before[:1]
    msg = "an LZW code past the table"
    raise ValueError(msg)
