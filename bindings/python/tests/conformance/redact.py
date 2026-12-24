"""Runs `annotate_*` and `redact_*` cases and reads what a redaction left."""

from __future__ import annotations

import hashlib
import re
from typing import TYPE_CHECKING, NamedTuple, TypeAlias, TypedDict, cast

import starlightpdf

from conformance import (
    EDITS,
    OPEN,
    PLACE,
    ROOT,
    Name,
    Obj,
    Ref,
    as_id,
    bounded,
    chosen,
    contents,
    decode,
    decoded,
    entry,
    filters,
    integer,
    integers,
    kid,
    mark,
    named,
    number,
    object_at,
    one_of,
    open_document,
    parse,
    parse_object,
    pieces,
    places,
    real_number,
    reals,
    reopen,
    rounded,
    save,
    source,
    stream_bytes,
    string_bytes,
    text,
    tokens,
    turned,
    twice,
    unfiltered,
)
from conformance.optimize import update
from conformance.render import PIXELS, matched

if TYPE_CHECKING:
    from collections.abc import Callable

    # The stub's names of each kind.


ANNOTATE = {"closed", "color", "delete", "height", "index", "kind", "quads", "saved"}
ANNOTATE |= {"mode", "read", "width", "x", "y"}
REDACT = {"bytes", "cancel", "cipher", "closed", "do", "drawn", "except", "index"}
REDACT |= {"marks", "mode", "pages", "read"}
# Each read= of redact, and whether it takes index=.
REDACT_READS = {
    "annotations": True,
    "content": True,
    "image_raw": False,
    "image_samples": False,
    "mask_samples": False,
    "ok": False,
    "painted": True,
    "pixels": True,
    "points": True,
    "render": True,
    "text": False,
    "text_objects": True,
    "thumb": True,
    "words": True,
}
IMAGE_SAMPLES = {"image_raw", "image_samples", "mask_samples"}
DEPTH = 16  # Deepest nesting of forms whose points are counted.
QUAD = 8  # Numbers of a quadrilateral (ISO 32000-2:2020, 12.5.6.10).
# An inline image's data, from ID to EI (ISO 32000-2:2020, 8.9.7).
INLINE = re.compile(
    rb"(?:(?<=[\0\t\n\f\r ])|^)ID[\0\t\n\f\r ]"
    rb".*?(?<=[\0\t\n\f\r ])EI(?=[\0\t\n\f\r ]|\Z)",
    re.DOTALL,
)
# The points each path operator takes (ISO 32000-2:2020, 8.5.2.1).
COORDINATES = {"m": 2, "l": 2, "v": 4, "y": 4, "c": 6}
Matrix: TypeAlias = tuple[float, float, float, float, float, float]
IDENTITY: Matrix = (1.0, 0.0, 0.0, 1.0, 0.0, 0.0)
NUMBER = re.compile(r"[+-]?(?:[0-9]+\.?[0-9]*|\.[0-9]+)")
STRING = re.compile(r"\(.*\)|<[0-9A-Fa-f\0\t\n\f\r ]*>", re.DOTALL)


class Area(NamedTuple):
    """An axis-aligned area between two x and two y."""

    left: float
    low: float
    right: float
    high: float

    def holds(self, x: float, y: float) -> bool:
        """Whether `x`, `y` is inside, not on the edge."""
        return self.left < x < self.right and self.low < y < self.high

    def overlaps(self, column: int, row: int) -> bool:
        """Whether the unit square from `column`, `row` overlaps the area."""
        return (
            column + 1 > self.left
            and column < self.right
            and row + 1 > self.low
            and row < self.high
        )

    def user(self, crop: starlightpdf.Rect) -> Area:
        """Map the area to user space of an unrotated page cropped to `crop`."""
        top = crop.y + crop.height
        return Area(
            crop.x + self.left, top - self.high, crop.x + self.right, top - self.low
        )


class Scene(NamedTuple):
    """A document and its marks in default user space, whose points are counted."""

    document: starlightpdf.Document
    marks: list[Area]


class Applied(NamedTuple):
    """A document whose marks were applied, saved and reopened, and what came before."""

    document: starlightpdf.Document
    saved: bytes
    marks: list[Area]
    before: decode.Image | None


def area(place: list[float]) -> Area:
    """Return the area `x,y,w,h`."""
    x, y, width, height = place
    return Area(x, y, x + width, y + height)


def joined(values: list[float]) -> str:
    """`values` rounded and comma-separated."""
    return ",".join(rounded(value) for value in values)


def listing(document: starlightpdf.Document, index: int) -> tuple[str, list[Area]]:
    """Return page `index`'s annotations as a case gives them, and its marks."""
    items: list[str] = []
    marks: list[Area] = []
    for annotation in document.page(index=index).annotations:
        info = annotation.info
        place = [info.x, info.y, info.width, info.height]
        quads = list(info.quads)
        item = f"{info.kind} {joined(place)}"
        if quads:
            item += f" q={joined(quads)}"
        if info.color:
            item += f" c={info.color.removeprefix('#')}"
        items.append(item)
        if info.kind != "Redact":
            continue
        if not quads:
            marks.append(area(place))
        for start in range(0, len(quads), QUAD):
            xs, ys = (
                quads[start : start + QUAD : 2],
                quads[start + 1 : start + QUAD : 2],
            )
            marks.append(Area(min(xs), min(ys), max(xs), max(ys)))
    return ";".join(items) or "none", marks


def survey(document: starlightpdf.Document) -> tuple[str, list[list[Area]]]:
    """Every page's annotations and marks."""
    found = [listing(document, index) for index in range(document.page_count)]
    return "|".join(shown for shown, _ in found), [marks for _, marks in found]


class MarkOptions(TypedDict, total=False):
    """A mark's options a case gives; the others keep the binding's defaults."""

    x: float
    y: float
    width: float
    height: float
    quads: list[float]
    color: str


# Each mark option's value from its case value.
MARK_VALUES: dict[str, Callable[[str], object]] = {
    "x": real_number,
    "y": real_number,
    "width": real_number,
    "height": real_number,
    "quads": reals,
    "color": str,
}


def annotate(kind: str, args: list[str]) -> str:
    """Add and delete as `args` say; page `index=`'s annotations.

    With `saved`, it saves with its `mode=` first, and with `read=update` gives what
    the save appended to the source. With `closed`, the document closes after getting
    the page.
    """
    path, *options = args
    given = parse(
        options, OPEN | ANNOTATE | EDITS, {"index"}, {"read": one_of({"update"})}
    )
    adding = {"x", "y", "width", "height", "quads", "color"} & given.keys()
    if (adding and "kind" not in given) or given.get("kind", "Redact") != "Redact":
        msg = "a mark needs kind=Redact"
        raise ValueError(msg)
    if {"mode", "read"} & given.keys() and "saved" not in given:
        msg = "mode= or read= without saved"
        raise ValueError(msg)
    document = open_document(source(kind, path), given)
    turned(document, options)
    index = integer(given["index"])
    shown = document.page(index=index)
    if "closed" in given:
        document.close()
    if "kind" in given:
        marking = cast("MarkOptions", chosen(given, MARK_VALUES))
        shown.add_annotation(None, kind="Redact", **marking)
    if "delete" in given:
        present = list(shown.annotations)
        for nth in integers(given["delete"], empty=False):
            if nth >= len(present):
                msg = f"no annotation {nth}"
                raise ValueError(msg)
            present[nth].delete()
    if "saved" in given:
        saving = {key: value for key, value in given.items() if key == "mode"}
        data = twice(document, saving, given)
        if "read" in given:
            return update((ROOT / path).read_bytes(), data)
        document = reopen(data, given)
    return listing(document, index)[0]


def kept_secret(saved: bytes) -> None:
    """Fail when SECRET is in `saved`, a stream of it or a string either holds.

    Streams are inflated, others searched as stored (7.3.4, 7.3.8, 12.5.6.23).
    """
    found, outside = stored(saved)
    words = tokens(outside.decode("latin-1"))
    places = [saved]
    for names, data in found:
        stream = unfiltered(names, data) if names == "FlateDecode" else data
        words += content_tokens(stream)
        places.append(stream)
    places += [string_bytes(word) for word in words if STRING.fullmatch(word)]
    if any(b"SECRET" in place for place in places):
        msg = "SECRET in the saved file"
        raise ValueError(msg)


def streams(saved: bytes) -> list[bytes]:
    """Return each stream of the file `saved`, decoded by the runner (7.3.8)."""
    return [unfiltered(names, data) for names, data in stored(saved)[0]]


def stored(saved: bytes) -> tuple[list[tuple[str, bytes]], bytes]:
    """Return each stream of `saved`: filters, data as stored; and the rest (7.3.8)."""
    found = []
    outside = bytearray()
    kept = 0
    start_at = 0
    while (at := saved.find(b"stream", start_at)) >= 0:
        after_keyword = start_at = at + len(b"stream")
        head_end = at
        while head_end > 0 and saved[head_end - 1] in b"\t\n\f\r ":
            head_end -= 1
        if not saved.endswith(b">>", 0, head_end):
            continue
        if saved.startswith(b"\r\n", after_keyword):
            begin = after_keyword + len(b"\r\n")
        elif saved.startswith(b"\n", after_keyword):
            begin = after_keyword + len(b"\n")
        else:
            continue
        end = saved.find(b"endstream", begin)
        if end < 0:
            msg = "a stream without endstream"
            raise ValueError(msg)
        start_at = end + len(b"endstream")
        data = saved[begin:end]
        opened = saved.rfind(b"obj", 0, head_end)
        head_start = opened + len(b"obj") if opened >= 0 else 0
        syntax = saved[head_start:head_end].decode("latin-1")
        dictionary = parse_object(tokens(syntax), 0)[0]
        # A direct Length ends the data; else it may end in an end-of-line (7.3.8.1).
        length = entry(dictionary, "Length")
        if isinstance(length, str) and length.isdigit():
            data = data[: int(length)]
        else:
            for eol in (b"\r\n", b"\n", b"\r"):
                if data.endswith(eol):
                    data = data[: -len(eol)]
                    break
        outside += saved[kept:begin]
        kept = end
        found.append((filters(entry(dictionary, "Filter")), data))
    outside += saved[kept:]
    return found, bytes(outside)


def found_text(saved: bytes, needle: bytes) -> str:
    """Tell if `needle` or its hex is in `saved`, a decoded stream or its text."""
    lower = needle.hex().encode()
    forms = (needle, lower, lower.upper())
    places_ = [saved]
    for stream in streams(saved):
        places_ += [shown_text(stream), stream]
    present = any(form in place for place in places_ for form in forms)
    return "present" if present else "absent"


def content_tokens(content: bytes) -> list[str]:
    """Split `content` into tokens, inline images' data left out (8.9.7)."""
    return tokens(INLINE.sub(b"ID EI", content).decode("latin-1"))


def shown_text(content: bytes) -> bytes:
    """Join the strings that Tj, TJ, ' and " in `content` show (9.4.3)."""
    joined = bytearray()
    strings: list[str] = []
    for word in content_tokens(content):
        if is_operator(word):
            if word in {"Tj", "TJ", "'", '"'}:
                joined += b"".join(string_bytes(found) for found in strings)
            strings.clear()
        elif STRING.fullmatch(word):
            strings.append(word)
    return bytes(joined)


def page_tokens(document: starlightpdf.Document, index: int, *, whole: bool) -> str:
    """Return the tokens of page `index`'s content, or of its text objects.

    Strings are hexadecimal, numbers rounded (7.8.2, 9.4.1).
    """
    found: list[str] = []
    inside = False
    for word in content_tokens(
        contents(document, entry(kid(document, index), "Contents"))
    ):
        inside = inside or word == "BT"
        if not inside and not whole:
            continue
        inside = inside and word != "ET"
        if STRING.fullmatch(word):
            found.append(f"<{string_bytes(word).hex()}>")
        elif NUMBER.fullmatch(word):
            found.append(rounded(float(word)))
        else:
            found.append(word)
    return " ".join(found) or "none"


def is_operator(word: str) -> bool:
    """Whether `word` is an operator (7.8.2)."""
    return word[:1].isalpha() or word[:1] in {"'", '"'}


def numbers(operands: list[str], count: int) -> list[float]:
    """Return the last `count` of `operands` as numbers."""
    if len(operands) < count:
        msg = f"an operator takes {count} numbers"
        raise ValueError(msg)
    return [float(operand) for operand in operands[len(operands) - count :]]


def product(first: Matrix, second: Matrix) -> Matrix:
    """Multiply `first` by `second` (8.3.4)."""
    ma, mb, mc, md, me, mf = first
    ca, cb, cc, cd, ce, cf = second
    return (
        ma * ca + mb * cc,
        ma * cb + mb * cd,
        mc * ca + md * cc,
        mc * cb + md * cd,
        me * ca + mf * cc + ce,
        me * cb + mf * cd + cf,
    )


def real(token: str) -> float:
    """Return the number `token` (7.3.3)."""
    if not NUMBER.fullmatch(token):
        msg = f"not a number: {token}"
        raise ValueError(msg)
    return float(token)


def matrix_of(values: list[float]) -> Matrix:
    """Return the matrix of 6 `values`."""
    ma, mb, mc, md, me, mf = values
    return (ma, mb, mc, md, me, mf)


def path_points(word: str, operands: list[str]) -> list[float]:
    """Return the coordinates of path operator `word`, a corner each of `re`."""
    if word in COORDINATES:
        return numbers(operands, COORDINATES[word])
    if word == "re":
        x, y, width, height = numbers(operands, PLACE)
        return [x, y, x + width, y, x, y + height, x + width, y + height]
    return []


def count(marks: list[Area], ctm: Matrix, coordinates: list[float]) -> int:
    """How many points of `coordinates`, mapped by `ctm`, lie inside `marks`."""
    ma, mb, mc, md, me, mf = ctm
    pairs = zip(coordinates[::2], coordinates[1::2], strict=True)
    return sum(
        any(mark.holds(ma * x + mc * y + me, mb * x + md * y + mf) for mark in marks)
        for x, y in pairs
    )


def walk(
    scene: Scene, content: bytes, resources: Obj | None, ctm: Matrix, depth: int
) -> int:
    """Count the points of `content` inside the marks, through cm and forms."""
    states: list[Matrix] = []
    current = ctm
    operands: list[str] = []
    inside = 0
    for word in content_tokens(content):
        if word == "q":
            states.append(current)
        elif word == "Q" and states:
            current = states.pop()
        elif word == "cm":
            current = product(matrix_of(numbers(operands, len(IDENTITY))), current)
        elif word == "Do":
            label = operands[-1].removeprefix("/") if operands else ""
            inside += form(scene, label, resources, current, depth)
        else:
            inside += count(scene.marks, current, path_points(word, operands))
        if is_operator(word):
            operands.clear()
        else:
            operands.append(word)
    return inside


def form(
    scene: Scene, label: str, resources: Obj | None, ctm: Matrix, depth: int
) -> int:
    """Count the points inside the marks of the form `label` names, if one."""
    found = named(scene.document, resources, "XObject", label)
    if not isinstance(found, Ref):
        msg = f"no XObject /{label}"
        raise TypeError(msg)
    dictionary = object_at(scene.document, found)
    if entry(dictionary, "Subtype") != Name("Form"):
        return 0
    if depth >= DEPTH:
        msg = "forms nest too deep"
        raise ValueError(msg)
    given = entry(dictionary, "Matrix")
    matrix = IDENTITY
    if isinstance(given, list):
        matrix = matrix_of([real(text(item)) for item in given])
    own = entry(dictionary, "Resources")
    inner = own if own is not None else resources
    content = decoded(scene.document, found)
    return walk(scene, content, inner, product(matrix, ctm), depth + 1)


def points(document: starlightpdf.Document, index: int, marks: list[Area]) -> str:
    """Path points of page `index` strictly inside `marks` (8.5.2.1)."""
    shown = document.page(index=index)
    if shown.rotation != 0:
        msg = "points needs an unrotated page"
        raise ValueError(msg)
    crop = shown.boundary(kind="Crop")
    page_object = kid(document, index)
    scene = Scene(document, [found.user(crop) for found in marks])
    content = contents(document, entry(page_object, "Contents"))
    return str(walk(scene, content, entry(page_object, "Resources"), IDENTITY, 0))


def painted_images(
    document: starlightpdf.Document, index: int
) -> tuple[list[tuple[Ref, Obj]], int]:
    """Each image a Do of page `index` paints, and its inline images (8.8, 8.9.7)."""
    page_object = kid(document, index)
    resources = entry(page_object, "Resources")
    operands: list[str] = []
    images: list[tuple[Ref, Obj]] = []
    inline = 0
    for word in content_tokens(contents(document, entry(page_object, "Contents"))):
        if word == "BI":
            inline += 1
        if word == "Do":
            label = operands[-1].removeprefix("/") if operands else ""
            found = named(document, resources, "XObject", label)
            if isinstance(found, Ref):
                image = object_at(document, found)
                if entry(image, "Subtype") == Name("Image"):
                    images.append((found, image))
        if is_operator(word):
            operands.clear()
        else:
            operands.append(word)
    return images, inline


def stencil(dictionary: Obj, samples: bytes) -> bytes:
    """Return a stencil mask's samples, 1 for masked whatever its Decode."""
    ends = entry(dictionary, "Decode")
    if not isinstance(ends, list) or [number(float(text(end))) for end in ends] != [
        "1",
        "0",
    ]:
        return samples
    width = int(text(entry(dictionary, "Width")))
    stride = max((width + 7) // 8, 1)
    flipped = bytearray(samples)
    for start in range(0, len(flipped), stride):
        for column in range(width):
            at = start + column // 8
            if column // 8 < stride and at < len(flipped):
                flipped[at] ^= 0x80 >> (column % 8)
    return bytes(flipped)


def mask_samples(document: starlightpdf.Document, image: Obj, found: Ref) -> str:
    """Return the samples of an image's soft, explicit or stencil mask, or its key."""
    soft = entry(image, "SMask")
    if isinstance(soft, Ref):
        return decoded(document, soft).hex()
    explicit = entry(image, "Mask")
    if isinstance(explicit, Ref):
        return stencil(object_at(document, explicit), decoded(document, explicit)).hex()
    if isinstance(explicit, list):
        return "key " + " ".join(number(float(text(item))) for item in explicit)
    if entry(image, "ImageMask") == "true":
        return stencil(image, decoded(document, found)).hex()
    return "none"


def image_after(document: starlightpdf.Document, given: dict[str, str]) -> str:
    """Read `read=` of the `do=`-th image page 0 paints."""
    images, _ = painted_images(document, 0)
    at = integer(given["do"])
    if at >= len(images):
        msg = f"no image {at}"
        raise ValueError(msg)
    found, image = images[at]
    if given["read"] == "image_raw":
        raw = stream_bytes(document, as_id(found), decode=False)
        return hashlib.sha256(raw).hexdigest()
    if given["read"] == "image_samples":
        return decoded(document, found).hex()
    return mask_samples(document, image, found)


def rendered(document: starlightpdf.Document, index: int) -> decode.Image:
    """Page `index` rendered at the defaults and read back."""
    sink = starlightpdf.Sink.in_memory()
    document.page(index=index).render(sink)
    return decode.read(sink.take_bytes())


def same(applied: Applied, index: int, excluded: list[Area]) -> str:
    """Compare the renders before and after outside `excluded`."""
    earlier, later = applied.before, rendered(applied.document, index)
    size = (later.width, later.height, later.channels)
    if earlier is None or (earlier.width, earlier.height, earlier.channels) != size:
        msg = "no render before, or one of another size"
        raise ValueError(msg)
    differ = sum(
        earlier.pixel(column, row) != later.pixel(column, row)
        for row in range(later.height)
        for column in range(later.width)
        if not any(found.overlaps(column, row) for found in excluded)
    )
    return "same" if differ == 0 else f"{differ} differ"


def snapshot(document: starlightpdf.Document, given: dict[str, str]) -> bytes:
    """Return the bytes `document` saves to with the `cipher` of `given`."""
    sink = starlightpdf.Sink.in_memory()
    save(document, sink, {key: given[key] for key in ("cipher",) if key in given})
    return sink.take_bytes()


def redact_given(options: list[str], expected: str) -> tuple[dict[str, str], int]:
    """Check a redact case's keys; they and the calls `cancel=N` lets through."""
    counts = [
        arg.removeprefix("cancel=") for arg in options if arg.startswith("cancel=")
    ]
    if not all(re.fullmatch("[0-9]+", found) for found in counts):
        msg = f"bad cancel {counts!r}"
        raise ValueError(msg)
    named_ = ["cancel" if arg.startswith("cancel=") else arg for arg in options]
    given = parse(
        named_, OPEN | REDACT | EDITS, {"read"}, {"read": one_of(set(REDACT_READS))}
    )
    read = given["read"]
    code = expected.isascii() and expected.isalpha()
    if (
        ("index" in given and not REDACT_READS[read])
        or ("bytes" in given) != (read == "text")
        or ("do" in given) != (read in IMAGE_SAMPLES)
        or ("except" in given and read != "pixels")
        or (read == "render" and not code and not re.fullmatch(PIXELS, expected))
    ):
        msg = f"keys that do not go together, or a bad expected value {expected!r}"
        raise ValueError(msg)
    return given, integer(counts[0]) if counts else 0


def redact_read(applied: Applied, given: dict[str, str], expected: str) -> str:
    """Read `read=` of the document redacted."""
    document, index = applied.document, integer(given.get("index", "0"))
    excluded = [
        area(places(item)) for item in pieces(given.get("except", ""), ";", empty=True)
    ]

    def thumb() -> str:
        return "none" if entry(kid(document, index), "Thumb") is None else "kept"

    def counted() -> str:
        images, inline = painted_images(document, index)
        return f"images={len(images)} inline={inline}"

    def shown() -> str:
        image = rendered(document, index)
        named_pixels = expected.split(" ")[1:]
        size = f"{image.width}x{image.height}"
        return " ".join([size, *(matched(image, token) for token in named_pixels)])

    reads: dict[str, Callable[[], str]] = {
        "ok": lambda: "ok",
        "text": lambda: found_text(applied.saved, bytes.fromhex(given["bytes"])),
        "content": lambda: page_tokens(document, index, whole=True),
        "text_objects": lambda: page_tokens(document, index, whole=False),
        "annotations": lambda: listing(document, index)[0],
        "thumb": thumb,
        "words": lambda: words(document, index),
        "painted": counted,
        "points": lambda: points(document, index, applied.marks),
        "pixels": lambda: same(applied, index, [*applied.marks, *excluded]),
        "render": shown,
    }
    return reads.get(given["read"], lambda: image_after(document, given))()


def redact(kind: str, args: list[str], expected: str) -> str:
    """Add the marks, apply them, save, reopen and read; or the code of a failure.

    With `closed`, the document closes right before applying.
    """
    path, *options = args
    given, allowed = redact_given(options, expected)
    document = open_document(source(kind, path), given)
    turned(document, options)
    index = integer(given.get("index", "0"))
    if "drawn" in given:
        x_at, y_at, drawn = given["drawn"].split(",", 2)
        document.page(index=index).draw_text(
            text=drawn, x=real_number(x_at), y=real_number(y_at)
        )
    marks = [mark(item) for item in pieces(given.get("marks", ""), ";", empty=True)]
    for page_index, (x, y, width, height), colour in marks:
        marking: MarkOptions = {"x": x, "y": y, "width": width, "height": height}
        if colour:
            marking["color"] = colour
        document.page(index=page_index).add_annotation(None, kind="Redact", **marking)
    listed, areas = survey(document)
    before = snapshot(document, given)
    shown = rendered(document, index) if given["read"] == "pixels" else None
    progress = bounded(allowed) if "cancel" in given else None
    pages = integers(given["pages"]) if "pages" in given else None
    if "closed" in given:
        document.close()
        document.apply_redactions(progress, pages=pages)
        return "ok"
    try:
        document.apply_redactions(progress, pages=pages)
    except starlightpdf.PdfError as error:
        kept = snapshot(document, given) == before and survey(document)[0] == listed
        return error.code if kept else f"{error.code} changed"
    saved = twice(
        document, {key: given[key] for key in ("cipher", "mode") if key in given}
    )
    kept_secret(saved)
    page_marks = areas[index] if index < len(areas) else []
    applied = Applied(reopen(saved, given), saved, page_marks, shown)
    return redact_read(applied, given, expected)


def words(document: starlightpdf.Document, index: int) -> str:
    """Return the text of each word of page `index`, ;-separated, or none."""
    found = document.page(index=index).blocks(unit="Word")
    return ";".join(block.text for block in found) or "none"
