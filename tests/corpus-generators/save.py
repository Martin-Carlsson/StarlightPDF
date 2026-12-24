"""Corpus files under save/: sizes, signatures, streams, generations and revisions."""

import base64

from pdf import V17, V20, flate, numbered, objects, packed, stream, table, write
from xref import FREE, ending, member, used

CATALOG = "<< /Type /Catalog /Pages 2 0 R >>"
TREE = "<< /Type /Pages /Kids [3 0 R] /Count 1 >>"
PAGE = "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {} {}] >>"
WIDGET = "/Type /Annot /Subtype /Widget /Rect [0 0 0 0] /F 132 /P 3 0 R"
# A signature's /Contents, its digest zeroed.
DIGEST = "<" + "0" * 64 + ">"


def sized(size: int, width: int, height: int) -> bytes:
    """Return a file of one page whose trailer gives Size `size` (7.5.5)."""
    bodies: list[str | bytes] = [CATALOG, TREE, PAGE.format(width, height)]
    return write(bodies, f"<< /Size {size} /Root 1 0 R >>")


def huge_number() -> bytes:
    """Return a file whose object 499999999 is a second subsection (7.5.4)."""
    out = bytearray(V20)
    offsets = objects(out, [CATALOG, TREE, PAGE.format(300, 400)])
    (last,) = numbered(out, [(499999999, "null")])
    trailer = "<< /Size 500000000 /Root 1 0 R >>"
    data = table(out, offsets, eol=b" \n", trailer=trailer)
    second = f"499999999 1\n{last:010d} 00000 n \ntrailer\n"
    return data.replace(b"trailer\n", second.encode())


def signature(placeholder: str) -> str:
    """Return a signature dictionary whose ByteRange is `placeholder` (12.8.1)."""
    return (
        "<< /Type /Sig /Filter /Adobe.PPKLite /SubFilter /adbe.pkcs7.detached "
        f"/ByteRange [{placeholder}] /Contents {DIGEST} >>"
    )


def signed() -> bytes:
    """Return a file of two signed fields and an unsigned one (12.7.5.5, 12.8.1).

    Each ByteRange covers the file but its own /Contents.
    """
    form = "/AcroForm << /Fields [5 0 R 6 0 R 8 0 R] /SigFlags 3 >>"
    annots = "/Contents 4 0 R /Annots [5 0 R 7 0 R 8 0 R]"
    placeholders = [" ".join([f"{number}" * 10] * 4) for number in (1, 2)]
    bodies: list[str | bytes] = [
        f"<< /Type /Catalog /Pages 2 0 R {form} >>",
        TREE,
        f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] {annots} >>",
        stream("<< ", b"0 0 m 10 10 l S"),
        f"<< /FT /Sig /T (Author) /V 9 0 R {WIDGET} >>",
        "<< /FT /Sig /T (Approvals) /Kids [7 0 R] >>",
        f"<< /Parent 6 0 R /T (Manager) /V 10 0 R {WIDGET} >>",
        f"<< /FT /Sig /T (Witness) {WIDGET} >>",
        *map(signature, placeholders),
    ]
    out = write(bodies)
    for placeholder in placeholders:
        gap = out.index(DIGEST.encode(), out.index(placeholder.encode()))
        after = gap + len(DIGEST)
        ranges = (0, gap, after, len(out) - after)
        out = out.replace(
            placeholder.encode(), " ".join(f"{n:010d}" for n in ranges).encode()
        )
    return out


def streams() -> bytes:
    """Return a page of Flate, plain, ASCIIHex and ASCII85 streams (7.4).

    The form's Length is indirect; the trailer has an ID (7.5.5).
    """
    resources = "/Resources << /XObject << /Im1 6 0 R /Fm1 7 0 R >> >>"
    image = (
        "<< /Type /XObject /Subtype /Image /Width 2 /Height 1 "
        "/ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /ASCIIHexDecode "
    )
    form = base64.a85encode(b"0 0 m 5 5 l S % form") + b"~>"
    bodies: list[str | bytes] = [
        CATALOG,
        "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 300 300] >>",
        f"<< /Type /Page /Parent 2 0 R /Contents [4 0 R 5 0 R] {resources} >>",
        flate("<< /Filter /FlateDecode ", b"q 1 0 0 1 10 10 cm /Fm1 Do Q"),
        stream("<< ", b"q 20 0 0 20 50 50 cm /Im1 Do Q"),
        stream(image, b"FF 00 00\n00 ff 00>"),
        (
            b"<< /Type /XObject /Subtype /Form /BBox [0 0 10 10] "
            b"/Filter /ASCII85Decode /Length 8 0 R >>\nstream\n" + form + b"\nendstream"
        ),
        str(len(form)),
    ]
    ids = "[<00112233445566778899AABBCCDDEEFF> <FFEEDDCCBBAA99887766554433221100>]"
    return write(bodies, f"<< /Size {{size}} /Root 1 0 R /ID {ids} >>")


def direct_info() -> bytes:
    """Return a file whose trailer holds its Info directly (7.5.5, Table 15)."""
    info = "<< /Title (Direct title) /Notes [(Nested note)] >>"
    bodies: list[str | bytes] = [CATALOG, TREE, PAGE.format(200, 200)]
    return write(bodies, f"<< /Size {{size}} /Root 1 0 R /Info {info} >>")


def generations() -> bytes:
    """Return a page referring to objects 4 to 6, 5 and 6 of generation 1 (7.3.10).

    Only /Current's generation matches its object's.
    """
    refs = "/Stale 4 1 R /Older 5 0 R /Current 6 1 R"
    bodies: list[str | bytes] = [
        CATALOG,
        TREE,
        f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] {refs} >>",
        "(wrong-generation)",
        "(newer-generation)",
        "(right-generation)",
    ]
    out = write(bodies)
    for number in (5, 6):
        old = f"\n{number} 0 obj".encode()
        offset = out.index(old) + 1
        out = out.replace(old, f"\n{number} 1 obj".encode())
        entry = f"{offset:010d} 0000"
        out = out.replace(f"{entry}0 n".encode(), f"{entry}1 n".encode())
    return out


def content(revision: str, end: int) -> bytes:
    """Return a page's content stream, a line to (`end`, `end`)."""
    return stream("<< ", f"0 0 m {end} {end} l S % {revision}".encode())


def unreachable() -> bytes:
    """Return a file of unreachable objects; an update replaces its content (7.5.6)."""
    bodies: list[str | bytes] = [
        CATALOG,
        "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 200 200] >>",
        "<< /Type /Page /Parent 2 0 R /Contents 4 0 R >>",
        content("old-revision", 1),
        "<< /Note (orphan-dictionary) /Next 6 0 R >>",
        stream("<< ", b"% orphan-stream"),
        "<< /Self 7 0 R /Note (orphan-cycle) >>",
    ]
    out = bytearray(write(bodies))
    prev = out.rindex(b"\nxref\n") + 1
    (offset,) = numbered(out, [(4, content("new-revision", 2))])
    start = len(out)
    out += f"xref\n4 1\n{offset:010d} 00000 n \n".encode()
    out += f"trailer\n<< /Size 8 /Root 1 0 R /Prev {prev} >>\n".encode()
    out += f"startxref\n{start}\n%%EOF\n".encode()
    return bytes(out)


def adler_damaged(strings: list[str]) -> bytes:
    """Return a file whose object stream 5 of objects 2, 3, 7 and 8 fails its Adler-32.

    7 and 8 are `strings`; the checksum's last byte is inverted (RFC 1950, 2.2).
    """
    seven, eight = strings
    page = PAGE.format(200, 200)
    members = [(2, TREE), (3, page), (7, f"({seven})"), (8, f"({eight})" + " " * 300)]
    holder = bytearray(packed(members, " ", 6))
    holder[holder.index(b"\nendstream") - 1] ^= 0xFF
    out = bytearray(V17)
    catalog = "<< /Type /Catalog /Pages 2 0 R /Extra [7 0 R 8 0 R] >>"
    first, container = numbered(out, [(1, catalog), (5, bytes(holder))])
    # Object 4 is free, of generation 0.
    rows = FREE + used(first) + member(5, 0) + member(5, 1) + bytes(7) + used(container)
    return ending(out, rows, member(5, 2) + member(5, 3))


def past_limit() -> bytes:
    """Return a page whose resources, in object stream 7, name 1000 color spaces.

    They decode to over 12 KB (7.5.7, 8.6.6.3).
    """
    spaces = " ".join(f"/C{index} 3 0 R" for index in range(1000))
    page = (
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] "
        "/Resources 4 0 R /Contents 5 0 R >>"
    )
    members = [
        (1, CATALOG),
        (2, "<< /Type /Pages /Kids [6 0 R] /Count 1 >>"),
        (3, "[/Indexed /DeviceRGB 1 <000000ffffff>]"),
        (4, f"<< /ColorSpace << {spaces} >> >>"),
        (6, page),
    ]
    out = bytearray(V17)
    contents = stream("<< ", b"/C0 cs 1 sc 0 0 50 50 re f")
    drawn, container = numbered(out, [(5, contents), (7, packed(members, "\n", 9))])
    rows = FREE + b"".join(member(7, index) for index in range(4)) + used(drawn)
    return ending(out, rows + member(7, 4) + used(container))


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    return {
        "save/generations.pdf": generations(),
        "save/huge-number.pdf": huge_number(),
        "save/huge-size.pdf": sized(500000000, 200, 200),
        "save/object-stream-adler-damaged.pdf": adler_damaged(["A" * 92, ""]),
        "save/object-stream-adler-damaged-late.pdf": adler_damaged(
            ["A" * 1012, "B" * 200]
        ),
        "save/info-direct.pdf": direct_info(),
        "save/packed-resources-past-limit.pdf": past_limit(),
        "save/signed.pdf": signed(),
        "save/small-size.pdf": sized(3, 300, 400),
        "save/streams.pdf": streams(),
        "save/unreachable.pdf": unreachable(),
    }
