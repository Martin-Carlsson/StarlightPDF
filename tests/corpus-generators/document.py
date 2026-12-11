"""Corpus files of the information dictionary, page attributes and forms (7.7.3.3, 7.7.3.4, 12.7, 14.3.3)."""

from pdf import document, objects, stream

TRAILER = "<< /Size {size} /Root 1 0 R >>"
NOTE = "<< /Type /Annot /Subtype /Text /Rect [10 20 30 40] >>"


def pages(*kids: str) -> list[str]:
    """Return a catalog, a root node and pages 3 on, each with `kids`' entries."""
    refs = " ".join(f"{number} 0 R" for number in range(3, len(kids) + 3))
    return [
        "<< /Type /Catalog /Pages 2 0 R >>",
        f"<< /Type /Pages /Kids [{refs}] /Count {len(kids)} /MediaBox [0 0 612 792] >>",
        *(f"<< /Type /Page /Parent 2 0 R /Resources << >> {kid} >>" for kid in kids),
    ]


def info_past_size() -> bytes:
    """Return a file whose trailer's Info names an object past its Size (7.5.5, 14.3.3)."""
    trailer = "<< /Size {size} /Root 1 0 R /Info 12 0 R >>"
    return document(pages(""), header=b"%PDF-1.7\n", eol=b" \n", trailer=trailer)


def info_generation() -> bytes:
    """Return a file whose Info names generation 0 of object 3, a page in use at 1 (7.3.10)."""
    out = bytearray(b"%PDF-1.7\n")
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
    """Return a file whose Info strings hold language escapes (7.9.2.2.1) and zone offsets
    without apostrophes (7.9.4)."""
    info = (
        "<< /Title <FEFF001B656E001B00480069>"
        " /Author <FEFF001B656E5553001B00410042>"
        " /Subject <EFBBBF1B66721B4F6B>"
        " /CreationDate (D:20240101120000+0530)"
        " /ModDate (D:20240101120000-0800) >>"
    )
    trailer = "<< /Size {size} /Root 1 0 R /Info 4 0 R >>"
    return document([*pages(""), info], header=b"%PDF-2.0\n", eol=b" \n", trailer=trailer)


def rotate_real() -> bytes:
    """Return pages whose Rotate is a real: 90.0, -90.0 and 45.0 (7.7.3.3)."""
    bodies = pages("/Rotate 90.0", "/Rotate -90.0", "/Rotate 45.0")
    return document(bodies, header=b"%PDF-1.7\n", eol=b" \n", trailer=TRAILER)


def parent_direct() -> bytes:
    """Return a page whose Parent is a direct node, with a note, and one whose Parent is an
    integer (7.7.3.4)."""
    direct = "/Parent << /Type /Pages /Rotate 90 /MediaBox [0 0 200 100] >> /Annots [5 0 R]"
    bodies = [*pages(direct, "/Parent 7"), NOTE]
    bodies[2] = bodies[2].replace("/Parent 2 0 R ", "", 1)
    bodies[3] = bodies[3].replace("/Parent 2 0 R ", "", 1)
    return document(bodies, header=b"%PDF-1.7\n", eol=b" \n", trailer=TRAILER)


def user_unit_huge() -> bytes:
    """Return a page whose UserUnit is 10 to the 13 (14.11.2), with a note."""
    bodies = [*pages("/MediaBox [0 0 200 100] /UserUnit 10000000000000 /Annots [4 0 R]"), NOTE]
    return document(bodies, header=b"%PDF-1.7\n", eol=b" \n", trailer=TRAILER)


def xfa_form() -> bytes:
    """Return a dynamic XFA form: no fields, its form in XFA (12.7.3, 12.7.9)."""
    bodies = pages("")
    bodies[0] = "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [] /XFA 4 0 R >> >>"
    xdp = b'<xdp:xdp xmlns:xdp="http://ns.adobe.com/xdp/"/>'
    bodies.append(stream("<< ", xdp))
    return document(bodies, header=b"%PDF-1.7\n", eol=b" \n", trailer=TRAILER)


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    return {
        "info/info-generation.pdf": info_generation(),
        "info/info-past-size.pdf": info_past_size(),
        "info/language-escape.pdf": language(),
        "pages/parent-direct.pdf": parent_direct(),
        "pages/rotate-real.pdf": rotate_real(),
        "pages/user-unit-huge.pdf": user_unit_huge(),
        "split/xfa-form.pdf": xfa_form(),
    }
