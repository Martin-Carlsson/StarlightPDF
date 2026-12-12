"""Corpus files of tests/corpus/render of one page and its content."""

import struct

from pdf import BINARY, document, stream

TRAILER = "<< /Size {size} /Root 1 0 R >>"
# A unit square over the page, its image named Im.
SQUARE = b"q 100 0 0 100 0 0 cm /Im Do Q"


def page(
    data: bytes,
    *,
    catalog: str = "",
    resources: str = "",
    more: tuple[str | bytes, ...] = (),
) -> bytes:
    """Return a file of one 100 by 100 page of content `data`, objects 5 on `more`."""
    bodies: list[str | bytes] = [
        f"<< /Type /Catalog /Pages 2 0 R {catalog}>>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        (
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] "
            f"/Resources << {resources}>> /Contents 4 0 R >>"
        ),
        stream("<< ", data),
        *more,
    ]
    return document(
        bodies,
        header=b"%PDF-2.0\n" + BINARY,
        eol=b" \n",
        trailer=TRAILER,
    )


def segment(marker: int, body: bytes) -> bytes:
    """Return a JPEG marker segment (ITU-T T.81, B.1.1.4)."""
    return bytes([0xFF, marker]) + struct.pack(">H", len(body) + 2) + body


def frame(marker: int, width: int, category: int) -> bytes:
    """Return SOI, a DQT of ones and frame `marker` of one component, `width` by 8.

    Each code table codes one symbol as bit 0: DC difference category `category`, and
    end of band (B.2.2, B.2.4.1, B.2.4.2).
    """
    one = bytes([1]) + bytes(15)
    header = struct.pack(">BHHB", 8, 8, width, 1) + b"\x01\x11\x00"
    return (
        b"\xff\xd8"
        + segment(0xDB, bytes(1) + bytes([1] * 64))
        + segment(marker, header)
        + segment(0xC4, b"\x00" + one + bytes([category]))
        + segment(0xC4, b"\x10" + one + b"\x00")
    )


def scan(first: int, last: int) -> bytes:
    """Return the header of a scan of coefficients `first` to `last` (B.2.3)."""
    return segment(0xDA, bytes([1, 1, 0, first, last, 0]))


def image(width: int, data: bytes) -> bytes:
    """Return a grey image `width` by 8 of DCT data `data`."""
    return stream(
        f"<< /Type /XObject /Subtype /Image /Width {width} /Height 8 /ColorSpace "
        "/DeviceGray /BitsPerComponent 8 /Filter /DCTDecode ",
        data,
    )


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    return {
        # Each quadrant filled after an operation with a malformed operand.
        "render/content-operand-malformed.pdf": page(
            b"1 0 0 rg [(x) bogus] TJ 0 50 50 50 re f "
            b"0 1 0 rg <12G4> Tj 50 50 50 50 re f "
            b"0 0 1 rg /T << /A >> BDC 0 0 50 50 re f "
            b"0 0 0 rg [1 [2 <<0>> 3] 4] TJ 50 0 50 50 re f",
        ),
        # Groups 5, OFF but ON to print, and 6, ON but OFF to print (8.11.4.4).
        "render/layer-print-state.pdf": page(
            b"/OC /A BDC 1 0 0 rg 0 0 50 100 re f EMC "
            b"/OC /B BDC 0 1 0 rg 50 0 50 100 re f EMC",
            catalog="/OCProperties << /OCGs [5 0 R 6 0 R] /D << /OFF [5 0 R] "
            "/AS [<< /Event /Print /Category [/Print] /OCGs [5 0 R 6 0 R] >>] >> >> ",
            resources="/Properties << /A 5 0 R /B 6 0 R >> ",
            more=(
                "<< /Type /OCG /Name (A) /Usage << /Print << /PrintState /ON >> >> >>",
                "<< /Type /OCG /Name (B) /Usage << /Print << /PrintState /OFF >> >> >>",
            ),
        ),
        # The malformed operation ends at BI: its image goes too, data holding (.
        "render/inline-after-malformed.pdf": page(
            b"[(x) bogus] BI /W 2 /H 2 /BPC 8 /CS /G ID \x00(\xff\xff EI "
            b"0 0 1 rg 0 0 100 100 re f",
        ),
        # The key 7 is no name; the data holds ( and the page is then filled blue.
        "render/inline-entries-malformed.pdf": page(
            b"BI /W 2 /H 2 /BPC 8 /CS /G 7 ID \x00(\xff\xff EI "
            b"0 0 1 rg 0 0 100 100 re f",
        ),
        # Baseline, a restart each MCU: DC -512 (bits 0 0111111111, EOB 0, ones after),
        # then RST7 where RST0 is due, the same, and EOI (B.1.1.5, F.1.2.1).
        "render/image-dct-restart-behind.pdf": page(
            SQUARE,
            resources="/XObject << /Im 5 0 R >> ",
            more=(
                image(
                    16,
                    frame(0xC0, 16, 10)
                    + segment(0xDD, b"\x00\x01")
                    + scan(0, 63)
                    + b"\x3f\xef\xff\xd7\x3f\xef\xff\xd9",
                ),
            ),
        ),
        # Progressive: DC 0, then two bands of AC, each after 100,000 bytes of comments
        # (G.1.1).
        "render/image-dct-scans-past-limit.pdf": page(
            SQUARE,
            resources="/XObject << /Im 5 0 R >> ",
            more=(
                image(
                    8,
                    frame(0xC2, 8, 0)
                    + scan(0, 0)
                    + b"\x7f"
                    + b"".join(
                        segment(0xFE, bytes(50000)) * 2 + scan(first, last) + b"\x7f"
                        for first, last in ((1, 31), (32, 63))
                    )
                    + b"\xff\xd9",
                ),
            ),
        ),
    }
