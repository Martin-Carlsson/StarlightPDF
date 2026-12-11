"""Corpus files of Gray's content rewrite: optimize/gray-*.pdf of this module."""

from pdf import BINARY, document, flate

# Past twice the 66,560 bytes the rewrite holds of what it has not yet written.
COMMENT = b"%" + b"x" * 140_000


def stop() -> bytes:
    """Return two pages of a long comment, then `<<0>>`, malformed (7.3.7, 7.8.2).

    Page 1 has one stream, page 2 two; a green fill follows it in each.
    """
    red, green = b"1 0 0 rg 0 0 50 50 re f\n", b"0 1 0 rg 100 100 50 50 re f\n"
    damaged = red + COMMENT + b"\n<<0>>" + b" " * 600 + b"\n"
    tree = "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 200 200] >>"
    bodies: list[str | bytes] = [
        "<< /Type /Catalog /Pages 2 0 R >>",
        tree,
        "<< /Type /Page /Parent 2 0 R /Contents 5 0 R /Resources << >> >>",
        "<< /Type /Page /Parent 2 0 R /Contents [6 0 R 7 0 R] /Resources << >> >>",
        flate("<< /Filter /FlateDecode ", damaged + green),
        flate("<< /Filter /FlateDecode ", damaged),
        flate("<< /Filter /FlateDecode ", green),
    ]
    header, trailer = b"%PDF-1.7\n" + BINARY, "<< /Size {size} /Root 1 0 R >>"
    return document(bodies, header=header, eol=b" \n", trailer=trailer)


def referred() -> bytes:
    """Return a page of annotations whose colours are references (12.5.2, 12.7.4.3)."""
    square = "/Subtype /Square /Rect [10 10 90 90] /C 6 0 R /IC 7 0 R"
    field = "/Subtype /Widget /FT /Tx /T (f) /Rect [10 100 90 120] /DA 8 0 R"
    bodies: list[str | bytes] = [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Annots [4 0 R 5 0 R] >>",
        f"<< /Type /Annot {square} >>",
        f"<< /Type /Annot {field} /MK << /BG 9 0 R >> >>",
        "[1 0 0]",
        "[0 0 1]",
        "(/Helv 12 Tf 0 1 0 rg)",
        "[0 1 0]",
    ]
    header, trailer = b"%PDF-1.7\n" + BINARY, "<< /Size {size} /Root 1 0 R >>"
    return document(bodies, header=header, eol=b" \n", trailer=trailer)


def split() -> bytes:
    """Return pages whose content begins with `<<0>>` split over two streams (7.3.7, 7.8.2).

    On page 2 a long comment comes first; a green fill, then a blue one, follows it on both.
    """
    green = b">> 0 1 0 rg 100 100 50 50 re f 0 0 1 rg 0 0 50 50 re f\n"
    flat = "<< /Filter /FlateDecode "
    bodies: list[str | bytes] = [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 200 200] >>",
        "<< /Type /Page /Parent 2 0 R /Contents [5 0 R 7 0 R] /Resources << >> >>",
        "<< /Type /Page /Parent 2 0 R /Contents [6 0 R 7 0 R] /Resources << >> >>",
        flate(flat, b"<<0"),
        flate(flat, COMMENT + b"\n<<0"),
        flate(flat, green),
    ]
    header, trailer = b"%PDF-1.7\n" + BINARY, "<< /Size {size} /Root 1 0 R >>"
    return document(bodies, header=header, eol=b" \n", trailer=trailer)


def across() -> bytes:
    """Return pages each of a red fill, then `<<0>>`, malformed, across streams (7.3.7, 7.8.2).

    It ends in the second stream, its end; in the third; past an array, then a string, each
    open over 140,000 bytes; a fill after it.
    """
    red, after = b"1 0 0 rg 0 0 50 50 re f ", b"100 100 50 50 re f\n"
    pages = [
        [red + b"<<0", b">> 0 1 0 rg", after],
        [red + b"<<0", b">> 0", b"1 0 rg", after],
        [red + b"[" + b"1 " * 70_000 + b"<<0", b">> ] 0 1 0 rg " + after],
        [red + b"<<0 (" + b"a" * 140_000, b"a) >> 0 1 0 rg " + after],
    ]
    kids, bodies, number = [], [], 3 + len(pages)
    for streams in pages:
        listed = " ".join(f"{n} 0 R" for n in range(number, number + len(streams)))
        kids.append(f"<< /Type /Page /Parent 2 0 R /Contents [{listed}] /Resources << >> >>")
        bodies += [flate("<< /Filter /FlateDecode ", data) for data in streams]
        number += len(streams)
    refs = " ".join(f"{n} 0 R" for n in range(3, 3 + len(pages)))
    tree = f"<< /Type /Pages /Kids [{refs}] /Count {len(pages)} /MediaBox [0 0 200 200] >>"
    every: list[str | bytes] = ["<< /Type /Catalog /Pages 2 0 R >>", tree, *kids, *bodies]
    header, trailer = b"%PDF-1.7\n" + BINARY, "<< /Size {size} /Root 1 0 R >>"
    return document(every, header=header, eol=b" \n", trailer=trailer)


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    return {
        "optimize/gray-across-malformed.pdf": across(),
        "optimize/gray-annotation-references.pdf": referred(),
        "optimize/gray-comment-stop.pdf": stop(),
        "optimize/gray-split-malformed.pdf": split(),
    }
