"""Corpus files of forms whose pages are split off or inserted elsewhere.

ISO 32000-2:2020, 12.7.3, 12.7.4, 12.7.5 and 12.8.1. SLBar is SLBox with each square cut
to its lowest 300 units; old appearances are green blocks.
"""

from forms import (
    BTN,
    PUSHBUTTON,
    RADIO,
    READ_ONLY,
    REQUIRED,
    TX,
    Form,
    Objects,
    block,
    box,
    font,
    painted,
    refs,
    resources,
    script,
    shows,
    states,
    widget,
)
from pdf import write

# 100 1000 hsbw, 800 by 300 from the baseline, endchar (Adobe Type 1 Font Format 6).
BAR = b"\xef\xfa\x7c\x0d\x8b\x04\xf9\xb4\x06\xf7\xc0\x07\xfd\xb4\x06\x09\x0e"
SIG = "/FT /Sig"
# A signature dictionary in form only: no signature is in it (12.8.1).
SIGNATURE = (
    "<< /Type /Sig /Filter /SLSign /SubFilter /ETSI.CAdES.detached "
    "/ByteRange [0 0 0 0] /Contents <00> >>"
)
WIDE = "20 150 180 190"


def source() -> bytes:
    """Return a form over two of three pages of 200 by 200 (12.7.3).

    DA SLBox as /Box, red at 20 points; Q 1; NeedAppearances; CO Sum, Total, Name.
    Page 1: Name, required, at 20 150 180 190; Both's first widget at 20 100 180 140;
    Group's kid one at 20 70 180 90, which inherits FT, Ff, V and DV; Sign, unsigned;
    Act, a button that hides Far; Total, with a script and its own DA, magenta, at
    20 20 180 60. Page 2: Both's second widget, Group's kid two, Far and Sum. On no
    page: Loose, without a widget, and Stray, a widget no Annots lists.
    """
    objects = Objects()
    doc = Form(objects, 3)
    first, second, _ = doc.pages
    entries = resources(objects)
    old = block(objects, 160, 40)
    name = doc.on(
        first, widget(WIDE, f"{TX} /T (Name) /Ff {REQUIRED} /V (Ada) {shows(old)}")
    )
    both, group = objects.new(), objects.new()
    pair = [
        doc.on(page, widget(rect, f"/Parent {both} 0 R {shows(old)}"))
        for page, rect in ((first, "20 100 180 140"), (second, WIDE))
    ]
    objects.put(both, f"<< {TX} /T (Both) /V (Two) /Kids [{refs(pair)}] >>")
    kids = [
        doc.on(page, widget(rect, f"/Parent {group} 0 R /T ({kid})"))
        for page, rect, kid in (
            (first, "20 70 180 90", "one"),
            (second, "20 100 180 120", "two"),
        )
    ]
    objects.put(
        group,
        f"<< {TX} /T (Group) /Ff {READ_ONLY} /V (Shared) /DV (Before) "
        f"/Kids [{refs(kids)}] >>",
    )
    far = doc.on(second, widget("20 60 180 80", f"{TX} /T (Far) /V (FARVALUE)"))
    loose = objects.add(f"<< {TX} /T (Loose) /V (LOOSEVALUE) >>")
    stray = objects.add(widget(WIDE, f"{TX} /T (Stray) /V (STRAYVALUE)"))
    sign = doc.on(first, widget("20 0 60 15", f"{SIG} /T (Sign)"))
    act = doc.on(
        first,
        widget(
            "100 0 140 15",
            f"{BTN} /Ff {PUSHBUTTON} /T (Act) /A << /S /Hide /T {far} 0 R >>",
        ),
    )
    sums = "/AA << /C " + script("event.value = 1;") + " >>"
    total = doc.on(
        first,
        widget(
            "20 20 180 60",
            f"{TX} /T (Total) /V (0) /DA (/Box 20 Tf 1 0 1 rg) {sums} {shows(old)}",
        ),
    )
    added = doc.on(second, widget("20 20 180 40", f"{TX} /T (Sum) /V (7) {sums}"))
    fields = [name, both, group, far, loose, stray, sign, act, total, added]
    return doc.finish(
        f"/Fields [{refs(fields)}] /CO [{refs([added, total, name])}] "
        f"/NeedAppearances true /Q 1 {entries}",
        [box(200, 200)] * 3,
    )


def target() -> bytes:
    """Return a form over one page of 200 by 200 whose names source() has (12.7.3).

    DA SLBar as /Box, blue at 20 points, also /Gone; Q 2; CO Name. Name at 20 150 180
    190; Group's kid zed at 20 100 180 120.
    """
    objects = Objects()
    doc = Form(objects, 1)
    (page,) = doc.pages
    bar = font(objects, "SLBar", BAR)
    old = block(objects, 160, 40)
    name = doc.on(page, widget(WIDE, f"{TX} /T (Name) /V (Bob) {shows(old)}"))
    group = objects.new()
    kid = doc.on(page, widget("20 100 180 120", f"/Parent {group} 0 R /T (zed)"))
    objects.put(group, f"<< {TX} /T (Group) /V (Zed) /Kids [{kid} 0 R] >>")
    return doc.finish(
        f"/Fields [{refs([name, group])}] /CO [{name} 0 R] /Q 2 "
        "/DA (/Box 20 Tf 0 0 1 rg) "
        f"/DR << /Font << /Box {bar} 0 R /Gone {bar} 0 R >> >>",
        [box(200, 200)],
    )


def options() -> bytes:
    """Return radio groups with a button on each of two pages (12.7.5.2.4).

    Of Opt One and Two: Own, of on states a and b, b on; Place, of on states 0 and 1,
    1 on; Poll's kid Kept, of on states a and b, b on, its Opt Poll's. The buttons of
    each, 40 square, are at 20 150, 20 100 and 20 50.
    """
    objects = Objects()
    doc = Form(objects, 2)
    green = painted(objects, "0 1 0 rg 0 0 40 40 re f", 40, 40)
    red = painted(objects, "1 0 0 rg 0 0 40 40 re f", 40, 40)
    opt = "/Opt [(One) (Two)]"
    own, place, kept, poll = (objects.new() for _ in range(4))
    for field, y, on, entries in (
        (own, 150, "ab", f"/T (Own) {opt}"),
        (place, 100, "01", f"/T (Place) {opt}"),
        (kept, 50, "ab", f"/Parent {poll} 0 R /T (Kept)"),
    ):
        buttons = [
            doc.on(
                page,
                widget(
                    f"20 {y} 60 {y + 40}",
                    f"/Parent {field} 0 R /AS /{state if state == on[1] else 'Off'} "
                    + states(state, green, red),
                ),
            )
            for page, state in zip(doc.pages, on, strict=True)
        ]
        objects.put(
            field,
            f"<< {BTN} /Ff {RADIO} {entries} /V /{on[1]} /Kids [{refs(buttons)}] >>",
        )
    objects.put(poll, f"<< /T (Poll) {opt} /Kids [{kept} 0 R] >>")
    return doc.finish(f"/Fields [{refs([own, place, poll])}]", [box(200, 200)] * 2)


def signed() -> bytes:
    """Return signed signature fields on three of four pages of 200 by 200 (12.8.1).

    Page 1: Name and Signed, its appearance green, at 20 100 180 140. Page 2: Deed's
    kid party, a signature field whose V is its parent's, which has no FT (12.7.4.1).
    Page 3: Void, whose V is an object that is null. Page 4: Other.
    """
    objects = Objects()
    doc = Form(objects, 4)
    first, second, third, fourth = doc.pages
    old = block(objects, 160, 40)
    value, null = objects.add(SIGNATURE), objects.add("null")
    name = doc.on(first, widget(WIDE, f"{TX} /T (Name) /V (Ada)"))
    seal = doc.on(
        first,
        widget("20 100 180 140", f"{SIG} /T (Signed) /V {value} 0 R {shows(old)}"),
    )
    deed = objects.new()
    party = doc.on(second, widget(WIDE, f"{SIG} /Parent {deed} 0 R /T (party)"))
    objects.put(deed, f"<< /T (Deed) /V {value} 0 R /Kids [{party} 0 R] >>")
    void = doc.on(third, widget(WIDE, f"{SIG} /T (Void) /V {null} 0 R"))
    other = doc.on(fourth, widget(WIDE, f"{TX} /T (Other) /V (Bea)"))
    return doc.finish(
        f"/Fields [{refs([name, seal, deed, void, other])}]", [box(200, 200)] * 4
    )


def unplaced() -> bytes:
    """Return Name on a page of 200 by 200 and Signed, signed, on none (12.8.1)."""
    objects = Objects()
    doc = Form(objects, 1)
    (page,) = doc.pages
    name = doc.on(page, widget(WIDE, f"{TX} /T (Name) /V (Ada)"))
    seal = objects.add(f"<< {SIG} /T (Signed) /V {SIGNATURE} >>")
    return doc.finish(f"/Fields [{refs([name, seal])}]", [box(200, 200)])


def untyped() -> bytes:
    """Return Name and Odd, a field without FT, on a page of 200 by 200 (12.7.4.1)."""
    objects = Objects()
    doc = Form(objects, 1)
    (page,) = doc.pages
    fields = [
        doc.on(page, widget(WIDE, f"{TX} /T (Name) /V (Ada)")),
        doc.on(page, widget("20 100 180 140", "/T (Odd) /V (Eve)")),
    ]
    return doc.finish(f"/Fields [{refs(fields)}]", [box(200, 200)])


def nested() -> bytes:
    """Return Name and Deep, whose widgets are on the second of two pages.

    Deep's one kid, on no page and without a T, has that widget as its kid (12.7.4.1).
    """
    objects = Objects()
    doc = Form(objects, 2)
    _, second = doc.pages
    name = doc.on(second, widget(WIDE, f"{TX} /T (Name) /V (Ada)"))
    deep, kid = objects.new(), objects.new()
    below = doc.on(second, widget("20 100 180 140", f"/Parent {kid} 0 R"))
    objects.put(deep, f"<< {TX} /T (Deep) /V (Low) /Kids [{kid} 0 R] >>")
    objects.put(kid, f"<< /Parent {deep} 0 R /Kids [{below} 0 R] >>")
    return doc.finish(f"/Fields [{refs([name, deep])}]", [box(200, 200)] * 2)


def kids() -> bytes:
    """Return fields whose first kid, on no page and without a T, has Kids (12.7.4.1).

    Of four pages of 200 by 200. Pair: that kid has a widget on page 1, at 20 150 180
    190, one on page 2, at 20 100 180 140, and a node on no page whose kid is that kid;
    Pair's second kid is a widget on page 1 with empty Kids. Seal: its widget on page 3
    is signed. Blank: it and its widget on page 4 have a V that is a missing object.
    """
    objects = Objects()
    doc = Form(objects, 4)
    first, second, third, fourth = doc.pages
    missing = "/V 999 0 R"
    pair, kid, back = (objects.new() for _ in range(3))
    below = [
        doc.on(page, widget(rect, f"/Parent {kid} 0 R"))
        for page, rect in ((first, WIDE), (second, "20 100 180 140"))
    ]
    bare = doc.on(first, widget("20 50 180 90", f"/Parent {pair} 0 R /Kids []"))
    objects.put(pair, f"<< {TX} /T (Pair) /Kids [{refs([kid, bare])}] >>")
    objects.put(kid, f"<< /Parent {pair} 0 R /Kids [{refs([*below, back])}] >>")
    objects.put(back, f"<< /Parent {kid} 0 R /Kids [{kid} 0 R] >>")
    fields = [pair]
    for page, name, own, value in (
        (third, "Seal", "", f"/V {objects.add(SIGNATURE)} 0 R"),
        (fourth, "Blank", missing, missing),
    ):
        field, kid = objects.new(), objects.new()
        under = doc.on(page, widget(WIDE, f"/Parent {kid} 0 R {value}"))
        objects.put(field, f"<< {SIG} /T ({name}) {own} /Kids [{kid} 0 R] >>")
        objects.put(kid, f"<< /Parent {field} 0 R /Kids [{under} 0 R] >>")
        fields.append(field)
    return doc.finish(f"/Fields [{refs(fields)}]", [box(200, 200)] * 4)


def damaged() -> bytes:
    """Return Name, on a page of 200 by 200, and a field that is no object (7.3.10)."""
    objects = Objects()
    doc = Form(objects, 1)
    (page,) = doc.pages
    fields = [doc.on(page, widget(WIDE, f"{TX} /T (Name) /V (Ada)")), objects.add(">>")]
    return doc.finish(f"/Fields [{refs(fields)}]", [box(200, 200)])


def damaged_action() -> bytes:
    """Return Group, its kid on page 1 of 2, and Act, on page 2, whose A is none."""
    objects = Objects()
    doc = Form(objects, 2)
    group, action = objects.new(), f"/A {objects.add('>>')} 0 R"
    kid = doc.on(doc.pages[0], widget(WIDE, f"{TX} /Parent {group} 0 R /T (kid)"))
    objects.put(group, f"<< /T (Group) {action} /Kids [{kid} 0 R] >>")
    act = doc.on(doc.pages[1], widget(WIDE, f"{BTN} /T (Act) {action}"))
    return doc.finish(f"/Fields [{refs([group, act])}]", [box(200, 200)] * 2)


def damaged_annots() -> bytes:
    """Return Name on page 1 of 2, page 2's Annots an object that is none.

    Signed, signed, is on no page.
    """
    objects = Objects()
    doc = Form(objects, 2)
    name = doc.on(doc.pages[0], widget(WIDE, f"{TX} /T (Name) /V (Ada)"))
    seal = objects.add(f"<< {SIG} /T (Signed) /V {SIGNATURE} >>")
    pages = [box(200, 200), f"{box(200, 200)} /Annots {objects.add('>>')} 0 R"]
    return doc.finish(f"/Fields [{refs([name, seal])}]", pages)


def damaged_fields() -> bytes:
    """Return a page of 200 by 200 and a form, its Fields an object that is none."""
    objects = Objects()
    doc = Form(objects, 1)
    return doc.finish(f"/Fields {objects.add('>>')} 0 R", [box(200, 200)])


def damaged_form() -> bytes:
    """Return a page of 200 by 200 and a form dictionary that is no object (7.3.10)."""
    objects = Objects()
    doc = Form(objects, 1)
    _ = doc.finish("", [box(200, 200)])
    objects.put(doc.number, ">>")
    return objects.file()


def damaged_kids() -> bytes:
    """Return Name, the Kids of its kid, a widget, an object that is none (7.3.10)."""
    objects = Objects()
    doc = Form(objects, 1)
    kid = doc.on(doc.pages[0], widget(WIDE, f"/Kids {objects.add('>>')} 0 R"))
    name = objects.add(f"<< {TX} /T (Name) /V (Ada) /Kids [{kid} 0 R] >>")
    return doc.finish(f"/Fields [{name} 0 R]", [box(200, 200)])


def damaged_name() -> bytes:
    """Return a field on a page of 200 by 200, its T an object that is none (7.3.10)."""
    objects = Objects()
    doc = Form(objects, 1)
    field = widget(WIDE, f"{TX} /T {objects.add('>>')} 0 R /V (Ada)")
    return doc.finish(f"/Fields [{doc.on(doc.pages[0], field)} 0 R]", [box(200, 200)])


def inline() -> bytes:
    """Return Name, with a widget on each of two pages of 200 by 200 (12.7.4.1).

    Both are kids of Name's only kid, a dictionary in its Kids, not a reference to one.
    """
    objects = Objects()
    doc = Form(objects, 2)
    name = objects.new()
    kids = [doc.on(page, widget(WIDE, f"/Parent {name} 0 R")) for page in doc.pages]
    only = f"<< /Kids [{refs(kids)}] >>"
    objects.put(name, f"<< {TX} /T (Name) /V (Ada) /Kids [{only}] >>")
    return doc.finish(f"/Fields [{name} 0 R]", [box(200, 200)] * 2)


def direct() -> bytes:
    """Return Name on a page of 200 by 200, the trailer's Root a dictionary (7.5.5)."""
    objects = Objects()
    doc = Form(objects, 1)
    (page,) = doc.pages
    name = doc.on(page, widget(WIDE, f"{TX} /T (Name) /V (Bob)"))
    _ = doc.finish(f"/Fields [{name} 0 R]", [box(200, 200)])
    catalog = f"<< /Type /Catalog /Pages 2 0 R /AcroForm {doc.number} 0 R >>"
    bodies = ["null", *(objects.bodies[at] for at in range(2, objects.count + 1))]
    return write(bodies, f"<< /Size {{size}} /Root {catalog} >>")


def merged() -> bytes:
    """Return fields that are widgets of the first of two pages, with Kids (12.7.4.1).

    Both's Kids name a widget on the second page, those of Bare nothing.
    """
    objects = Objects()
    doc = Form(objects, 2)
    first, second = doc.pages
    both = objects.new()
    kid = doc.on(second, widget(WIDE, f"/Parent {both} 0 R"))
    objects.put(both, widget(WIDE, f"{TX} /T (Both) /V (Two) /Kids [{kid} 0 R]"))
    doc.annots[first].append(both)
    bare = doc.on(first, widget("20 100 180 140", f"{TX} /T (Bare) /V (One) /Kids []"))
    return doc.finish(f"/Fields [{refs([both, bare])}]", [box(200, 200)] * 2)


def pageless() -> bytes:
    """Return a field Name of a document without pages (7.7.3.2, 12.7.3)."""
    objects = Objects()
    doc = Form(objects, 0)
    name = objects.add(f"<< {TX} /T (Name) /V (Ada) >>")
    return doc.finish(f"/Fields [{name} 0 R]", [])


def written() -> bytes:
    """Return Name, by reference, and Flat, a dictionary in Fields itself (12.7.3)."""
    objects = Objects()
    doc = Form(objects, 1)
    name = doc.on(doc.pages[0], widget(WIDE, f"{TX} /T (Name) /V (Ada)"))
    flat = f"<< {TX} /T (Flat) /V (Eve) >>"
    return doc.finish(f"/Fields [{name} 0 R {flat}]", [box(200, 200)])


def written_reference() -> bytes:
    """Return Name and Far, which Fields refers to by an object that is a reference."""
    objects = Objects()
    doc = Form(objects, 1)
    name = doc.on(doc.pages[0], widget(WIDE, f"{TX} /T (Name) /V (Ada)"))
    far = objects.add(f"<< {TX} /T (Far) /V (Eve) >>")
    fields = refs([name, objects.add(f"{far} 0 R")])
    return doc.finish(f"/Fields [{fields}]", [box(200, 200)])


def written_kid() -> bytes:
    """Return Group's kids one, by reference, and two, a dictionary in its Kids."""
    objects = Objects()
    doc = Form(objects, 1)
    group = objects.new()
    one = doc.on(doc.pages[0], widget(WIDE, f"/Parent {group} 0 R /T (one)"))
    kids = f"{one} 0 R << /Parent {group} 0 R /T (two) >>"
    objects.put(group, f"<< {TX} /T (Group) /V (Ada) /Kids [{kids}] >>")
    return doc.finish(f"/Fields [{group} 0 R]", [box(200, 200)])


def dotted() -> bytes:
    """Return top-level fields a.b, a+1.b and b on a page of 200 by 200 (12.7.4.2)."""
    objects = Objects()
    doc = Form(objects, 1)
    (page,) = doc.pages
    fields = [
        doc.on(page, widget(WIDE, f"{TX} /T ({name}) /V ({value})"))
        for name, value in (("a.b", "Ann"), ("a+1.b", "Bob"), ("b", "Cid"))
    ]
    return doc.finish(f"/Fields [{refs(fields)}]", [box(200, 200)])


def parted() -> bytes:
    """Return a field b on each of two pages of 200 by 200 (12.7.4.2).

    The first page's is under a, the second's under a field without a T.
    """
    objects = Objects()
    doc = Form(objects, 2)
    fields = []
    for page, name, value in zip(
        doc.pages, ("/T (a) ", ""), ("Dan", "Eve"), strict=True
    ):
        field = objects.new()
        kid = doc.on(
            page, widget(WIDE, f"{TX} /Parent {field} 0 R /T (b) /V ({value})")
        )
        fields.append(objects.put(field, f"<< {name}/Kids [{kid} 0 R] >>"))
    return doc.finish(f"/Fields [{refs(fields)}]", [box(200, 200)] * 2)


def shared() -> bytes:
    """Return fields that share widgets, under a kid without a T or not (12.7.4.1).

    Of two pages of 200 by 200. Page 1: the widget of Seal's kid, Seal signed, is Note's
    kid too. Page 2: First and Second have one kid, whose widget is Third's kid too.
    """
    objects = Objects()
    doc = Form(objects, 2)
    sealed, kid = objects.new(), objects.new()
    over, under = (
        doc.on(page, widget(WIDE, f"/Parent {at} 0 R"))
        for page, at in zip(doc.pages, (sealed, kid), strict=True)
    )
    objects.put(sealed, f"<< /Kids [{over} 0 R] >>")
    objects.put(kid, f"<< /Kids [{under} 0 R] >>")
    seal = f"{SIG} /T (Seal) /V {objects.add(SIGNATURE)} 0 R"
    fields = [
        objects.add(f"<< {entries} /Kids [{below} 0 R] >>")
        for entries, below in (
            (seal, sealed),
            (f"{TX} /T (Note)", over),
            (f"{TX} /T (First)", kid),
            (f"{TX} /T (Second)", kid),
            (f"{TX} /T (Third)", under),
        )
    ]
    return doc.finish(f"/Fields [{refs(fields)}]", [box(200, 200)] * 2)


def referred() -> bytes:
    """Return fields whose kid is an object that is a reference (7.3.10, 12.7.4.1).

    Deep's refers to a kid without a T that has a widget on each of two pages of 200 by
    200; Flat's, which page 1 lists, to a widget.
    """
    objects = Objects()
    doc = Form(objects, 2)
    deep, flat, kid = (objects.new() for _ in range(3))
    below = [doc.on(page, widget(WIDE, f"/Parent {kid} 0 R")) for page in doc.pages]
    objects.put(
        kid,
        f"{objects.add(f'<< /Parent {deep} 0 R /Kids [{refs(below)}] >>')} 0 R",
    )
    shown = objects.add(widget("20 100 180 140", f"/Parent {flat} 0 R"))
    only = doc.on(doc.pages[0], f"{shown} 0 R")
    objects.put(deep, f"<< {TX} /T (Deep) /V (Low) /Kids [{kid} 0 R] >>")
    objects.put(flat, f"<< {TX} /T (Flat) /V (One) /Kids [{only} 0 R] >>")
    return doc.finish(f"/Fields [{refs([deep, flat])}]", [box(200, 200)] * 2)


def mixed() -> bytes:
    """Return Pick, a radio group of Opt One, Two and Three (12.7.5.2.4).

    Its kids: a widget and a kid with one on a page of 200 by 200, both dictionaries in
    its Kids, and a reference to a widget on that page.
    """
    objects = Objects()
    doc = Form(objects, 1)
    (page,) = doc.pages
    pick = objects.new()
    green = painted(objects, "0 1 0 rg 0 0 40 40 re f", 40, 40)
    red = painted(objects, "1 0 0 rg 0 0 40 40 re f", 40, 40)
    first, second, third = (
        widget(f"20 {y} 60 {y + 40}", f"/AS /Off {states(state, green, red)}")
        for y, state in ((150, "a"), (100, "b"), (50, "c"))
    )
    kids = f"{first} << /Kids [{doc.on(page, second)} 0 R] >> {doc.on(page, third)} 0 R"
    objects.put(
        pick,
        f"<< {BTN} /Ff {RADIO} /T (Pick) /Opt [(One) (Two) (Three)] /Kids [{kids}] >>",
    )
    return doc.finish(f"/Fields [{pick} 0 R]", [box(200, 200)])


def void() -> bytes:
    """Return Deal and Note, on a page of 200 by 200, that share a widget (12.7.4.1).

    Its V is a missing object (7.3.10). Deal, a signature field, has it under a kid
    without a T.
    """
    objects = Objects()
    doc = Form(objects, 1)
    (page,) = doc.pages
    kid = objects.new()
    both = doc.on(page, widget(WIDE, f"/Parent {kid} 0 R /V 999 0 R"))
    objects.put(kid, f"<< /Kids [{both} 0 R] >>")
    fields = [
        objects.add(f"<< {SIG} /T (Deal) /Kids [{kid} 0 R] >>"),
        objects.add(f"<< {TX} /T (Note) /Kids [{both} 0 R] >>"),
    ]
    return doc.finish(f"/Fields [{refs(fields)}]", [box(200, 200)])


def led() -> bytes:
    """Return fields of a widget on the first of two pages of 200 by 200 (7.3.10).

    Plain's kid is an object that is a reference to the annotation; Listed's is what
    the page's annotation, an object that is a reference, refers to.
    """
    objects = Objects()
    doc = Form(objects, 2)
    page, _ = doc.pages
    plain, listed = objects.new(), objects.new()
    shown = doc.on(page, widget(WIDE, f"/Parent {plain} 0 R"))
    kid = objects.add(f"{shown} 0 R")
    objects.put(plain, f"<< {TX} /T (Plain) /V (One) /Kids [{kid} 0 R] >>")
    own = objects.add(widget("20 100 180 140", f"/Parent {listed} 0 R"))
    _ = doc.on(page, f"{own} 0 R")
    objects.put(listed, f"<< {TX} /T (Listed) /V (Two) /Kids [{own} 0 R] >>")
    return doc.finish(f"/Fields [{refs([plain, listed])}]", [box(200, 200)] * 2)


def files() -> dict[str, bytes]:
    """Return each file by its path under tests/corpus."""
    return {
        "forms/carry-damaged-action.pdf": damaged_action(),
        "forms/carry-damaged-annots.pdf": damaged_annots(),
        "forms/carry-damaged-fields.pdf": damaged_fields(),
        "forms/carry-damaged-form.pdf": damaged_form(),
        "forms/carry-damaged-kids.pdf": damaged_kids(),
        "forms/carry-damaged-name.pdf": damaged_name(),
        "forms/carry-damaged.pdf": damaged(),
        "forms/carry-direct.pdf": direct(),
        "forms/carry-dotted.pdf": dotted(),
        "forms/carry-inline.pdf": inline(),
        "forms/carry-kids.pdf": kids(),
        "forms/carry-led.pdf": led(),
        "forms/carry-merged.pdf": merged(),
        "forms/carry-mixed.pdf": mixed(),
        "forms/carry-nested.pdf": nested(),
        "forms/carry-options.pdf": options(),
        "forms/carry-pageless.pdf": pageless(),
        "forms/carry-parted.pdf": parted(),
        "forms/carry-referred.pdf": referred(),
        "forms/carry-shared.pdf": shared(),
        "forms/carry-signed-unplaced.pdf": unplaced(),
        "forms/carry-signed.pdf": signed(),
        "forms/carry-source.pdf": source(),
        "forms/carry-target.pdf": target(),
        "forms/carry-untyped.pdf": untyped(),
        "forms/carry-void.pdf": void(),
        "forms/carry-written-kid.pdf": written_kid(),
        "forms/carry-written-reference.pdf": written_reference(),
        "forms/carry-written.pdf": written(),
    }
