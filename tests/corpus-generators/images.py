"""Corpus files of images made smaller: optimize/images-*.pdf."""

from collections.abc import Sequence

from pdf import BINARY, document, flate

CALRGB = (
    "[/CalRGB << /WhitePoint [0.9505 1 1.089] /Gamma [2.2 2.2 2.2] /Matrix "
    "[0.4124 0.2126 0.0193 0.3576 0.7152 0.1192 0.1805 0.0722 0.9505] >>]"
)


def pdf(bodies: Sequence[str | bytes]) -> bytes:
    """Return the file of objects 1 on."""
    header, trailer = b"%PDF-1.7\n" + BINARY, "<< /Size {size} /Root 1 0 R >>"
    return document(bodies, header=header, eol=b" \n", trailer=trailer)


def copied() -> bytes:
    """Return 2 pages each drawing an RGB image over 1 in, the second by DefaultRGB."""
    pixels = bytes(v for y in range(64) for x in range(64) for v in (x * 4, y * 4, 128))
    image = "<< /Type /XObject /Subtype /Image /Width 64 /Height 64 "
    image += "/ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode "
    page = "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 72 72] /Contents 5 0 R "
    drawn = "/XObject << /Im 6 0 R >> >> >>"
    return pdf(
        [
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>",
            page + "/Resources << " + drawn,
            page + f"/Resources << /ColorSpace << /DefaultRGB {CALRGB} >> " + drawn,
            flate("<< /Filter /FlateDecode ", b"72 0 0 72 0 0 cm /Im Do"),
            flate(image, pixels),
        ],
    )


def files() -> dict[str, bytes]:
    """Return this family's files by path under tests/corpus."""
    return {"optimize/images-gray-copy.pdf": copied()}
