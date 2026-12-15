"""Corpus files of Gray's content rewrite: optimize/gray-*.pdf of this module."""

from pdf import BINARY, document, flate

# Past twice the 66,560 bytes the rewrite holds of what it has not yet written.
COMMENT = b"%" + b"x" * 140_000
CATALOG = "<< /Type /Catalog /Pages 2 0 R >>"
FLAT = "<< /Filter /FlateDecode "
# Forms chained: Gray recursed once per form, past 256 KiB of stack.
CHAINED = 200


def pdf(bodies: list[str | bytes]) -> bytes:
    """Return the file of objects 1 on, in this family's dialect."""
    header, trailer = b"%PDF-1.7\n" + BINARY, "<< /Size {size} /Root 1 0 R >>"
    return document(bodies, header=header, eol=b" \n", trailer=trailer)


def page(contents: str, resources: str = "") -> str:
    """Return a page under object 2 of `contents` and `resources`."""
    return (
        f"<< /Type /Page /Parent 2 0 R /Contents {contents} "
        f"/Resources << {resources}>> >>"
    )


def tree(count: int) -> str:
    """Return the page tree of objects 3 on, `count` of them, 200 by 200."""
    kids = " ".join(f"{n} 0 R" for n in range(3, 3 + count))
    box = "/MediaBox [0 0 200 200]"
    return f"<< /Type /Pages /Kids [{kids}] /Count {count} {box} >>"


def stop() -> bytes:
    """Return two pages of a long comment, then `<<0>>`, malformed (7.3.7, 7.8.2).

    Page 1 has one stream, page 2 two; a green fill follows it in each.
    """
    red, green = b"1 0 0 rg 0 0 50 50 re f\n", b"0 1 0 rg 100 100 50 50 re f\n"
    damaged = red + COMMENT + b"\n<<0>>" + b" " * 600 + b"\n"
    return pdf(
        [
            CATALOG,
            tree(2),
            page("5 0 R"),
            page("[6 0 R 7 0 R]"),
            flate(FLAT, damaged + green),
            flate(FLAT, damaged),
            flate(FLAT, green),
        ],
    )


def referred() -> bytes:
    """Return a page of annotations whose colours are references (12.5.2, 12.7.4.3)."""
    square = "/Subtype /Square /Rect [10 10 90 90] /C 6 0 R /IC 7 0 R"
    field = "/Subtype /Widget /FT /Tx /T (f) /Rect [10 100 90 120] /DA 8 0 R"
    annotated = "/MediaBox [0 0 200 200] /Annots [4 0 R 5 0 R]"
    return pdf(
        [
            CATALOG,
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            f"<< /Type /Page /Parent 2 0 R {annotated} >>",
            f"<< /Type /Annot {square} >>",
            f"<< /Type /Annot {field} /MK << /BG 9 0 R >> >>",
            "[1 0 0]",
            "[0 0 1]",
            "(/Helv 12 Tf 0 1 0 rg)",
            "[0 1 0]",
        ],
    )


def split() -> bytes:
    """Return pages whose content begins with `<<0>>` over two streams (7.8.2).

    On page 2 a long comment comes first; a green fill, then a blue one, follows it.
    """
    green = b">> 0 1 0 rg 100 100 50 50 re f 0 0 1 rg 0 0 50 50 re f\n"
    return pdf(
        [
            CATALOG,
            tree(2),
            page("[5 0 R 7 0 R]"),
            page("[6 0 R 7 0 R]"),
            flate(FLAT, b"<<0"),
            flate(FLAT, COMMENT + b"\n<<0"),
            flate(FLAT, green),
        ],
    )


def across() -> bytes:
    """Return pages of a red fill, then `<<0>>` across streams (7.3.7, 7.8.2).

    Its operation ends in the second stream, its end; in the third; past an array,
    then a string, each open over 140,000 bytes; a fill after it.
    """
    red, after = b"1 0 0 rg 0 0 50 50 re f ", b"100 100 50 50 re f\n"
    pages = [
        [red + b"<<0", b">> 0 1 0 rg", after],
        [red + b"<<0", b">> 0", b"1 0 rg", after],
        [red + b"[" + b"1 " * 70_000 + b"<<0", b">> ] 0 1 0 rg " + after],
        [red + b"<<0 (" + b"a" * 140_000, b"a) >> 0 1 0 rg " + after],
    ]
    kids: list[str | bytes] = []
    streams: list[str | bytes] = []
    number = 3 + len(pages)
    for datas in pages:
        listed = " ".join(f"{n} 0 R" for n in range(number, number + len(datas)))
        kids.append(page(f"[{listed}]"))
        streams += [flate(FLAT, data) for data in datas]
        number += len(datas)
    return pdf([CATALOG, tree(len(pages)), *kids, *streams])


def opening() -> bytes:
    """Return a page whose malformed first operation ends a stream early (8.6.5.6).

    `<<0>> 0 0 1 RG` lies over two streams; a third fills in the initial colour, which
    a `DefaultGray` Separation whose tint 0 is red gives, then in blue.
    """
    space = (
        "/ColorSpace << /DefaultGray [/Separation /Spot /DeviceRGB << /FunctionType 2 "
        "/Domain [0 1] /C0 [1 0 0] /C1 [0 0 1] /N 1 >>] >> "
    )
    fills = b"0 0 50 50 re f 0 0 1 rg 100 100 50 50 re f\n"
    return pdf(
        [
            CATALOG,
            tree(1),
            page("[4 0 R 5 0 R 6 0 R]", space),
            flate(FLAT, b"<<0"),
            flate(FLAT, b">> 0 0 1 RG"),
            flate(FLAT, fills),
        ],
    )


def glyph_page() -> bytes:
    """Return a page showing a Type 3 glyph whose procedure is its content (9.6.4)."""
    font = (
        "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1000 1000] "
        "/FontMatrix [0.001 0 0 0.001 0 0] /FirstChar 65 /LastChar 65 "
        "/Widths [1000] /Encoding << /Differences [65 /g] >> "
        "/CharProcs << /g 4 0 R >> /Resources << >> >>"
    )
    return pdf(
        [
            CATALOG,
            tree(1),
            page("4 0 R", "/Font << /F 5 0 R >> "),
            flate(FLAT, b"1 0 0 rg BT /F 10 Tf 20 100 Td (A) Tj ET\n"),
            font,
        ],
    )


def chain(count: int, *, deepest: bool) -> bytes:
    """Return a page drawing `count` forms, each drawing the next (8.10).

    The page draws them deepest first where `deepest`, else first first. Each fills
    a 10 by 10 square of its own in green, 20 a row.
    """
    first = 5
    listed = " ".join(f"/X{n} {first + n} 0 R" for n in range(count))
    order = reversed(range(count)) if deepest else range(count)
    drawn = " ".join(f"/X{n} Do" for n in order)
    form = f"{FLAT}/Type /XObject /Subtype /Form /BBox [0 0 200 200] "
    forms: list[str | bytes] = []
    for n in range(count):
        fill = f"0 1 0 rg {n % 20 * 10} {n // 20 * 10} 10 10 re f"
        if n + 1 < count:
            nested = f"/Resources << /XObject << /N {first + n + 1} 0 R >> >> "
            forms.append(flate(form + nested, f"{fill} /N Do\n".encode()))
        else:
            forms.append(flate(form, f"{fill}\n".encode()))
    return pdf(
        [
            CATALOG,
            tree(1),
            page("4 0 R", f"/XObject << {listed} >> "),
            flate(FLAT, f"1 0 0 rg {drawn}\n".encode()),
            *forms,
        ],
    )


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    return {
        "optimize/gray-across-malformed.pdf": across(),
        "optimize/gray-across-opening.pdf": opening(),
        "optimize/gray-annotation-references.pdf": referred(),
        "optimize/gray-comment-stop.pdf": stop(),
        "optimize/gray-forms-chain.pdf": chain(CHAINED, deepest=True),
        "optimize/gray-forms-chain-first.pdf": chain(CHAINED, deepest=False),
        "optimize/gray-glyph-page-content.pdf": glyph_page(),
        "optimize/gray-split-malformed.pdf": split(),
    }
