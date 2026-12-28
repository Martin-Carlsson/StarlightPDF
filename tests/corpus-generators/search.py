"""Corpus files of tests/corpus/search, text to search, and seeds of fuzz target search.

Unless noted, a 200 by 200 page shows text at 20, 100 in 10 points, each code 500
wide and its font 0.8 em above the baseline and 0.2 em below, so each character is
5 wide, 10 high and its top at 92 from the page's top.

A seed, search/seed-*.bin, is a line of options and a query, then page content or a
whole file: options are `-` or letters, c case_sensitive, w whole_words, r regex,
then `=` and a comma list of pages if any.
"""

from blocks import CATALOG, lines, sans, single, to_unicode
from pdf import stream, write
from redact import PAIR, SANS, type0


def page(contents: int, fonts: str) -> str:
    """Return a 200 by 200 page of content object `contents` and fonts `fonts`."""
    return (
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] "
        f"/Resources << /Font << {fonts} >> >> /Contents {contents} 0 R >>"
    )


def pages() -> bytes:
    """Return two pages: A at 20, 50 then at 20, 150, and A at 20, 100."""
    first = b"BT /F 10 Tf 20 50 Td (A) Tj ET BT /F 10 Tf 20 150 Td (A) Tj ET"
    return write(
        [
            CATALOG,
            PAIR,
            page(5, "/F 7 0 R"),
            page(6, "/F 7 0 R"),
            stream("<< ", first),
            stream("<< ", b"BT /F 10 Tf 20 100 Td (A) Tj ET"),
            sans(65, 65, descriptor=8),
            SANS,
        ]
    )


def second_fails() -> bytes:
    """Return two pages: A at 20, 100, then text in an Identity-V font."""
    return write(
        [
            CATALOG,
            PAIR,
            page(10, "/F 12 0 R"),
            page(11, "/G 5 0 R"),
            # Objects 5 to 9.
            *type0("Identity-V", embedded=True),
            stream("<< ", b"BT /F 10 Tf 20 100 Td (A) Tj ET"),
            stream("<< ", b"BT /G 10 Tf 20 100 Td <0041> Tj ET"),
            sans(65, 65, descriptor=13),
            SANS,
        ]
    )


def ligature() -> bytes:
    """Return `mapped` of U+FB01."""
    return mapped("FB01")


def mapped(value: str) -> bytes:
    """Return a page showing o, B, c, e, ToUnicode mapping B to U+`value`."""
    return single(
        "/MediaBox [0 0 200 200] /Resources << /Font << /F 5 0 R >> >>",
        b"BT /F 10 Tf 20 100 Td (oBce) Tj ET",
        sans(66, 111, "/ToUnicode 7 0 R "),
        SANS,
        stream("<< ", to_unicode(f"<42> <{value}>", last="FF")),
    )


def seeds(file: bytes) -> dict[str, bytes]:
    """Return each seed's name and bytes; `file` is a whole file to search."""
    words = b"BT /F 10 Tf 20 100 Td (Ada Lovelace) Tj 0 -12 Td (ADAM ada) Tj ET"
    text = b"BT /F 10 Tf 20 100 Td (Ada) Tj ET"
    two = b"BT /F 10 Tf 20 150 Td (AB) Tj ET BT /F 10 Tf 20 135 Td (CD) Tj ET"
    # 64 lines of 64 A in 2 points, each line a word.
    many = b"BT /F 2 Tf 3 TL 10 195 Td" + (b" (" + b"A" * 64 + b") '") * 64 + b" ET"
    return {
        "plain": b"- Ada\n" + words,
        "case": b"c ada\n" + words,
        "words": b"w Ada\n" + words,
        "regex": b"r A.a\n" + words,
        "empty-match": b"r x*\n" + words,
        "pages": b"r=1,0,1 L.*e\n" + words,
        "no-pages": b"= Ada\n" + words,
        "lines": b"- B C\n" + two,
        "invalid": b"r (\n" + words,
        # Compiles to about 830 KiB, under the 1 MiB limit, and never matches.
        "costly-size": b"r .{2000}Z\n" + many,
        # Alive to the end from each word start, so each restart scans the rest.
        "costly-words": b"rw (?:A| )+Z|A\n" + many,
        "file": b"- fi\n" + file,
        # 2000 capture groups, whose matching cache size_limit does not bound.
        "groups": b"r " + b"()" * 2000 + b"\n" + text,
    }


def files() -> dict[str, bytes]:
    """Return each file's path under tests/corpus and its bytes."""
    found = ligature()
    return {
        "search/ada.pdf": single(
            "/MediaBox [0 0 200 200] /Resources << /Font << /F 5 0 R >> >>",
            b"BT /F 10 Tf 20 100 Td (Ada \\311) Tj ET",
            sans(32, 201, "/Encoding /WinAnsiEncoding "),
            SANS,
        ),
        "search/whole.pdf": single(
            "/MediaBox [0 0 200 200] /Resources << /Font << /F 5 0 R >> >>",
            b"BT /F 10 Tf 20 100 Td (Adam Ada) Tj ET",
            sans(32, 109),
            SANS,
        ),
        "search/ligature.pdf": found,
        # Unicode 16.0 leaves U+209D unassigned.
        "search/unassigned.pdf": mapped("209D"),
        "search/pages.pdf": pages(),
        "search/second-page-fails.pdf": second_fails(),
        # AB over CD, 15 lower.
        "search/two-lines.pdf": lines((10, 20, 150, "AB"), (10, 20, 135, "CD")),
        **{f"search/seed-{name}.bin": data for name, data in seeds(found).items()},
    }
