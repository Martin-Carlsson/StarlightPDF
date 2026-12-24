"""Seeds of fuzz targets whose input is stream data or picks options.

streams/filters-*.bin, streams/xref-stream-flate.bin, save/options-*.pdf and
save/protect-*.pdf.
"""

import base64
import zlib

from forms import (
    BTN,
    CH,
    COMBO,
    MULTILINE,
    TX,
    Form,
    Objects,
    box,
    refs,
    resources,
    states,
    widget,
)
from pdf import BINARY, document, stream, write

TEXT = b"BT /F1 12 Tf 72 712 Td (Seed) Tj ET\n" * 3
# fuzz/fuzz_targets/xref_stream_flate.rs's file up to object 4, then object 4.
BEFORE = (
    b"%PDF-2.0\n3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>"
    b"\nendobj\n"
)
OBJECT_STREAM = (
    b"4 0 obj\n<< /Type /ObjStm /N 2 /First 9 /Length 85 >>\nstream\n1 0 2 34 "
    b"<< /Type /Catalog /Pages 2 0 R >>\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\n"
    b"\nendstream\nendobj\n"
)


def lzw(data: bytes) -> bytes:
    """Return `data` as 9-bit LZW codes, a byte each, between clear and EOD (7.4.4)."""
    codes: list[int] = [256, *data, 257]
    bits = "".join(f"{code:09b}" for code in codes)
    bits += "0" * (-len(bits) % 8)
    return int(bits, 2).to_bytes(len(bits) // 8, "big")


def run_length(data: bytes) -> bytes:
    """Return `data` as literal runs of up to 128 bytes, then EOD (7.4.5)."""
    out = bytearray()
    for start in range(0, len(data), 128):
        run = data[start : start + 128]
        out += bytes([len(run) - 1]) + run
    return bytes(out + b"\x80")


def png_up(rows: list[bytes]) -> bytes:
    """Return `rows`, each prefixed by PNG filter type 2, Up (RFC 2083, 6.3)."""
    out = bytearray()
    above = bytes(len(rows[0]))
    for row in rows:
        out += b"\x02" + bytes((a - b) % 256 for a, b in zip(row, above, strict=True))
        above = row
    return bytes(out)


def filters() -> dict[str, bytes]:
    """Return seeds of fuzz target filters: two bytes picking filters and parameters.

    The first byte's bits 0-2 and 3-5 pick the first and second filter of none,
    ASCIIHex, ASCII85, LZW, Flate and RunLength, 6-7 the columns; the second's 0-2
    the predictor of 1, 2, 10-15 and 3-5 the bits per component. Data follows.
    """
    flate = zlib.compress(TEXT, 9)
    rows = [bytes([index, index * 2, 255 - index, 7]) for index in range(16)]
    return {
        "streams/filters-flate.bin": b"\x04\x00" + flate,
        "streams/filters-hex-flate.bin": b"\x21\x00" + flate.hex().encode() + b">",
        "streams/filters-ascii85.bin": b"\x02\x00" + base64.a85encode(TEXT) + b"~>",
        "streams/filters-lzw.bin": b"\x03\x00" + lzw(TEXT),
        "streams/filters-run-length.bin": b"\x05\x00" + run_length(TEXT),
        # Flate, 4 columns; PNG predictor 12, 8 bits per component.
        "streams/filters-flate-png.bin": b"\xc4\x1c" + zlib.compress(png_up(rows)),
    }


def xref_stream() -> bytes:
    """Return fuzz target xref-stream-flate's /W [1 2 1] rows, Up predicted, as zlib."""
    packed = len(BEFORE)
    xref = packed + len(OBJECT_STREAM)
    entries = [
        (0, 0, 255),
        (2, 4, 0),
        (2, 4, 1),
        (1, 9, 0),
        (1, packed, 0),
        (1, xref, 0),
    ]
    rows = [
        bytes([kind, field >> 8, field & 255, last]) for kind, field, last in entries
    ]
    return zlib.compress(png_up(rows), 9)


def two_pages() -> bytes:
    """Return a valid file of two pages, the first with text and a note."""
    bodies: list[str | bytes] = [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 612 792] >>",
        (
            "<< /Type /Page /Parent 2 0 R /Resources << /Font << /F1 6 0 R >> >> "
            "/Contents 5 0 R /Annots [7 0 R] >>"
        ),
        "<< /Type /Page /Parent 2 0 R /Resources << >> >>",
        stream("<< ", TEXT),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
        "<< /Type /Annot /Subtype /Text /Rect [10 20 30 40] /Contents (Note) >>",
        "<< /Title (Seed) >>",
    ]
    trailer = "<< /Size {size} /Root 1 0 R /Info 8 0 R >>"
    header = b"%PDF-1.7\n" + BINARY
    return document(bodies, header=header, eol=b" \n", trailer=trailer)


def save_options() -> bytes:
    """Return a seed of fuzz target save: a byte picking every option, then a file.

    0x7f picks each optimization, grey, a strict open and edits, which the file passes.
    """
    return b"\x7f" + two_pages()


def shared_filters() -> bytes:
    """Return a file of 40 streams sharing a Filter array of 3000 names (7.3.8.2)."""
    streams = " ".join(f"{number} 0 R" for number in range(5, 45))
    bodies: list[str | bytes] = [
        f"<< /Type /Catalog /Pages 2 0 R /Streams [{streams}] >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 200 200] >>",
        "<< /Type /Page /Parent 2 0 R /Resources << >> >>",
        "[" + "/A " * 3000 + "]",
        *[stream("<< /Filter 4 0 R ", b"")] * 40,
    ]
    return write(bodies)


def protect(flags: int, how: int, denied: int, file: bytes) -> bytes:
    """Return a seed of the save targets: ten bytes picking a protected save, `file`.

    `flags` picks as in `save_options`, and 0x80 the protection; `how` is 0 for RC4, 1
    for AES-128 or 2 for AES-256, plus 4 for an owner and 8 for a user password; the
    bits of `denied` pick restrictions. The bytes between are 0: images stay as they
    are and save-joined inserts the first page.
    """
    return bytes([flags]) + bytes(7) + bytes([how, denied]) + file


def save_form() -> bytes:
    """Return a seed of fuzz target save: a byte picking every option, then a form.

    0x7f picks each option as save_options's does, edits among them, which fill and
    delete fields. The form, 200 by 200, has Name, a text field; Notes, multiline
    and of DA size 0; Agree, a checkbox; and Color, a dropdown of r and g (12.7.4.3,
    12.7.5).
    """
    objects = Objects()
    doc = Form(objects, 1)
    (page,) = doc.pages
    entries = resources(objects)
    on = objects.add(stream("<< /Type /XObject /Subtype /Form /BBox [0 0 20 20] ", b""))
    fields = [
        doc.on(page, widget("10 160 190 190", f"{TX} /T (Name) /V (Ada)")),
        doc.on(
            page,
            widget(
                "10 80 190 150",
                f"{TX} /T (Notes) /Ff {MULTILINE} /DA (/Box 0 Tf 0 g)",
            ),
        ),
        doc.on(
            page,
            widget("10 50 30 70", f"{BTN} /T (Agree) /AS /Off {states('Yes', on, on)}"),
        ),
        doc.on(
            page,
            widget(
                "10 10 190 40",
                f"{CH} /Ff {COMBO} /T (Color) /Opt [(r) (g)] /V (g)",
            ),
        ),
    ]
    return b"\x7f" + doc.finish(f"/Fields [{refs(fields)}] {entries}", [box(200, 200)])


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    return {
        **filters(),
        "streams/xref-stream-flate.bin": xref_stream(),
        "save/options-every.pdf": save_options(),
        "save/options-form.pdf": save_form(),
        # An owner password alone, denying printing; packed, strict and edited.
        "save/protect-rc4.pdf": protect(0xEF, 4, 0x20, two_pages()),
        # A user password alone, denying filling forms; not packed.
        "save/protect-aes-128.pdf": protect(0xE0, 9, 0x10, two_pages()),
        # Both passwords, denying everything.
        "save/protect-aes-256.pdf": protect(0xEF, 14, 0x7F, two_pages()),
        "save/protect-shared-filters.pdf": protect(0x80, 8, 0, shared_filters()),
    }
