"""Corpus files of tests/corpus/render whose page content is malformed (7.8.2, 8.9.7)."""

from pdf import BINARY, document, stream

TRAILER = "<< /Size {size} /Root 1 0 R >>"


def page(data: bytes) -> bytes:
    """Return a file of one 100 by 100 page whose content is `data`."""
    bodies = [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R >>",
        stream("<< ", data),
    ]
    return document(bodies, header=b"%PDF-2.0\n" + BINARY, eol=b" \n", trailer=TRAILER)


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
        # The key 7 is no name; the data holds ( and the page is then filled blue.
        "render/inline-entries-malformed.pdf": page(
            b"BI /W 2 /H 2 /BPC 8 /CS /G 7 ID \x00(\xff\xff EI 0 0 1 rg 0 0 100 100 re f",
        ),
    }
