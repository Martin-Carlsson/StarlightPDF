"""Corpus files of pages to stamp (ISO 32000-2:2020, 7.7.3.3, 7.8.2, 7.8.3, 14.11.2)."""

from pdf import stream, write


def pages() -> bytes:
    """Return three pages.

    0: 200 x 100, its left half opaque blue.
    1: 200 x 100, blank.
    2: blank, displayed 200 x 400: 200 x 100 units cropped from 50, 20, turned by 90, of
    UserUnit 2.
    """
    page = "<< /Type /Page /Parent 2 0 R /Resources << >> {} >>".format
    return write(
        [
            "<< /Type /Catalog /Pages 2 0 R >>",
            (
                "<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R] /Count 3 "
                "/MediaBox [0 0 200 100] >>"
            ),
            page("/Contents 6 0 R"),
            page(""),
            page(
                "/MediaBox [0 0 300 200] /CropBox [50 20 250 120] /Rotate 90 "
                "/UserUnit 2"
            ),
            stream("<< ", b"0 0 1 rg 0 0 100 100 re f"),
        ]
    )


def shared(count: int, entries: str) -> bytes:
    """Return `count` blank pages of `entries`.

    Object 3 is an array of 3,000 content streams, 4 a dictionary of 100 fonts named in
    over 100 bytes, 5 resources with those.
    """
    kids = " ".join(f"{number} 0 R" for number in range(8, 8 + count))
    fonts = " ".join(f"/{'F' * 100}{number} 7 0 R" for number in range(100))
    return write(
        [
            "<< /Type /Catalog /Pages 2 0 R >>",
            f"<< /Type /Pages /Kids [{kids}] /Count {count} /MediaBox [0 0 9 9] >>",
            f"[{' '.join(['6 0 R'] * 3000)}]",
            f"<< {fonts} >>",
            "<< /Font 4 0 R >>",
            stream("<< ", b""),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Courier >>",
            *[f"<< /Type /Page /Parent 2 0 R {entries} >>"] * count,
        ]
    )


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    return {
        "stamp/contents-shared.pdf": shared(12, "/Resources 5 0 R /Contents 3 0 R"),
        "stamp/fonts-shared.pdf": shared(100, "/Resources << /Font 4 0 R >>"),
        "stamp/pages.pdf": pages(),
    }
