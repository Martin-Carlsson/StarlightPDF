"""Corpus files of interactive forms: fields read, filled and deleted.

ISO 32000-2:2020, 12.5.5, 12.7.3, 12.7.4, 12.7.5 and 12.7.9.

Text appearances use SLBox, an embedded Type 1 font whose letters, digits and é are
squares: each advances 1000 and fills 100 to 900 across and 0 to 800 up, in units of
1/1000 em; its space is empty and it has no other glyph. Old appearances are green
blocks; a button's on state is green, its off state red.
"""

from pdf import flate, stream, write
from redact import encrypt

# Glyphs of SLBox but the space, by name.
LETTERS = [chr(code) for code in range(ord("A"), ord("Z") + 1)]
LETTERS += [chr(code) for code in range(ord("a"), ord("z") + 1)]
DIGITS = ["zero", "one", "two", "three", "four"]
DIGITS += ["five", "six", "seven", "eight", "nine"]
FILLED = [*DIGITS, *LETTERS, "eacute"]
# Its WinAnsiEncoding codes (D.2).
FIRST, LAST = 32, 233
# Charstrings (Adobe Type 1 Font Format 6): 100 1000 hsbw, a square, endchar.
SQUARE = b"\xef\xfa\x7c\x0d\x8b\x04\xf9\xb4\x06\xf9\xb4\x07\xfd\xb4\x06\x09\x0e"
# 0 1000 hsbw endchar.
EMPTY = b"\x8b\xfa\x7c\x0d\x0e"
# The form's default appearance: SLBox, 20 points, red.
DA = "/DA (/Box 20 Tf 1 0 0 rg)"
TX = "/FT /Tx"
BTN = "/FT /Btn"
CH = "/FT /Ch"
# Field flags (12.7.4.1, 12.7.5).
READ_ONLY, REQUIRED = 1, 2
MULTILINE = 1 << 12
RADIO, PUSHBUTTON = 1 << 15, 1 << 16
COMBO, EDIT, MULTI_SELECT = 1 << 17, 1 << 18, 1 << 21
COMB, RICH_TEXT = 1 << 24, 1 << 25
UNISON = 1 << 25
XDP = b'<xdp:xdp xmlns:xdp="http://ns.adobe.com/xdp/"/>'


class Objects:
    """Numbered objects, 1 on, each given its number before its body."""

    def __init__(self) -> None:
        """Start with none."""
        self.bodies: dict[int, str | bytes] = {}
        self.count = 0

    def new(self) -> int:
        """Return the next number."""
        self.count += 1
        return self.count

    def put(self, number: int, body: str | bytes) -> int:
        """Give object `number` `body`; return `number`."""
        self.bodies[number] = body
        return number

    def add(self, body: str | bytes) -> int:
        """Return the number of a new object of `body`."""
        return self.put(self.new(), body)

    def file(self) -> bytes:
        """Return a PDF 2.0 file of the objects."""
        return write([self.bodies[number] for number in range(1, self.count + 1)])


class Form:
    """A document's catalog, pages and interactive form dictionary (7.7.2, 12.7.3)."""

    def __init__(self, objects: Objects, pages: int) -> None:
        """Give the catalog 1, the root 2, then `pages` pages, then the form."""
        self.objects = objects
        objects.put(objects.new(), "")
        objects.put(objects.new(), "")
        self.pages = [objects.new() for _ in range(pages)]
        self.number = objects.new()
        self.annots: dict[int, list[int]] = {page: [] for page in self.pages}

    def on(self, page: int, body: str) -> int:
        """Add annotation `body` to page object `page`; return its number."""
        number = self.objects.add(body)
        self.annots[page].append(number)
        return number

    def finish(self, entries: str, pages: list[str]) -> bytes:
        """Return the file: the form of `entries`, each page of its `pages` entries."""
        objects = self.objects
        objects.put(1, f"<< /Type /Catalog /Pages 2 0 R /AcroForm {self.number} 0 R >>")
        objects.put(
            2, f"<< /Type /Pages /Kids [{refs(self.pages)}] /Count {len(self.pages)} >>"
        )
        for page, own in zip(self.pages, pages, strict=True):
            listed = self.annots[page]
            annots = f" /Annots [{refs(listed)}]" if listed else ""
            objects.put(page, f"<< /Type /Page /Parent 2 0 R {own}{annots} >>")
        objects.put(self.number, f"<< {entries} >>")
        return objects.file()


def box(width: int, height: int) -> str:
    """Return a MediaBox entry of `width` by `height` (7.7.3.3)."""
    return f"/MediaBox [0 0 {width} {height}]"


def refs(numbers: list[int]) -> str:
    """Return references to the objects `numbers`."""
    return " ".join(f"{number} 0 R" for number in numbers)


def program(name: str, glyph: bytes) -> bytes:
    """Return font file `name`, each letter `glyph` (Adobe Type 1 Font Format 7.1)."""
    clear = (
        f"%!PS-AdobeFont-1.0: {name} 001\n12 dict begin\n".encode()
        + f"/FontName /{name} def\n".encode()
        + b"/PaintType 0 def\n/FontType 1 def\n"
        b"/FontMatrix [0.001 0 0 0.001 0 0] readonly def\n"
        b"/Encoding StandardEncoding def\n/FontBBox {0 0 1000 1000} readonly def\n"
        b"currentdict end\ncurrentfile eexec\n"
    )
    glyphs = [(".notdef", EMPTY), ("space", EMPTY)]
    glyphs += [(letter, glyph) for letter in FILLED]
    strings = b""
    for letter, charstring in glyphs:
        coded = encrypt(b"\0\0\0\0" + charstring, 4330)
        strings += f"/{letter} {len(coded)} RD ".encode() + coded + b" ND\n"
    private = (
        b"\0\0\0\0dup /Private 9 dict dup begin\n"
        b"/RD{string currentfile exch readstring pop}executeonly def\n"
        b"/ND{noaccess def}executeonly def\n/NP{noaccess put}executeonly def\n"
        b"/BlueValues [] def\n/MinFeature{16 16} def\n/password 5839 def\n"
        b"/lenIV 4 def\n2 index /CharStrings "
        + f"{len(glyphs)} dict dup begin\n".encode()
        + strings
        + b"end\nend\nreadonly put\nnoaccess put\n"
        b"dup/FontName get exch definefont pop\nmark currentfile closefile\n"
    )
    hexed = encrypt(private, 55665).hex()
    lines = "".join(hexed[i : i + 64] + "\n" for i in range(0, len(hexed), 64))
    zeros = "\n" + ("0" * 64 + "\n") * 8 + "cleartomark\n"
    return stream(
        f"<< /Length1 {len(clear)} /Length2 {len(lines)} /Length3 {len(zeros)} ",
        clear + lines.encode() + zeros.encode(),
    )


def font(objects: Objects, name: str = "SLBox", glyph: bytes = SQUARE) -> int:
    """Add font `name`, each letter `glyph`, WinAnsiEncoding, embedded (9.6.2).

    Return its number.
    """
    number, descriptor, file = objects.new(), objects.new(), objects.new()
    widths = " ".join(["1000"] * (LAST - FIRST + 1))
    objects.put(
        number,
        f"<< /Type /Font /Subtype /Type1 /BaseFont /{name} /FirstChar {FIRST} "
        f"/LastChar {LAST} /Widths [{widths}] /Encoding /WinAnsiEncoding "
        f"/FontDescriptor {descriptor} 0 R >>",
    )
    objects.put(
        descriptor,
        f"<< /Type /FontDescriptor /FontName /{name} /Flags 32 /FontBBox [0 0 1000 "
        "1000] /ItalicAngle 0 /Ascent 800 /Descent 0 /CapHeight 800 /StemV 80 "
        f"/FontFile {file} 0 R >>",
    )
    objects.put(file, program(name, glyph))
    return number


def resources(objects: Objects, extra: str = "") -> str:
    """Return a form's DA and DR of SLBox as /Box, and `extra` fonts (12.7.3)."""
    return f"{DA} /DR << /Font << /Box {font(objects)} 0 R{extra} >> >>"


def painted(objects: Objects, data: str, width: int, height: int) -> int:
    """Add a form XObject drawing `data` over `width` by `height` (8.10)."""
    return objects.add(
        stream(
            f"<< /Type /XObject /Subtype /Form /BBox [0 0 {width} {height}] "
            "/Resources << >> ",
            data.encode(),
        )
    )


def block(objects: Objects, width: int, height: int) -> int:
    """Add a green block of `width` by `height`: an old appearance."""
    return painted(objects, f"0 1 0 rg 0 0 {width} {height} re f", width, height)


def widget(rect: str, rest: str) -> str:
    """Return a printed widget annotation at `rect` of entries `rest` (12.5.6.19)."""
    return f"<< /Type /Annot /Subtype /Widget /Rect [{rect}] /F 4 {rest} >>"


def shows(number: int) -> str:
    """Return an AP entry whose normal appearance is object `number` (12.5.5)."""
    return f"/AP << /N {number} 0 R >>"


def states(on: str, green: int, red: int) -> str:
    """Return AP of normal states `on`, `green`, and Off, `red` (12.7.5.2.3)."""
    return f"/AP << /N << /{on} {green} 0 R /Off {red} 0 R >> >>"


def script(code: str) -> str:
    """Return a JavaScript action of `code`, a literal string's body (12.6.4.17)."""
    return f"<< /S /JavaScript /JS ({code}) >>"


def utf16(value: str) -> str:
    """Return `value` as a UTF-16BE text string with its byte order mark (7.9.2.2)."""
    return "<FEFF" + value.encode("utf-16-be").hex().upper() + ">"


def text() -> bytes:
    """Return text fields over old green appearances, the form's DA red at 20 points.

    Page 1, 200 by 400: Left, Centre and Right (Q 0 to 2), 160 by 40 at y 340, 290
    and 240; Auto, its own DA blue at size 0, 160 by 60 at y 160; Multi, multiline,
    160 by 80 at y 60; each at x 20. Page 2: Two's widgets, 160 by 40, at y 340 and
    240; Short, MaxLen 3, at y 140; Limited, MaxLen 2, whose kid `kid` is at y 40.
    """
    objects = Objects()
    doc = Form(objects, 2)
    first, second = doc.pages
    entries = resources(objects)
    old40, old60, old80 = (block(objects, 160, height) for height in (40, 60, 80))
    left = doc.on(
        first, widget("20 340 180 380", f"{TX} /T (Left) /V (Z) {shows(old40)}")
    )
    centre = doc.on(
        first, widget("20 290 180 330", f"{TX} /T (Centre) /Q 1 /V (Z) {shows(old40)}")
    )
    right = doc.on(
        first, widget("20 240 180 280", f"{TX} /T (Right) /Q 2 /V (Z) {shows(old40)}")
    )
    auto = doc.on(
        first,
        widget(
            "20 160 180 220",
            f"{TX} /T (Auto) /DA (/Box 0 Tf 0 0 1 rg) /V (Z) {shows(old60)}",
        ),
    )
    multi = doc.on(
        first,
        widget(
            "20 60 180 140", f"{TX} /T (Multi) /Ff {MULTILINE} /V () {shows(old80)}"
        ),
    )
    two = objects.new()
    kids = [
        doc.on(second, widget(rect, f"/Parent {two} 0 R {shows(old40)}"))
        for rect in ("20 340 180 380", "20 240 180 280")
    ]
    objects.put(two, f"<< {TX} /T (Two) /V (Z) /Kids [{refs(kids)}] >>")
    short = doc.on(
        second,
        widget("20 140 180 180", f"{TX} /T (Short) /MaxLen 3 /V () {shows(old40)}"),
    )
    limited = objects.new()
    kid = doc.on(
        second, widget("20 40 180 80", f"/Parent {limited} 0 R /T (kid) {shows(old40)}")
    )
    objects.put(limited, f"<< {TX} /T (Limited) /MaxLen 2 /Kids [{kid} 0 R] >>")
    fields = [left, centre, right, auto, multi, two, short, limited]
    return doc.finish(f"/Fields [{refs(fields)}] {entries}", [box(200, 400)] * 2)


def buttons() -> bytes:
    """Return a checkbox, a radio group and a checkbox that is on, 200 by 200.

    Agree, off, on state Agreed: widgets at 20 150 and 20 100. Size, radio, M on:
    buttons S, M and L at 100 150, 100 100 and 100 50. Done, on state Yes, on: at
    20 50. Each widget is 40 square.
    """
    objects = Objects()
    doc = Form(objects, 1)
    (page,) = doc.pages
    green = painted(objects, "0 1 0 rg 0 0 40 40 re f", 40, 40)
    red = painted(objects, "1 0 0 rg 0 0 40 40 re f", 40, 40)
    agree = objects.new()
    agreed = [
        doc.on(
            page,
            widget(
                f"20 {y} 60 {y + 40}",
                f"/Parent {agree} 0 R /AS /Off {states('Agreed', green, red)}",
            ),
        )
        for y in (150, 100)
    ]
    objects.put(agree, f"<< {BTN} /T (Agree) /V /Off /Kids [{refs(agreed)}] >>")
    size = objects.new()
    sized = [
        doc.on(
            page,
            widget(
                f"100 {y} 140 {y + 40}",
                f"/Parent {size} 0 R /AS /{'M' if on == 'M' else 'Off'} "
                + states(on, green, red),
            ),
        )
        for on, y in (("S", 150), ("M", 100), ("L", 50))
    ]
    objects.put(size, f"<< {BTN} /Ff {RADIO} /T (Size) /V /M /Kids [{refs(sized)}] >>")
    done = doc.on(
        page,
        widget(
            "20 50 60 90",
            f"{BTN} /T (Done) /V /Yes /AS /Yes {states('Yes', green, red)}",
        ),
    )
    return doc.finish(f"/Fields [{refs([agree, size, done])}]", [box(200, 200)])


def on_states() -> bytes:
    """Return button fields, off, 200 by 200, each widget 40 square (12.7.5.2).

    Plan, radio buttons in unison of on states 1, 0 and 1, their Opt Plus, Basic and
    Plus, at 100 150, 100 100 and 100 50. Checkboxes at x 20: Escaped, on state
    Café (#) in UTF-8, at y 150; Latin, on state Jä in ISO Latin-1, at y 100; Bare,
    with only Off, at y 50; Loop, its AP a reference to itself (7.3.10), at y 0.
    """
    objects = Objects()
    doc = Form(objects, 1)
    (page,) = doc.pages
    green = painted(objects, "0 1 0 rg 0 0 40 40 re f", 40, 40)
    red = painted(objects, "1 0 0 rg 0 0 40 40 re f", 40, 40)
    plan = objects.new()
    kids = [
        doc.on(
            page,
            widget(
                f"100 {y} 140 {y + 40}",
                f"/Parent {plan} 0 R /AS /Off {states(on, green, red)}",
            ),
        )
        for on, y in (("1", 150), ("0", 100), ("1", 50))
    ]
    objects.put(
        plan,
        f"<< {BTN} /Ff {RADIO | UNISON} /T (Plan) /Opt [(Plus) (Basic) (Plus)] "
        f"/V /Off /Kids [{refs(kids)}] >>",
    )
    itself = objects.new()
    objects.put(itself, f"{itself} 0 R")
    rest = [
        ("Escaped", 150, states("Caf#C3#A9#20#28#23#29", green, red)),
        ("Latin", 100, states("J#E4", green, red)),
        ("Bare", 50, f"/AP << /N << /Off {red} 0 R >> >>"),
        ("Loop", 0, f"/AP {itself} 0 R"),
    ]
    fields = [
        doc.on(
            page,
            widget(
                f"20 {y} 60 {y + 40}", f"{BTN} /T ({name}) /V /Off /AS /Off {shown}"
            ),
        )
        for name, y, shown in rest
    ]
    return doc.finish(f"/Fields [{refs([plan, *fields])}]", [box(200, 200)])


def many_states() -> bytes:
    """Return Size, a radio group, off, that lists its one widget 20,000 times.

    The widget's normal appearances are Off and the on states 0 to 19999; read once per
    listing, they are 400 million (12.7.5.2.4).
    """
    objects = Objects()
    doc = Form(objects, 1)
    (page,) = doc.pages
    red = painted(objects, "1 0 0 rg 0 0 40 40 re f", 40, 40)
    names = "".join(f"/{state} {red} 0 R" for state in range(20_000))
    normal = objects.add(f"<< /Off {red} 0 R{names} >>")
    size = objects.new()
    kid = doc.on(
        page,
        widget("20 150 60 190", f"/Parent {size} 0 R /AS /Off {shows(normal)}"),
    )
    kids = refs([kid] * 20_000)
    objects.put(size, f"<< {BTN} /Ff {RADIO} /T (Size) /V /Off /Kids [{kids}] >>")
    return doc.finish(f"/Fields [{size} 0 R]", [box(200, 200)])


def shared_appearances() -> bytes:
    """Return Size, a radio group, off, whose widgets share appearances (12.5.5).

    Buttons 40 square at x 20: at y 150 and 100 by one AP, whose N of S is an object;
    at y 50 and 0 by an AP of their own, whose N, of L and M, is one object.
    """
    objects = Objects()
    doc = Form(objects, 1)
    (page,) = doc.pages
    green = painted(objects, "0 1 0 rg 0 0 40 40 re f", 40, 40)
    red = painted(objects, "1 0 0 rg 0 0 40 40 re f", 40, 40)
    small = objects.add(f"<< /Off {red} 0 R /S {green} 0 R >>")
    large = objects.add(f"<< /L {green} 0 R /Off {red} 0 R /M {green} 0 R >>")
    both = objects.add(f"<< /N {small} 0 R >>")
    size = objects.new()
    kids = [
        doc.on(
            page,
            widget(f"20 {y} 60 {y + 40}", f"/Parent {size} 0 R /AS /Off {shown}"),
        )
        for y, shown in (
            (150, f"/AP {both} 0 R"),
            (100, f"/AP {both} 0 R"),
            (50, shows(large)),
            (0, shows(large)),
        )
    ]
    objects.put(size, f"<< {BTN} /Ff {RADIO} /T (Size) /V /Off /Kids [{refs(kids)}] >>")
    return doc.finish(f"/Fields [{size} 0 R]", [box(200, 200)])


def shared_lists() -> bytes:
    """Return 1,000 checkboxes and 1,000 dropdowns, each on no page.

    The checkboxes share one N of the on states 0 to 4999, the dropdowns one Opt of
    the texts 0 to 4999; read once per field, they are 10 million (12.5.5, 12.7.5.4).
    """
    objects = Objects()
    doc = Form(objects, 1)
    red = painted(objects, "1 0 0 rg 0 0 40 40 re f", 40, 40)
    names = "".join(f"/{state} {red} 0 R" for state in range(5000))
    normal = objects.add(f"<< {names} >>")
    listed = objects.add(f"[{''.join(f'({text})' for text in range(5000))}]")
    fields = [
        objects.add(f"<< {BTN} /T (c{at}) {shows(normal)} >>") for at in range(1000)
    ]
    fields += [
        objects.add(f"<< {CH} /Ff {COMBO} /T (d{at}) /Opt {listed} 0 R >>")
        for at in range(1000)
    ]
    return doc.finish(f"/Fields [{refs(fields)}]", [box(200, 200)])


def shared_xfa() -> bytes:
    """Return 2,000 checkboxes, each on no page, under an XFA of 40,000 items (12.7.9).

    XFA is an object, read once per field 80 million items.
    """
    objects = Objects()
    doc = Form(objects, 1)
    red = painted(objects, "1 0 0 rg 0 0 40 40 re f", 40, 40)
    xfa = objects.add(f"[{'0 ' * 40_000}]")
    yes = f"/AP << /N << /Yes {red} 0 R >> >>"
    fields = [objects.add(f"<< {BTN} /T (c{at}) {yes} >>") for at in range(2000)]
    return doc.finish(f"/Fields [{refs(fields)}] /XFA {xfa} 0 R", [box(200, 200)])


def chained() -> bytes:
    """Return Pick, a dropdown on no page, whose Opt ends in damage (7.3.10, 12.7.5.4).

    Opt leads through 17 references, each an object, to a dictionary cut short.
    """
    objects = Objects()
    doc = Form(objects, 1)
    found = objects.add("<< /A")
    for _ in range(17):
        found = objects.add(f"{found} 0 R")
    pick = objects.add(f"<< {CH} /Ff {COMBO} /T (Pick) /Opt {found} 0 R >>")
    return doc.finish(f"/Fields [{pick} 0 R]", [box(200, 200)])


def absent_states() -> bytes:
    """Return Gone, a checkbox, off, at 20 150 of 200 by 200, 40 square (7.3.7, 7.3.10).

    Its normal appearances are A, null, B, an object that is missing, C, D, an object
    that is null, E, one that is a reference to D's, and Off.
    """
    objects = Objects()
    doc = Form(objects, 1)
    (page,) = doc.pages
    green = painted(objects, "0 1 0 rg 0 0 40 40 re f", 40, 40)
    red = painted(objects, "1 0 0 rg 0 0 40 40 re f", 40, 40)
    null = objects.add("null")
    leads = objects.add(f"{null} 0 R")
    normal = (
        f"<< /A null /B 9999 0 R /C {green} 0 R /D {null} 0 R /E {leads} 0 R "
        f"/Off {red} 0 R >>"
    )
    gone = doc.on(
        page,
        widget(
            "20 150 60 190",
            f"{BTN} /T (Gone) /V /Off /AS /Off /AP << /N {normal} >>",
        ),
    )
    return doc.finish(f"/Fields [{gone} 0 R]", [box(200, 200)])


def damaged_states() -> bytes:
    """Return Marred, a radio group, off, 200 by 200, each widget 40 square (7.3.10).

    The normal appearances of its widget at 20 150 are Good, Loop, a reference to an
    object that is one to itself, Marred, one that is no object, and Off; of that at
    100 150 Good, the damaged one, Other and Off.
    """
    objects = Objects()
    doc = Form(objects, 1)
    (page,) = doc.pages
    green = painted(objects, "0 1 0 rg 0 0 40 40 re f", 40, 40)
    red = painted(objects, "1 0 0 rg 0 0 40 40 re f", 40, 40)
    loop = objects.new()
    objects.put(loop, f"{loop} 0 R")
    damaged = objects.add(">>")
    marred = objects.new()
    kids = [
        doc.on(
            page,
            widget(
                f"{x} 150 {x + 40} 190",
                f"/Parent {marred} 0 R /AS /Off /AP << /N << {on} /Off {red} 0 R >> >>",
            ),
        )
        for x, on in (
            (20, f"/Good {green} 0 R /Loop {loop} 0 R /Marred {damaged} 0 R"),
            (100, f"/Good {damaged} 0 R /Other {green} 0 R"),
        )
    ]
    objects.put(
        marred, f"<< {BTN} /Ff {RADIO} /T (Marred) /V /Off /Kids [{refs(kids)}] >>"
    )
    return doc.finish(f"/Fields [{marred} 0 R]", [box(200, 200)])


def odd_states() -> bytes:
    """Return button fields 200 by 200, each widget 40 square, off (12.7.5.2).

    Checkboxes: Answer, its value Weird, of on states Yes and No at 20 150 and
    100 150; Sole, its value Odd, of on state On, at 20 100; Blank, of an on state of
    the empty name (7.3.5), at 20 50. Bare, a radio button with only Off, at 100 50.
    """
    objects = Objects()
    doc = Form(objects, 1)
    (page,) = doc.pages
    green = painted(objects, "0 1 0 rg 0 0 40 40 re f", 40, 40)
    red = painted(objects, "1 0 0 rg 0 0 40 40 re f", 40, 40)
    answer = objects.new()
    kids = [
        doc.on(
            page,
            widget(
                f"{x} 150 {x + 40} 190",
                f"/Parent {answer} 0 R /AS /Off {states(on, green, red)}",
            ),
        )
        for on, x in (("Yes", 20), ("No", 100))
    ]
    objects.put(answer, f"<< {BTN} /T (Answer) /V /Weird /Kids [{refs(kids)}] >>")
    bare = f"/AP << /N << /Off {red} 0 R >> >>"
    rest = [
        doc.on(page, widget(rect, f"{BTN} {entries} /AS /Off {shown}"))
        for rect, entries, shown in (
            ("20 100 60 140", "/T (Sole) /V /Odd", states("On", green, red)),
            ("20 50 60 90", "/T (Blank) /V /Off", states("", green, red)),
            ("100 50 140 90", f"/Ff {RADIO} /T (Bare) /V /Off", bare),
        )
    ]
    return doc.finish(f"/Fields [{refs([answer, *rest])}]", [box(200, 200)])


def ticks() -> bytes:
    """Return checkboxes, off, 200 by 200, each widget 40 square (12.7.5.2.3).

    Answer: widgets of on states Yes and No at 20 150 and 100 150. Fixed, read-only,
    of on state Yes, at 20 50.
    """
    objects = Objects()
    doc = Form(objects, 1)
    (page,) = doc.pages
    green = painted(objects, "0 1 0 rg 0 0 40 40 re f", 40, 40)
    red = painted(objects, "1 0 0 rg 0 0 40 40 re f", 40, 40)
    answer = objects.new()
    kids = [
        doc.on(
            page,
            widget(
                f"{x} 150 {x + 40} 190",
                f"/Parent {answer} 0 R /AS /Off {states(on, green, red)}",
            ),
        )
        for on, x in (("Yes", 20), ("No", 100))
    ]
    objects.put(answer, f"<< {BTN} /T (Answer) /V /Off /Kids [{refs(kids)}] >>")
    fixed = doc.on(
        page,
        widget(
            "20 50 60 90",
            f"{BTN} /Ff {READ_ONLY} /T (Fixed) /V /Off /AS /Off "
            + states("Yes", green, red),
        ),
    )
    return doc.finish(f"/Fields [{refs([answer, fixed])}]", [box(200, 200)])


def choices() -> bytes:
    """Return choice fields over old green appearances, 200 by 300, DA red at 20.

    Color, a dropdown of export values r, g and b shown as Red, Green and Blue, r
    chosen, 160 by 40 at 20 240; Edit, editable, of Red and Blue, Red chosen, at
    20 190; Fruits, a multi-select list of Apple, Banana and Cherry, none chosen,
    160 by 80 at 20 80; Single, a list of the same, 160 by 60 at 20 10.
    """
    objects = Objects()
    doc = Form(objects, 1)
    (page,) = doc.pages
    entries = resources(objects)
    old40, old60, old80 = (block(objects, 160, height) for height in (40, 60, 80))
    fruits = "/Opt [(Apple) (Banana) (Cherry)]"
    fields = [
        doc.on(
            page,
            widget(
                "20 240 180 280",
                f"{CH} /Ff {COMBO} /T (Color) /Opt [[(r) (Red)] [(g) (Green)] "
                f"[(b) (Blue)]] /V (r) {shows(old40)}",
            ),
        ),
        doc.on(
            page,
            widget(
                "20 190 180 230",
                f"{CH} /Ff {COMBO | EDIT} /T (Edit) /Opt [(Red) (Blue)] /V (Red) "
                + shows(old40),
            ),
        ),
        doc.on(
            page,
            widget(
                "20 80 180 160",
                f"{CH} /Ff {MULTI_SELECT} /T (Fruits) {fruits} {shows(old80)}",
            ),
        ),
        doc.on(
            page, widget("20 10 180 70", f"{CH} /T (Single) {fruits} {shows(old60)}")
        ),
    ]
    return doc.finish(f"/Fields [{refs(fields)}] {entries}", [box(200, 300)])


def kinds() -> bytes:
    """Return a field of each kind, some inheriting FT and Ff (12.7.4.1, 12.7.5).

    group: Btn, radio; its kid a inherits both, b has Ff 0. chosen: Ch, combo; its
    kid c inherits both. indirect: FT and Ff by reference, Ch and combo.
    """
    objects = Objects()
    doc = Form(objects, 1)
    (page,) = doc.pages
    rect = "10 10 30 30"
    own = [
        (TX, "text"),
        (BTN, "check"),
        (f"{BTN} /Ff {RADIO}", "radio"),
        (f"{BTN} /Ff {PUSHBUTTON}", "push"),
        (f"{CH} /Ff {COMBO}", "combo"),
        (CH, "list"),
        ("/FT /Sig", "sig"),
    ]
    fields = [doc.on(page, widget(rect, f"{kind} /T ({name})")) for kind, name in own]
    group = objects.new()
    pair = [
        doc.on(page, widget(rect, f"/Parent {group} 0 R /T ({name}){rest}"))
        for name, rest in (("a", ""), ("b", " /Ff 0"))
    ]
    objects.put(group, f"<< {BTN} /Ff {RADIO} /T (group) /Kids [{refs(pair)}] >>")
    chosen = objects.new()
    kid = doc.on(page, widget(rect, f"/Parent {chosen} 0 R /T (c)"))
    objects.put(chosen, f"<< {CH} /Ff {COMBO} /T (chosen) /Kids [{kid} 0 R] >>")
    kind, flags = objects.add("/Ch"), objects.add(str(COMBO))
    indirect = doc.on(
        page, widget(rect, f"/FT {kind} 0 R /Ff {flags} 0 R /T (indirect)")
    )
    fields += [group, chosen, indirect]
    return doc.finish(f"/Fields [{refs(fields)}]", [box(200, 200)])


def info() -> bytes:
    """Return fields of every property; page 2 is 200 by 100, turned 90 (7.7.3.3).

    Name, on page 2 at 20 30 120 50: read-only and required, a tooltip, and the
    three scripts, a literal string, a stream and a UTF-16BE string (12.6.3).
    Pick, a required list of One and export 2 shown as Two, 2 chosen, on page 1 at
    10 10 110 60. Group, read-only, value Shared, has kid one at 10 100 60 120.
    Many, a multi-select list, One and Three chosen, at 110 100 190 180. Agree, a
    checkbox, on, at 110 10 150 50.
    """
    objects = Objects()
    doc = Form(objects, 2)
    first, second = doc.pages
    formatted = objects.add(stream("<< ", b'event.value = "x";'))
    actions = (
        f"/AA << /C {script('event.value = 1;')} /F << /S /JavaScript /JS "
        f"{formatted} 0 R >> /V << /S /JavaScript /JS {utf16('event.rc = true;')} >> >>"
    )
    name = doc.on(
        second,
        widget(
            "20 30 120 50",
            f"{TX} /T (Name) /TU (Your name) /V (Ada Lovelace) "
            f"/Ff {READ_ONLY | REQUIRED} {actions}",
        ),
    )
    pick = doc.on(
        first,
        widget(
            "10 10 110 60",
            f"{CH} /T (Pick) /Ff {REQUIRED} /Opt [(One) [(2) (Two)]] /V (2)",
        ),
    )
    group = objects.new()
    one = doc.on(first, widget("10 100 60 120", f"/Parent {group} 0 R /T (one)"))
    objects.put(
        group,
        f"<< {TX} /T (Group) /V (Shared) /Ff {READ_ONLY} /Kids [{one} 0 R] >>",
    )
    many = doc.on(
        first,
        widget(
            "110 100 190 180",
            f"{CH} /Ff {MULTI_SELECT} /T (Many) /Opt [(One) (Two) (Three)] "
            "/V [(One) (Three)]",
        ),
    )
    agree = doc.on(first, widget("110 10 150 50", f"{BTN} /T (Agree) /V /Yes /AS /Yes"))
    fields = [name, pick, group, many, agree]
    turned = f"{box(200, 100)} /Rotate 90"
    return doc.finish(f"/Fields [{refs(fields)}]", [box(200, 200), turned])


def streamed() -> bytes:
    """Return text fields whose V is a text stream, 200 by 200 (7.9.3, 12.7.5.3).

    Plain's, Flate compressed, is Ada Lovelace in PDFDocEncoding; Wide's is Malmö in
    UTF-16BE with its byte order mark (7.9.2.2).
    """
    objects = Objects()
    doc = Form(objects, 1)
    (page,) = doc.pages
    plain = objects.add(flate("<< /Filter /FlateDecode ", b"Ada Lovelace"))
    wide = objects.add(stream("<< ", b"\xfe\xff" + "Malmö".encode("utf-16-be")))
    fields = [
        doc.on(page, widget(rect, f"{TX} /T ({name}) /V {value} 0 R"))
        for name, value, rect in (
            ("Plain", plain, "20 150 180 190"),
            ("Wide", wide, "20 100 180 140"),
        )
    ]
    return doc.finish(f"/Fields [{refs(fields)}]", [box(200, 200)])


def tree() -> bytes:
    """Return fields nested in a tree, names partial at each level (12.7.4.2).

    person has first, last, address and phone; address has street and city, its
    name Malmö in UTF-16BE; phone's two widgets have no name. Total is after it.
    """
    objects = Objects()
    doc = Form(objects, 1)
    (page,) = doc.pages
    person, address, phone = objects.new(), objects.new(), objects.new()
    rect = "10 10 30 30"
    first, last = (
        doc.on(page, widget(rect, f"{TX} /Parent {person} 0 R /T ({name})"))
        for name in ("first", "last")
    )
    street = doc.on(page, widget(rect, f"{TX} /Parent {address} 0 R /T (street)"))
    city = doc.on(page, widget(rect, f"{TX} /Parent {address} 0 R /T {utf16('Malmö')}"))
    objects.put(
        address,
        f"<< /Parent {person} 0 R /T (address) /Kids [{refs([street, city])}] >>",
    )
    widgets = [doc.on(page, widget(rect, f"/Parent {phone} 0 R")) for _ in range(2)]
    objects.put(
        phone, f"<< {TX} /Parent {person} 0 R /T (phone) /Kids [{refs(widgets)}] >>"
    )
    objects.put(
        person, f"<< /T (person) /Kids [{refs([first, last, address, phone])}] >>"
    )
    total = doc.on(page, widget(rect, f"{TX} /T (Total)"))
    return doc.finish(f"/Fields [{refs([person, total])}]", [box(200, 200)])


def loop() -> bytes:
    """Return a field tree that loops: Fields lists a twice, and c's kid is a.

    a has kids b, a text field, and c; d, a text field, is at the top (12.7.4.1).
    """
    objects = Objects()
    doc = Form(objects, 1)
    (page,) = doc.pages
    a, c = objects.new(), objects.new()
    b = doc.on(page, widget("10 10 30 30", f"{TX} /Parent {a} 0 R /T (b)"))
    objects.put(a, f"<< /T (a) /Kids [{refs([b, c])}] >>")
    objects.put(c, f"<< /Parent {a} 0 R /T (c) /Kids [{a} 0 R] >>")
    d = doc.on(page, widget("40 10 60 30", f"{TX} /T (d)"))
    return doc.finish(f"/Fields [{refs([a, d, a])}]", [box(200, 200)])


def deep() -> bytes:
    """Return 40 fields each the only kid of the one before: l0 to l39, a text field."""
    objects = Objects()
    doc = Form(objects, 1)
    (page,) = doc.pages
    numbers = [objects.new() for _ in range(39)]
    leaf = doc.on(
        page, widget("10 10 30 30", f"{TX} /Parent {numbers[-1]} 0 R /T (l39)")
    )
    chain = [*numbers, leaf]
    for level, number in enumerate(numbers):
        parent = f"/Parent {numbers[level - 1]} 0 R " if level else ""
        objects.put(
            number, f"<< {parent}/T (l{level}) /Kids [{chain[level + 1]} 0 R] >>"
        )
    return doc.finish(f"/Fields [{numbers[0]} 0 R]", [box(200, 200)])


def unsupported() -> bytes:
    """Return text fields that cannot be filled, 200 by 200, DA red at 20 (12.7.5.3).

    Gone's DA names a font DR lacks; Bad's, one DR gives as a number. Comb is a comb
    field of MaxLen 4; Rich a rich text field. Loop's DA font is a reference to a
    reference back to it; Self's, SLBox whose FontDescriptor is a reference to itself
    (7.3.10).
    """
    objects = Objects()
    doc = Form(objects, 1)
    (page,) = doc.pages
    number = objects.add("42")
    there, back = objects.new(), objects.new()
    objects.put(there, f"{back} 0 R")
    objects.put(back, f"{there} 0 R")
    itself = objects.new()
    objects.put(itself, f"{itself} 0 R")
    widths = " ".join(["1000"] * (LAST - FIRST + 1))
    own = objects.add(
        f"<< /Type /Font /Subtype /Type1 /BaseFont /SLBox /FirstChar {FIRST} "
        f"/LastChar {LAST} /Widths [{widths}] /Encoding /WinAnsiEncoding "
        f"/FontDescriptor {itself} 0 R >>"
    )
    extra = f" /Bad {number} 0 R /Loop {there} 0 R /Self {own} 0 R"
    entries = resources(objects, extra)
    old = block(objects, 160, 40)
    rest = [
        ("Gone", "/DA (/Gone 20 Tf 0 g)"),
        ("Bad", "/DA (/Bad 20 Tf 0 g)"),
        ("Comb", f"/Ff {COMB} /MaxLen 4"),
        ("Rich", f"/Ff {RICH_TEXT} /RV (<body><p>Z</p></body>)"),
        ("Loop", "/DA (/Loop 20 Tf 0 g)"),
        ("Self", "/DA (/Self 20 Tf 0 g)"),
    ]
    fields = [
        doc.on(
            page,
            widget(
                f"20 {150 - 45 * at} 180 {190 - 45 * at}",
                f"{TX} /T ({name}) {own} /V (Z) {shows(old)}",
            ),
        )
        for at, (name, own) in enumerate(rest)
    ]
    return doc.finish(f"/Fields [{refs(fields)}] {entries}", [box(200, 200)])


def xfa_field() -> bytes:
    """Return a form of XFA, a text field Name and a checkbox Check, off (12.7.9)."""
    objects = Objects()
    doc = Form(objects, 1)
    (page,) = doc.pages
    entries = resources(objects)
    xfa = objects.add(stream("<< ", XDP))
    old = block(objects, 160, 40)
    green = painted(objects, "0 1 0 rg 0 0 40 40 re f", 40, 40)
    red = painted(objects, "1 0 0 rg 0 0 40 40 re f", 40, 40)
    fields = [
        doc.on(page, widget("20 150 180 190", f"{TX} /T (Name) /V (Z) {shows(old)}")),
        doc.on(
            page,
            widget(
                "20 100 60 140",
                f"{BTN} /T (Check) /V /Off /AS /Off {states('Yes', green, red)}",
            ),
        ),
    ]
    return doc.finish(
        f"/Fields [{refs(fields)}] {entries} /XFA {xfa} 0 R", [box(200, 200)]
    )


def delete() -> bytes:
    """Return fields to delete on two pages of 200 by 200, CO Total and Sum.

    A has a widget on each page at 10 160 90 190, the first with P; Total, on page 1,
    and Sum, on page 2, are at 10 120 90 150; Group's kids x and y at 10 80 90 110
    and 10 40 90 70 on page 1, after a link at 100 10 190 30 (12.7.3, 12.7.4.1).
    """
    objects = Objects()
    doc = Form(objects, 2)
    first, second = doc.pages
    a, group = objects.new(), objects.new()
    widgets = [
        doc.on(first, widget("10 160 90 190", f"/Parent {a} 0 R /P {first} 0 R")),
        doc.on(second, widget("10 160 90 190", f"/Parent {a} 0 R")),
    ]
    objects.put(a, f"<< {TX} /T (A) /Kids [{refs(widgets)}] >>")
    sums = "/AA << /C " + script("event.value = 1;") + " >>"
    total = doc.on(first, widget("10 120 90 150", f"{TX} /T (Total) {sums}"))
    added = doc.on(second, widget("10 120 90 150", f"{TX} /T (Sum) {sums}"))
    kids = [
        doc.on(first, widget(rect, f"{TX} /Parent {group} 0 R /T ({name})"))
        for name, rect in (("x", "10 80 90 110"), ("y", "10 40 90 70"))
    ]
    objects.put(group, f"<< /T (Group) /Kids [{refs(kids)}] >>")
    doc.on(
        first, "<< /Type /Annot /Subtype /Link /Rect [100 10 190 30] /Border [0 0 0] >>"
    )
    fields = [a, total, added, group]
    return doc.finish(
        f"/Fields [{refs(fields)}] /CO [{refs([total, added])}]", [box(200, 200)] * 2
    )


def calculated() -> bytes:
    """Return Total, calculated from Price, 2, and Quantity, 3, yet 0 (12.7.3, 12.7.6).

    Price's validation script refuses every value; Taxed is a checkbox, off. Each
    text field is 160 by 40, DA red at 20.
    """
    objects = Objects()
    doc = Form(objects, 1)
    (page,) = doc.pages
    entries = resources(objects)
    old = block(objects, 160, 40)
    green = painted(objects, "0 1 0 rg 0 0 40 40 re f", 40, 40)
    red = painted(objects, "1 0 0 rg 0 0 40 40 re f", 40, 40)
    product = (
        r'event.value = this.getField\("Price"\).value * '
        r'this.getField\("Quantity"\).value;'
    )
    rest = [
        ("Price", "(2) /AA << /V " + script("event.rc = false;") + " >>"),
        ("Quantity", "(3)"),
        ("Total", "(0) /AA << /C " + script(product) + " >>"),
    ]
    fields = [
        doc.on(
            page,
            widget(
                f"20 {150 - 45 * at} 180 {190 - 45 * at}",
                f"{TX} /T ({name}) /V {value} {shows(old)}",
            ),
        )
        for at, (name, value) in enumerate(rest)
    ]
    taxed = doc.on(
        page,
        widget(
            "20 10 60 50",
            f"{BTN} /T (Taxed) /V /Off /AS /Off {states('Yes', green, red)}",
        ),
    )
    fields.append(taxed)
    return doc.finish(
        f"/Fields [{refs(fields)}] /CO [{fields[2]} 0 R] {entries}", [box(200, 200)]
    )


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    return {
        "forms/absent-states.pdf": absent_states(),
        "forms/buttons.pdf": buttons(),
        "forms/calculated.pdf": calculated(),
        "forms/chained.pdf": chained(),
        "forms/choices.pdf": choices(),
        "forms/damaged-states.pdf": damaged_states(),
        "forms/deep.pdf": deep(),
        "forms/delete.pdf": delete(),
        "forms/info.pdf": info(),
        "forms/kinds.pdf": kinds(),
        "forms/loop.pdf": loop(),
        "forms/many-states.pdf": many_states(),
        "forms/odd-states.pdf": odd_states(),
        "forms/on-states.pdf": on_states(),
        "forms/shared-appearances.pdf": shared_appearances(),
        "forms/shared-lists.pdf": shared_lists(),
        "forms/shared-xfa.pdf": shared_xfa(),
        "forms/stream-value.pdf": streamed(),
        "forms/text.pdf": text(),
        "forms/ticks.pdf": ticks(),
        "forms/tree.pdf": tree(),
        "forms/unsupported.pdf": unsupported(),
        "forms/xfa-field.pdf": xfa_field(),
    }
