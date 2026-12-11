"""Corpus files of images' masks under the graphics state's soft mask: render/image-mask-*-under-soft.pdf."""

from pdf import BINARY, document, stream

RED, GREEN, BLUE = b"\xff\0\0", b"\0\xff\0", b"\0\0\xff"


def page(image: str, data: bytes, extra: list[str | bytes]) -> bytes:
    """Return a page whose soft mask hides its left half, under a 2 x 2 RGB image of `data` filling it.

    Object 5 is the ExtGState, 6 its luminosity group, 7 the image of dictionary entries `image`, 8 on `extra`.
    """
    content = b"/GS0 gs 100 0 0 100 0 0 cm /Im0 Do"
    group = b"0 g 0 0 50 100 re f 1 g 50 0 50 100 re f"
    resources = "/ExtGState << /GS0 5 0 R >> /XObject << /Im0 7 0 R >>"
    bodies: list[str | bytes] = [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R /Resources << {resources} >> >>",
        stream("<< ", content),
        "<< /Type /ExtGState /SMask << /Type /Mask /S /Luminosity /G 6 0 R >> >>",
        stream(
            "<< /Type /XObject /Subtype /Form /BBox [0 0 100 100] "
            "/Group << /S /Transparency /CS /DeviceGray >> ",
            group,
        ),
        stream(
            "<< /Type /XObject /Subtype /Image /Width 2 /Height 2 /ColorSpace /DeviceRGB "
            f"/BitsPerComponent 8 {image} ",
            data,
        ),
        *extra,
    ]
    header, trailer = b"%PDF-1.7\n" + BINARY, "<< /Size {size} /Root 1 0 R >>"
    return document(bodies, header=header, eol=b" \n", trailer=trailer)


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    stencil = stream(
        "<< /Type /XObject /Subtype /Image /Width 2 /Height 2 /ImageMask true ",
        b"\x80\x00",
    )
    opaque = stream(
        "<< /Type /XObject /Subtype /Image /Width 2 /Height 2 /ColorSpace /DeviceGray /BitsPerComponent 8 ",
        b"\xff" * 4,
    )
    return {
        "render/image-mask-colour-key-under-soft.pdf": page(
            "/Mask [255 255 0 0 0 0]", RED + GREEN + BLUE + RED, []
        ),
        "render/image-mask-explicit-under-soft.pdf": page(
            "/Mask 8 0 R", RED + GREEN + BLUE + BLUE, [stencil]
        ),
        "render/image-mask-soft-under-soft.pdf": page(
            "/SMask 8 0 R", RED + GREEN + BLUE + RED, [opaque]
        ),
    }
