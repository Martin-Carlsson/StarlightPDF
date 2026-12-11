"""Corpus files of tests/corpus/render of one page and its content."""

from pdf import BINARY, document, stream

TRAILER = "<< /Size {size} /Root 1 0 R >>"


def page(
    data: bytes,
    *,
    catalog: str = "",
    resources: str = "",
    more: tuple[str, ...] = (),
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
    }
