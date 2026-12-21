"""Corpus files under repair/ of a damaged header, table, trailer or stream (7.5)."""

import zlib
from collections.abc import Sequence

from document import NOTE, write
from malformed import HTTP
from pdf import BINARY, TRAILER, V17, numbered, objects, packed, stream, table
from xref import FREE, TREE, ending, member, used

CATALOG, PAGES = TREE[:2]
LINE = b"0 0 m 100 100 l S"
# Offset and generation of a table entry, garbled (7.5.4).
GARBLE = b"00#!@x*&?% 0z0q0"


def page(keys: str = "", box: str = "612 792") -> str:
    """Return page 3 of page tree 2, of MediaBox [0 0 `box`] and `keys`."""
    return f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {box}]{keys} >>"


def misstated(body: bytes, length: str) -> bytes:
    """Return stream object `body` with `length` for its /Length key (7.3.8.2)."""
    at = body.index(b"/Length ")
    return body[:at] + length.encode() + body[body.index(b">>\nstream\n", at) :]


# A page of one line: catalog 1, page tree 2, page 3 and its contents 4.
LINED: list[str | bytes] = [
    CATALOG,
    PAGES,
    page(" /Contents 4 0 R"),
    stream("<< ", LINE),
]
UNSIZED: list[str | bytes] = [*LINED[:3], misstated(stream("<< ", LINE), "")]
# Object 4 to misplace, and object 5 after it.
ANSWER = [*TREE[:2], page(), "<< /Answer 42 >>", "<< /Producer (StarlightPDF tests) >>"]
# Annotation 4 on page 3; stream 5 fills 48 KiB, so a rebuild reads what opening did
# not.
ANNOTATED: list[str | bytes] = [
    *TREE[:2],
    page(" /Annots [4 0 R]"),
    NOTE,
    stream("<< ", bytes(3 << 14)),
]


def entry(data: bytes, number: int, text: bytes) -> bytes:
    """Return `data` with `text` over the start of object `number`'s table entry."""
    first = data.index(b"\n", data.index(b"\nxref\n") + len(b"\nxref\n")) + 1
    at = first + 20 * number
    return data[:at] + text + data[at + len(text) :]


def offset_of(data: bytes, number: int) -> bytes:
    """Return object `number`'s offset in `data` as a table entry gives it."""
    header = f"\n{number} 0 obj\n".encode()
    return f"{data.index(header) + 1:010d}".encode()


def startxref(data: bytes, text: bytes) -> bytes:
    """Return `data` with `text` for its last startxref and offset (7.5.5)."""
    at = data.rindex(b"startxref\n")
    return data[:at] + text + data[data.index(b"%%EOF", at) :]


def tableless(data: bytes) -> bytes:
    """Return `data` without its table; startxref then gives the trailer (7.5.4)."""
    start = data.index(b"\nxref\n") + 1
    return data[:start] + data[data.index(b"trailer\n", start) :]


def endobj_missing() -> bytes:
    """Return LINED of no endobj after page 3 (7.3.10)."""
    out = bytearray(V17)
    offsets = objects(out, LINED[:3])
    del out[-len(b"endobj\n") :]
    offsets += numbered(out, [(4, LINED[3])])
    return table(out, offsets, eol=b" \n", trailer=TRAILER)


def long_keyword() -> bytes:
    """Return a file whose older trailer holds a 300-byte keyword (7.2.3, 7.5.6).

    The update after it adds only a table of the free entry.
    """
    junk = "<< /Size {size} /Root 1 0 R /Junk " + "a" * 300 + " >>"
    old = write([CATALOG, PAGES, page()], junk)
    prev = old.index(b"\nxref\n") + 1
    update = "xref\n0 1\n0000000000 65535 f \n"
    update += f"trailer\n<< /Size 4 /Root 1 0 R /Prev {prev} >>\nstartxref\n"
    return old + f"{update}{len(old)}\n%%EOF\n".encode()


def length_wrong_after_open() -> bytes:
    """Return a file whose object stream 4 states Length 29 for 22 bytes (7.3.8.2).

    The table's entry of page 3 is 3 bytes past it (7.5.4).
    """
    bodies: list[str | bytes] = [
        CATALOG,
        PAGES,
        page(box="10 10"),
        misstated(packed([(5, "<< /K 1 >>")], level=9), "/Length 29 "),
    ]
    out = write(bodies, header=V17 + BINARY)
    return entry(out, 3, f"{int(offset_of(out, 3)) + 3:010d}".encode())


def length_wrong_object_stream() -> bytes:
    """Return a file of no table whose object stream 6 states Length 15 for 26 bytes.

    Its one member, object 5, is page 3's graphics state (7.3.8.2, 7.5.7).
    """
    resources = " /Contents 4 0 R /Resources << /ExtGState << /G 5 0 R >> >>"
    out = bytearray(V17 + BINARY)
    contents = stream("<< ", b"/G gs 0 0 10 10 re f")
    objects(out, [CATALOG, PAGES, page(resources, "100 100"), contents])
    state = packed([(5, "<< /CA 0.5 /ca 0.5 >>")])
    numbered(out, [(6, misstated(state, "/Length 15 "))])
    start = len(out)
    out += f"trailer\n{TRAILER.format(size=7)}\nstartxref\n{start}\n%%EOF\n".encode()
    return bytes(out)


def rebuild_late() -> bytes:
    """Return a file whose table names a two-page tree, and a later one-page tree.

    Object 7's dictionary runs into catalog 1 and page tree 2 of one page, found by a
    scan after the table's. Page 3 draws by ExtGState 6, whose table entry gives object
    5's offset, so the first read of it rebuilds the table (7.5.4, 7.7.3.2).
    """
    page = "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200]"
    bodies: list[str | bytes] = [
        CATALOG,
        "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>",
        f"{page} /Resources << /ExtGState << /G 6 0 R >> >> /Contents 5 0 R >>",
        f"{page} >>",
        stream("<< ", b"/G gs 0 0 1 rg 20 20 160 160 re f"),
        "<< /Type /ExtGState /CA 1 >>",
        f"<< /Junk %PDF-1.7\n1 0 obj {CATALOG} endobj\n2 0 obj {PAGES}",
    ]
    out = write(bodies)
    return entry(out, 6, offset_of(out, 5))


def garbled_root() -> bytes:
    """Return a file whose table entry of page tree 2 is garbled (7.5.4).

    Object 4, (table), is defined again after it as (later), which the table does not
    give.
    """
    out = bytearray(V17)
    offsets = objects(out, [CATALOG, PAGES, page(), "(table)"])
    numbered(out, [(4, "(later)")])
    return entry(table(out, offsets, eol=b" \n", trailer=TRAILER), 2, b"garbled!!!")


def old_section_unreadable() -> bytes:
    """Return a file whose newest table leaves out page tree 2; only the older gives it.

    The older is cross-reference stream 5, its data no Flate data; the newest gives
    catalog 1, page 3 and object 4, (table), defined again after it as (later), which
    no section gives (7.5.4, 7.5.6, 7.5.8).
    """
    out = bytearray(V17)
    catalog, _, leaf, kept = objects(out, [CATALOG, PAGES, page(), "(table)"])
    numbered(out, [(4, "(later)")])
    keys = "<< /Type /XRef /Size 6 /W [1 4 1] /Index [2 1] /Filter /FlateDecode "
    (older,) = numbered(out, [(5, stream(keys, b"garbage!!"))])
    start = len(out)
    rows = "".join(f"{offset:010d} 00000 n \n" for offset in (catalog, leaf, kept))
    out += f"xref\n0 2\n0000000000 65535 f \n{rows[:20]}3 2\n{rows[20:]}".encode()
    out += f"trailer\n<< /Size 6 /Root 1 0 R /Prev {older} >>\n".encode()
    return bytes(out + f"startxref\n{start}\n%%EOF\n".encode())


def old_section_cut(refs: int = 200, rows: int = 800_000) -> bytes:
    """Return a page of `refs` graphics states that no object defines, then a red fill.

    Only the older section, cross-reference stream 5 of `rows` free entries, names
    them; its Flate data is cut 6 bytes short (7.4.4, 7.5.4, 7.5.8).
    """
    names = range(refs)
    states = " ".join(f"/G{i} {10 + i} 0 R" for i in names)
    content = " ".join(f"/G{i} gs" for i in names) + " 1 0 0 rg 0 0 20 20 re f"
    keys = f"/MediaBox [0 0 20 20] /Resources << /ExtGState << {states} >> >>"
    out = bytearray(V17)
    offsets = objects(
        out,
        [
            CATALOG,
            PAGES,
            f"<< /Type /Page /Parent 2 0 R {keys} /Contents 4 0 R >>",
            stream("<< ", content.encode()),
        ],
    )
    keys = f"<< /Type /XRef /Size {rows} /W [1 2 0] /Index [0 {rows}] "
    data = zlib.compress(bytes(3 * rows), 9)[:-6]
    (older,) = numbered(out, [(5, stream(keys + "/Filter /FlateDecode ", data))])
    trailer = "<< /Size {size} /Root 1 0 R /Prev " + f"{older} >>"
    return table(out, offsets, eol=b" \n", trailer=trailer)


def catalog_stream(marker: str, number: int, other: str) -> bytes:
    """Return an object stream of catalog 1, marked `marker`, and object `number`."""
    catalog = f"<< /Type /Catalog /Pages 2 0 R /Marker ({marker}) >>"
    return packed([(1, catalog), (number, other)], " ")


def replaced() -> bytes:
    """Return a file of object stream 5 defined twice, the later under (new) (7.5.7).

    The cross-reference stream gives the first, object 3's offset for page tree 2,
    object 4 as free and object 7 as the first's member 1, which is object 4; a rebuild
    keeps every entry but page tree 2's (7.5.4).
    """
    out = bytearray(V17)
    first, _, misplaced, _ = numbered(
        out,
        [
            (5, catalog_stream("old", 4, "(four)")),
            (2, PAGES),
            (3, page()),
            (5, catalog_stream("new", 7, "(seven)")),
        ],
    )
    deleted = b"\0" * 6 + b"\1"
    rows = FREE + member(5, 0) + used(misplaced) * 2 + deleted + used(first)
    return ending(out, rows, member(5, 1))


def false_matches() -> bytes:
    """Return a file of no table, its trailer before objects 6 and 7 (7.5.4).

    Stream 5 names /ObjStm but not as its Type (7.5.7), object 6 /XRef (7.5.8.2), and
    string 7 holds `4 0 objx`.
    """
    out = bytearray(b"%PDF-2.0\n")
    data = stream("<< /Type /Data /Kind /ObjStm /N 1 /First 4 ", b"9 0 (x)")
    objects(out, [CATALOG, PAGES, page(), "(real)", data])
    out += b"trailer\n<< /Root 1 0 R >>\n"
    numbered(out, [(6, "<< /Kind /XRef /Root 2 0 R >>"), (7, "( 4 0 objx )")])
    out += b"%%EOF\n"
    return bytes(out)


def deep() -> bytes:
    """Return a file whose cross-reference stream's /Deep nests 300 arrays (7.5.8).

    A trailer follows it, and the objects before it are right.
    """
    out = bytearray(b"%PDF-2.0\n")
    contents = stream("<< ", b"1 0 0 rg 0 0 100 100 re f")
    tree: list[str | bytes] = [
        CATALOG,
        PAGES,
        page(" /Contents 4 0 R", "100 100"),
        contents,
    ]
    data = ending(out, FREE + b"".join(map(used, objects(out, tree))))
    head, end, rows = data.rpartition(b" >>\nstream\n")
    nested = f" /Deep {'[' * 300}{']' * 300}".encode()
    trailer = b"\ntrailer\n<< /Root 1 0 R /Size 6 >>\nstartxref"
    return (head + nested + end + rows).replace(b"\nstartxref", trailer)


def generation_wide() -> bytes:
    """Return a file whose stream 6 of /W [1 4 4] gives annotation 4 generation 65536.

    Past 65535 (7.5.8.3).
    """
    out = bytearray(b"%PDF-2.0\n")
    offsets = objects(out, ANNOTATED)
    start = len(out)

    def row(kind: int, offset: int, generation: int) -> bytes:
        return bytes([kind]) + offset.to_bytes(4, "big") + generation.to_bytes(4, "big")

    rows = [row(0, 0, 65535), *(row(1, at, 0) for at in offsets), row(1, start, 0)]
    rows[4] = row(1, offsets[3], 1 << 16)
    keys = "<< /Type /XRef /Size 7 /W [1 4 4] /Root 1 0 R "
    numbered(out, [(6, stream(keys, b"".join(rows)))])
    out += f"startxref\n{start}\n%%EOF\n".encode()
    return bytes(out)


def stream_startxref_wrong() -> bytes:
    """Return a file whose only cross-reference data is stream 4, and startxref 123.

    123 is within page 3 (7.5.5).
    """
    out = bytearray(b"%PDF-2.0\n")
    rows = FREE + b"".join(map(used, objects(out, [CATALOG, PAGES, page()])))
    return startxref(ending(out, rows), b"startxref\n123\n")


EMPTY = "<< /Type /Pages /Kids [] /Count 0 >>"
ROOTED = b"trailer << /Root 1 0 R >>\n"
# Object 5's stream of Length 4, endobj where endstream should be (7.3.8.1).
ENDLESS = b"<< /Length 4 >> stream\nDATA"


def scanned(body: bytes, end: bytes = ROOTED, tree: Sequence[str] = TREE) -> bytes:
    """Return a file of no xref: objects 1 on of `tree`, `body`, `end` (7.5.4)."""
    out = bytearray(b"%PDF-2.0\n")
    objects(out, tree)
    return bytes(out + body + end)


def emptied(body: bytes, end: bytes = ROOTED) -> bytes:
    """Return a file of no xref: catalog 1, empty page tree 2, `body` and `end`."""
    return scanned(body, end, [CATALOG, EMPTY])


MEMBERS = b"4 0 5 52 << /Type /Page /Parent 2 0 R /MediaBox [0 0 1 1] >> (five)"


def held(keys: bytes) -> bytes:
    """Return a file of no xref or trailer: `MEMBERS` in stream 3 of `keys` (7.5.7)."""
    return scanned(
        b"3 0 obj << /Type /ObjStm /N 2 /First 9 "
        + keys
        + f" /Length {len(MEMBERS)} >> stream\n".encode()
        + MEMBERS
        + b"\nendstream endobj\n",
        b"",
        [CATALOG, "<< /Type /Pages /Kids [4 0 R] /Count 1 >>"],
    )


def object_streams(count: int, padding: int) -> bytes:
    """Return a page, `padding` spaces, then `count` object streams; no xref, trailer.

    Each holds one member; a catalog search reads each stream (7.5.4, 7.5.7).
    """
    out = bytearray()
    numbered(
        out,
        [
            (4, stream("<< ", b" " * padding)),
            *((n, packed([(n + 1, "0")])) for n in range(5, 5 + 2 * count, 2)),
        ],
    )
    return scanned(bytes(out), b"")


def endless_with_table(endless: bytes = ENDLESS) -> bytes:
    """Return `endless` as object 3 before (lost) and stream 5, with a usable table."""
    out = bytearray(V17)
    bodies: list[str | bytes] = [
        CATALOG,
        EMPTY,
        endless,
        "(lost)",
        stream("<< ", b"abc"),
    ]
    return table(out, objects(out, bodies), eol=b" \n", trailer=TRAILER)


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    lined = write(LINED)
    answer = write(ANSWER)
    annotated = write(ANNOTATED)
    return {
        # Offsets count from the first byte, 33 before %PDF- (7.5.2).
        "repair/leading-bytes.pdf": write(LINED, header=HTTP + V17),
        # So, and stream 4 has no Length (7.3.8.2).
        "repair/two-faults.pdf": write(UNSIZED, header=HTTP + V17),
        "repair/length-wrong.pdf": write(
            [*LINED[:3], misstated(stream("<< ", LINE), "/Length 5 ")]
        ),
        "repair/length-missing.pdf": write(UNSIZED),
        "repair/endobj-missing.pdf": endobj_missing(),
        # 257 is within object 4.
        "repair/startxref-wrong.pdf": startxref(lined, b"startxref\n257\n"),
        "repair/startxref-missing.pdf": startxref(lined, b""),
        "repair/xref-damaged.pdf": entry(entry(lined, 3, GARBLE), 4, GARBLE),
        "repair/xref-missing.pdf": tableless(lined),
        # Each the table's entry of object 4, mid-subsection (7.5.4).
        "repair/xref-entry-garbled.pdf": entry(answer, 4, b"garbled!!!"),
        "repair/xref-entry-garbled-root.pdf": garbled_root(),
        "repair/xref-section-old-unreadable.pdf": old_section_unreadable(),
        "repair/xref-section-old-cut-render.pdf": old_section_cut(),
        "repair/xref-entry-wrong.pdf": entry(answer, 4, offset_of(answer, 3)),
        # So, of annotation 4 on page 3.
        "repair/xref-entry-wrong-annotation.pdf": entry(
            annotated, 4, offset_of(annotated, 3)
        ),
        "repair/trailer-long-keyword.pdf": long_keyword(),
        "repair/object-stream-length-wrong.pdf": length_wrong_object_stream(),
        "repair/object-stream-length-wrong-after-open.pdf": length_wrong_after_open(),
        "repair/object-stream-replaced.pdf": replaced(),
        "repair/rebuild-late-keeps-tree.pdf": rebuild_late(),
        "repair/scan-false-matches.pdf": false_matches(),
        "repair/xref-stream-deep.pdf": deep(),
        "repair/xref-stream-startxref-wrong.pdf": stream_startxref_wrong(),
        "repair/xref-stream-generation-wide.pdf": generation_wide(),
        "repair/endstream-missing.pdf": emptied(
            b"5 0 obj " + ENDLESS + b"\nendobj\n8 0 obj (lost) endobj\n"
            b"9 0 obj << /Length 3 >> stream\nabc\nendstream endobj\n"
        ),
        "repair/endstream-missing-with-table.pdf": endless_with_table(),
        # So, and spaces after stream (7.3.8.1): two deviations of one clause.
        "repair/endstream-missing-keyword-space.pdf": endless_with_table(
            ENDLESS.replace(b"stream\n", b"stream \n")
        ),
        # Stream 5's Length ends right before endobj in 6's data, past its endstream.
        "repair/endstream-before-length.pdf": emptied(
            b"5 0 obj << /Length 55 >> stream\nXY\nendstream endobj\n"
            b"6 0 obj << /Length 33 >> stream\nABC\nendobj\n7 0 obj (fake) endobj\n"
            b"\nendstream endobj\n"
        ),
        # Data of 25 bytes: 10 at 0, 11 at 7 (7.5.7).
        "repair/object-stream-dictionary-holds-header.pdf": emptied(
            b"5 0 obj << /Type /ObjStm /N 2 /First 10 /Note (see 3 0 obj) /Length 25 >>"
            b" stream\n10 0 11 7 (ten)  (eleven)\nendstream endobj\n"
        ),
        "repair/trailer-before-xref-names.pdf": emptied(
            b"9 0 obj << /Title (Real) >> endobj\n",
            b"trailer << /Root 1 0 R /Info 9 0 R >>\n20 0 obj ["
            + b" ".join([b"/XRef"] * 16)
            + b"] endobj\n",
        ),
        "repair/object-redefined-200-times.pdf": emptied(
            b"".join(f"5 0 obj ({n}) endobj\n".encode() for n in range(1, 201))
        ),
        # Object stream 10, before the higher offsets of the lower number 5.
        "repair/object-stream-before-redefinitions.pdf": emptied(
            b"10 0 obj << /Type /ObjStm /N 1 /First 5 /Length 13 >>"
            b" stream\n11 0 (eleven)\nendstream endobj\n"
            + b"".join(f"5 0 obj ({n}) endobj\n".encode() for n in range(1, 201))
        ),
        "repair/objects-101.pdf": emptied(
            b"".join(f"{n} 0 obj ({n}) endobj\n".encode() for n in range(3, 102))
        ),
        "repair/object-stream-unreadable.pdf": emptied(
            b"5 0 obj << /Type /ObjStm /N 1 /First 5 /Filter /FlateDecode /Length 8 >>"
            b" stream\nzzzzzzzz\nendstream endobj\n"
        ),
        "repair/no-trailer-object-streams-1500.pdf": object_streams(1500, 150000),
        "repair/no-trailer-info.pdf": scanned(
            b"4 0 obj << /Title (Kept) /Producer (Maker) >> endobj\n", b""
        ),
        # The later in the file, of the lower number.
        "repair/no-trailer-two-infos.pdf": scanned(
            b"5 0 obj << /Title (Earlier) /Producer (Maker) >> endobj\n"
            b"4 0 obj << /Title (Later) /Creator (Maker) >> endobj\n",
            b"",
        ),
        "repair/no-trailer-info-typed.pdf": scanned(
            b"4 0 obj << /Type /Note /Title (Typed) /Producer (Maker) >> endobj\n", b""
        ),
        "repair/no-trailer-info-no-producer.pdf": scanned(
            b"4 0 obj << /Title (Plain) >> endobj\n", b""
        ),
        # A stream, so no encryption dictionary, though of a name Filter and U (7.6.1).
        "repair/stream-like-encryption-no-trailer.pdf": scanned(
            b"4 0 obj << /Filter /ASCIIHexDecode /U (x) /Length 3 >>"
            b" stream\n41>\nendstream endobj\n",
            b"",
        ),
        "repair/trailer-without-info.pdf": scanned(
            b"4 0 obj << /Title (Body) /Producer (Maker) >> endobj\n"
        ),
        # A string of 4 KiB (7.3.4.2).
        "repair/object-stream-over-budget.pdf": held(
            b"/DecodeParms (" + b"A" * 4096 + b")"
        ),
        # Its data no Flate data (7.4.4).
        "repair/object-stream-not-flate.pdf": held(b"/Filter /FlateDecode"),
        # Cross-reference stream 9 of no entries and a 100-byte name: its trailer
        # (7.5.8).
        "repair/trailer-over-budget.pdf": emptied(
            b"8 0 obj << /Title (New) /Producer (P) >> endobj\n"
            b"9 0 obj << /Type /XRef /Size 10 /W [1 1 1] /Index [0 0] /Root 1 0 R"
            b" /Info 8 0 R /" + b"A" * 100 + b" 1 /Length 0 >> stream\n"
            b"\nendstream endobj\n",
            b"",
        ),
        # Two trailers, the later's direct Root holding a 4,000-byte string (7.5.5).
        "repair/trailer-root-over-budget.pdf": V17
        + f"1 0 obj {CATALOG} endobj\n2 0 obj {EMPTY} endobj\n".encode()
        + b"7 0 obj << /Title (Old) >> endobj\n"
        b"trailer << /Root 1 0 R /Info 7 0 R >>\n"
        b"8 0 obj << /Title (New) >> endobj\n"
        b"trailer << /Info 8 0 R /Root << /Type /Catalog /Pages 2 0 R /X ("
        + b"A" * 4000
        + b") >> >>\n%%EOF\n",
    }
