"""Corpus files of the info dictionary, page tree, page attributes and forms.

ISO 32000-2:2020, 7.7.3.2, 7.7.3.3, 7.7.3.4, 12.7 and 14.3.3.
"""

from collections.abc import Sequence

from pdf import TRAILER, V17, V20, document, objects, stream

NOTE = "<< /Type /Annot /Subtype /Text /Rect [10 20 30 40] >>"

# A highlight of QuadPoints {} over its Rect, and those QuadPoints.
HIGHLIGHT = "<< /Type /Annot /Subtype /Highlight /Rect [10 20 30 40] /QuadPoints {} >>"
QUADS = "[10 40 30 40 10 20 30 20]"


def pages(*kids: str) -> list[str]:
    """Return a catalog, a root node and pages 3 on, each with `kids`' entries."""
    refs = " ".join(f"{number} 0 R" for number in range(3, len(kids) + 3))
    box = "/MediaBox [0 0 612 792]"
    return [
        "<< /Type /Catalog /Pages 2 0 R >>",
        f"<< /Type /Pages /Kids [{refs}] /Count {len(kids)} {box} >>",
        *(f"<< /Type /Page /Parent 2 0 R /Resources << >> {kid} >>" for kid in kids),
    ]


def write(
    bodies: Sequence[str | bytes], trailer: str = TRAILER, header: bytes = V17
) -> bytes:
    """Return a file of objects 1 on, each a body, with `trailer`."""
    return document(bodies, header=header, eol=b" \n", trailer=trailer)


def info_past_size() -> bytes:
    """Return a file whose trailer's Info is past its Size (7.5.5, 14.3.3)."""
    return write(pages(""), "<< /Size {size} /Root 1 0 R /Info 12 0 R >>")


def info_generation() -> bytes:
    """Return a file whose Info is generation 0 of page 3, in use at 1 (7.3.10)."""
    out = bytearray(V17)
    offsets = objects(out, pages("")[:2])
    offsets.append(len(out))
    out += b"3 1 obj\n<< /Type /Page /Parent 2 0 R /Resources << >> >>\nendobj\n"
    start = len(out)
    out += b"xref\n0 4\n0000000000 65535 f \n"
    for offset, generation in zip(offsets, (0, 0, 1), strict=True):
        out += f"{offset:010d} {generation:05d} n \n".encode()
    out += b"trailer\n<< /Size 4 /Root 1 0 R /Info 3 0 R >>\nstartxref\n"
    out += f"{start}\n%%EOF\n".encode()
    return bytes(out.replace(b"[3 0 R]", b"[3 1 R]", 1))


def language() -> bytes:
    """Return Info strings with language escapes (7.9.2.2.1) and bare zones (7.9.4)."""
    info = (
        "<< /Title <FEFF001B656E001B00480069>"
        " /Author <FEFF001B656E5553001B00410042>"
        " /Subject <EFBBBF1B66721B4F6B>"
        " /CreationDate (D:20240101120000+0530)"
        " /ModDate (D:20240101120000-0800) >>"
    )
    trailer = "<< /Size {size} /Root 1 0 R /Info 4 0 R >>"
    return write([*pages(""), info], trailer, b"%PDF-2.0\n")


def rotate_real() -> bytes:
    """Return pages whose Rotate is a real: 90.0, -90.0 and 45.0 (7.7.3.3)."""
    return write(pages("/Rotate 90.0", "/Rotate -90.0", "/Rotate 45.0"))


def parent_direct() -> bytes:
    """Return a noted page under a direct Parent, one under an integer (7.7.3.4)."""
    node = "<< /Type /Pages /Rotate 90 /MediaBox [0 0 200 100] >>"
    bodies = [*pages(f"/Parent {node} /Annots [5 0 R]", "/Parent 7"), NOTE]
    bodies[2] = bodies[2].replace("/Parent 2 0 R ", "", 1)
    bodies[3] = bodies[3].replace("/Parent 2 0 R ", "", 1)
    return write(bodies)


def rotate_inherited() -> bytes:
    """Return pages under a root of Rotate 180, the last its own 90 (7.7.3.4).

    The first has a field's widget, not pointing back, and a note (12.5, 12.7).
    """
    widget = "<< /Type /Annot /Subtype /Widget /FT /Tx /T (Name) /Rect [10 20 90 40] >>"
    root = "/Rotate 180 /MediaBox [0 0 200 100]"
    return write(
        [
            "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [6 0 R] >> >>",
            f"<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R] /Count 3 {root} >>",
            *(
                f"<< /Type /Page /Parent 2 0 R /Resources << >>{kid} >>"
                for kid in (" /Annots [6 0 R 7 0 R]", "", " /Rotate 90")
            ),
            widget,
            NOTE,
        ]
    )


def page_stream() -> bytes:
    """Return a page that is a stream, not a dictionary (7.7.3.3)."""
    page = "<< /Type /Page /Parent 2 0 R /Resources << >> "
    return write([*pages("")[:2], stream(page, b"")])


def user_unit_huge() -> bytes:
    """Return a page whose UserUnit is 10 to the 13 (14.11.2), with a note."""
    unit = "/UserUnit 10000000000000"
    return write([*pages(f"/MediaBox [0 0 200 100] {unit} /Annots [4 0 R]"), NOTE])


def sizes() -> bytes:
    """Return 200 by 100 pages by CropBox, UserUnit and Rotate (7.7.3.3, 14.11.2).

    CropBox outside on both axes, x, y, touching right, bottom; 0 by 0; flat inside, on
    the edge, outside. Then flat MediaBoxes: CropBox starting on it, ending on it,
    around it, none, outside.
    """
    crops = (
        "300 300 400 400",
        "300 10 400 60",
        "10 200 60 300",
        "200 0 300 100",
        "0 -50 200 0",
        "50 50 50 50",
        "50 0 50 100",
        "200 0 200 100",
        "300 0 300 100",
    )
    kids = (
        *(f"/CropBox [{crop}]" for crop in crops),
        "/UserUnit 3",
        "/CropBox [120 50 300 200] /Rotate 90 /UserUnit 2",
        "/UserUnit 0",
    )
    flat = (
        "/MediaBox [0 0 0 100] /CropBox [0 0 50 100]",
        "/MediaBox [50 0 50 100] /CropBox [0 0 50 100]",
        "/MediaBox [50 0 50 100] /CropBox [0 0 200 100]",
        "/MediaBox [0 0 0 100]",
        "/MediaBox [0 0 0 100] /CropBox [50 0 90 100]",
    )
    return write(pages(*(f"/MediaBox [0 0 200 100] {kid}" for kid in kids), *flat))


def counted(root: int, inner: int) -> bytes:
    """Return pages of 10, 20 and 30 points square, the first two under a node.

    The root's Count is `root` and the node's `inner`; 3 and 2 are right (7.7.3.2).
    """
    return write(
        [
            "<< /Type /Catalog /Pages 2 0 R >>",
            f"<< /Type /Pages /Kids [3 0 R 6 0 R] /Count {root} >>",
            f"<< /Type /Pages /Parent 2 0 R /Kids [4 0 R 5 0 R] /Count {inner} >>",
            *(
                f"<< /Type /Page /Parent {parent} 0 R /Resources << >>"
                f" /MediaBox [0 0 {side} {side}] >>"
                for parent, side in ((3, 10), (3, 20), (2, 30))
            ),
        ]
    )


def swapped() -> bytes:
    """Return a node of one page whose Count is 3, then one of three whose Count is 1.

    The pages are 10, 20, 30 and 40 points square; the root's Count, 4, is right
    (7.7.3.2).
    """
    return write(
        [
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 4 >>",
            "<< /Type /Pages /Parent 2 0 R /Kids [5 0 R] /Count 3 >>",
            "<< /Type /Pages /Parent 2 0 R /Kids [6 0 R 7 0 R 8 0 R] /Count 1 >>",
            *(
                f"<< /Type /Page /Parent {parent} 0 R /Resources << >>"
                f" /MediaBox [0 0 {side} {side}] >>"
                for parent, side in ((3, 10), (4, 20), (4, 30), (4, 40))
            ),
        ]
    )


def kids_cycle() -> bytes:
    """Return a page, then a node whose Kids holds the root (7.7.3.2)."""
    return write(
        [
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>",
            "<< /Type /Page /Parent 2 0 R /Resources << >> >>",
            "<< /Type /Pages /Parent 2 0 R /Kids [2 0 R] /Count 1 >>",
        ]
    )


def xfa_form() -> bytes:
    """Return a dynamic XFA form: no fields, its form in XFA (12.7.3, 12.7.9)."""
    bodies: list[str | bytes] = [*pages("")]
    form = "/AcroForm << /Fields [] /XFA 4 0 R >>"
    bodies[0] = f"<< /Type /Catalog /Pages 2 0 R {form} >>"
    bodies.append(stream("<< ", b'<xdp:xdp xmlns:xdp="http://ns.adobe.com/xdp/"/>'))
    return write(bodies)


def image_pages() -> bytes:
    """Return pages rotated, cropped, of UserUnit 2 and -2, and one drawing an image.

    Its cross-reference entries end in CR LF (7.5.4, 7.7.3.3).
    """
    crop = "/MediaBox [0 0 300 200] /CropBox [50 20 250 120]"
    kids = " ".join(f"{number} 0 R" for number in (3, 4, 5, 6, 7, 8, 9, 12))
    image = "/Width 2 /Height 2 /ColorSpace /DeviceGray /BitsPerComponent 8"
    page = "<< /Type /Page /Parent 2 0 R {} >>"
    bodies: list[str | bytes] = [
        "<< /Type /Catalog /Pages 2 0 R >>",
        (
            f"<< /Type /Pages /Kids [{kids}] /Count 8 /MediaBox [0 0 200 100] "
            "/Resources << /XObject << /Im1 10 0 R >> >> >>"
        ),
        page.format("/Rotate 90"),
        page.format("/Rotate 180"),
        page.format("/Rotate 270"),
        page.format(crop),
        page.format(f"{crop} /Rotate 90"),
        page.format("/UserUnit 2"),
        page.format("/Contents 11 0 R"),
        stream(f"<< /Type /XObject /Subtype /Image {image} ", b"\0\x40\x80\xc0"),
        stream("<< ", b"2 0 0 2 0 0 cm /Im1 Do"),
        page.format("/UserUnit -2"),
    ]
    return document(bodies, header=V20, eol=b"\r\n", trailer=TRAILER)


def square() -> bytes:
    """Return 200 by 100 pages drawing a red square at 20 20 50 50 (7.7.3.4, 14.11.2).

    0 has its own MediaBox; 1 and 2 inherit MediaBox and CropBox [10 10 150 80] from a
    node; 3 has its own Media, Crop, Bleed, Trim and Art boxes, each inside the last.
    """
    media = "/MediaBox [0 0 200 100]"
    own = (
        f"{media} /CropBox [5 5 195 95] /BleedBox [10 10 190 90] "
        "/TrimBox [15 15 185 85] /ArtBox [20 20 180 80]"
    )
    page = "<< /Type /Page /Parent {} 0 R /Resources << >> {}/Contents 8 0 R >>".format
    return write(
        [
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R 4 0 R 7 0 R] /Count 4 >>",
            page(2, f"{media} "),
            (
                "<< /Type /Pages /Parent 2 0 R /Kids [5 0 R 6 0 R] /Count 2 "
                f"{media} /CropBox [10 10 150 80] >>"
            ),
            page(4, ""),
            page(4, ""),
            page(2, f"{own} "),
            stream("<< ", b"1 0 0 rg 20 20 50 50 re f"),
        ]
    )


def highlighted(annots: str, *rest: str) -> bytes:
    """Return a 200 by 100 page of Annots `annots`; `rest` is objects 4 on (12.5.6.10).

    For a scale: an annotation listed twice is read once; QuadPoints that annotations
    share are scaled once (12.5.2).
    """
    return write(
        [
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            (
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] "
                f"/Annots [{annots}] >>"
            ),
            *rest,
        ]
    )


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    return {
        "images/pages.pdf": image_pages(),
        "info/info-generation.pdf": info_generation(),
        "info/info-past-size.pdf": info_past_size(),
        "info/language-escape.pdf": language(),
        "pages/count-inner-negative.pdf": counted(3, -2),
        "pages/count-inner-over.pdf": counted(3, 4),
        "pages/count-inner-under.pdf": counted(3, 1),
        "pages/count-root-negative.pdf": counted(-3, 2),
        "pages/count-root-over.pdf": counted(5, 2),
        "pages/count-root-under.pdf": counted(1, 2),
        "pages/count-siblings-swapped.pdf": swapped(),
        "pages/kids-cycle.pdf": kids_cycle(),
        "pages/page-stream.pdf": page_stream(),
        "pages/parent-direct.pdf": parent_direct(),
        "pages/rotate-inherited.pdf": rotate_inherited(),
        "pages/rotate-real.pdf": rotate_real(),
        "pages/scale-listed-twice.pdf": highlighted(
            "4 0 R 4 0 R", HIGHLIGHT.format(QUADS)
        ),
        "pages/scale-shared-quads.pdf": highlighted(
            "4 0 R 5 0 R", *[HIGHLIGHT.format("6 0 R")] * 2, QUADS
        ),
        "pages/size.pdf": sizes(),
        "pages/square.pdf": square(),
        "pages/user-unit-huge.pdf": user_unit_huge(),
        "split/xfa-form.pdf": xfa_form(),
    }
