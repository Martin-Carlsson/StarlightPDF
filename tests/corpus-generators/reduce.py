"""Corpus files of images drawn smaller: render/image-reduce-*.pdf and others."""

import zlib
from collections.abc import Sequence

from pdf import stream, write

# Samples a side of an image.
SIDE = 60
SQUARE = f"/Width {SIDE} /Height {SIDE}"
GREY = "/ColorSpace /DeviceGray /BitsPerComponent 8 "


def image(keys: str, data: bytes) -> bytes:
    """Return an image XObject with `keys`."""
    return stream(f"<< /Type /XObject /Subtype /Image {keys}", data)


def page(box: str, content: str, images: Sequence[bytes]) -> bytes:
    """Return a page of `box`, more keys after its sides; `images` first as /I."""
    return write(
        [
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            (
                f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {box} "
                "/Resources << /XObject << /I 5 0 R >> >> /Contents 4 0 R >>"
            ),
            stream("<< ", content.encode()),
            *images,
        ]
    )


def lines(first: int) -> bytes:
    """Return a row of grey samples, black at `first` and each third after it."""
    return bytes(0 if x % 3 == first else 255 for x in range(SIDE))


def square(samples: bytes, side: int = 40, more: str = "") -> bytes:
    """Return a page of `side` points, `more` keys, under a grey image of `samples`."""
    grey = image(f"{SQUARE} {GREY}", samples)
    return page(f"{side} {side}] {more}", f"{side} 0 0 {side} 0 0 cm /I Do", [grey])


def nominal(factor: int, samples: bytes) -> bytes:
    """Return a page whose image at 150 pixels an inch has `factor` samples a pixel."""
    side = 50 * factor
    grey = image(f"/Width {side} /Height {side} {GREY}", samples)
    return page("48 48]", "24 0 0 24 0.2 0.2 cm /I Do", [grey])


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    whole = "40 0 0 40 0 0 cm /I Do"
    thirds, shifted = lines(1) * SIDE, lines(0) * SIDE
    # A sample of 0 paints; the last 4 bits pad the row.
    bits = int("101" * (SIDE // 3) + "0000", 2).to_bytes(8, "big")
    black = image(f"{SQUARE} {GREY}/SMask 6 0 R ", bytes(SIDE * SIDE))
    seam = "q 40.5 0 0 40 0 0 cm /I Do Q q 39.5 0 0 40 40.5 0 cm /I Do Q"
    # 300 samples an inch, dark on the left and light on the right.
    scan = (b"\x40" * 1240 + b"\xc0" * 1240) * 3508
    sides = f"/Width 2480 /Height 3508 {GREY}/Filter /FlateDecode "
    return {
        "render/image-reduce-thirds.pdf": square(thirds),
        "render/image-reduce-shifted.pdf": square(shifted),
        "render/image-reduce-shifted-30.pdf": square(shifted, 30),
        "render/image-reduce-rotated.pdf": square(thirds, more="/Rotate 90 "),
        "render/image-reduce-rows.pdf": square(
            b"".join(bytes([v]) * SIDE for v in lines(0))
        ),
        "render/image-reduce-stencil.pdf": page(
            "40 40]", f"0 g {whole}", [image(f"{SQUARE} /ImageMask true ", bits * SIDE)]
        ),
        "render/image-reduce-soft-mask.pdf": page(
            "40 40]", whole, [black, image(f"{SQUARE} {GREY}", thirds)]
        ),
        "render/image-reduce-nominal-1.pdf": nominal(
            1, (b"\xff\0" * 25 + b"\0\xff" * 25) * 25
        ),
        "render/image-reduce-nominal-2.pdf": nominal(2, b"\xff\x99\0\x66" * 2500),
        "render/image-reduce-long.pdf": page(
            "6 1]",
            "2.5 0 0 1 0.4 0 cm /I Do",
            [image(f"/Width 3508 /Height 1 {GREY}", bytes(1403) + b"\xff" * 2105)],
        ),
        "render/image-seam.pdf": page(
            "80 40]", seam, [image(f"{SQUARE} {GREY}", bytes(SIDE * SIDE))]
        ),
        "render/image-scan-200dpi.pdf": page(
            "595.2 841.92]",
            "595.2 0 0 841.92 0 0 cm /I Do",
            [image(sides, zlib.compress(scan, 9))],
        ),
    }
