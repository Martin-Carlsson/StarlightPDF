"""Corpus file of 8-bit DeviceRGB images: render/rgb8-images.pdf."""

from pdf import flate, stream, write
from runs import add, backdrop, noise

WIDTH, HEIGHT = 71, 59
MATTE = (51, 153, 255)
SIZE = "310 190"
# On a page: matrices that enlarge, draw at 1:1 and about it, rotate, skew, flip and
# shrink 2.6 and 5.4 times, rotate by 90 degrees, enlarge one axis and shrink the other,
# and shrink exactly 2 times, where averages end in a half.
PLACES = (
    "103.7 0 0 88.4 5.2 5.4",
    "71 0 0 59 115 5",
    "72.3 0 0 58.2 190.4 5.3",
    "50.3 32.7 -27.2 41.9 33.1 100.2",
    "45.5 0 21.3 38.8 90.6 100.7",
    "41.2 0 0 -33.6 165.3 140.1",
    "27.3 0 0 22.7 215.2 105.4",
    "13.1 0 0 10.9 250.3 105.6",
    "0 29.6 -24.5 0 300.4 100.3",
    "110.6 0 0 13.7 120.5 160.3",
    "13.3 0 0 70.9 280.1 5.6",
    "35.5 0 0 29.5 235 140.5",
)
# In a cell of the last page: shrunk 2.6, about 1.4 and 14 times.
SMALL = ("27.3 0 0 22.7 1.2 1.4", "42.1 6.3 -5.2 40.4 34.6 1.7", "5.3 0 0 4.1 3.3 40.2")


def pixels(width: int, height: int) -> bytes:
    """Return the samples of gradients by a flat, an extreme and a noisy part."""
    values = noise(20)
    out = bytearray()
    for y in range(height):
        for x in range(width):
            match x * 4 // width, y * 3 // height:
                case 0, 0:
                    out += bytes((200, 30, 90))
                case 0, 2:
                    out += bytes(((x + y) % 2 * 255, x % 2 * 255, y % 3 // 2 * 255))
                case 3, _:
                    out += bytes((next(values), next(values), next(values)))
                case _:
                    across, down = x * 255 // width, y * 255 // height
                    out += bytes((across, down, 255 - (across + down) // 2))
    return bytes(out)


def opacity(width: int, height: int) -> bytes:
    """Return a soft mask's samples: a gradient with noise, clear to opaque."""
    values = noise(21)
    slope = 383 // (width + height)
    return bytes(
        min(255, max(0, (x + y) * slope + next(values) % 32 - 64))
        for y in range(height)
        for x in range(width)
    )


def matted(samples: bytes, mask: bytes) -> bytes:
    """Return `samples` preblended with MATTE by `mask` (11.6.5.3)."""
    return bytes(
        MATTE[i % 3] + round((value - MATTE[i % 3]) * mask[i // 3] / 255)
        for i, value in enumerate(samples)
    )


def image(width: int, height: int, space: str, keys: str) -> str:
    """Return the start of an 8-bit image's dictionary."""
    return (
        f"<< /Type /XObject /Subtype /Image /Width {width} /Height {height} "
        f"/ColorSpace /{space} /BitsPerComponent 8 {keys} "
    )


def images(bodies: list[str | bytes]) -> list[int]:
    """Append the images; return their numbers, the last two for the last page alone.

    Plain, of an inverting and another Decode, with a colour key, with a soft mask of
    its size, of another and with a Matte, cut short after 1 and 2 bytes of a pixel;
    then cut short between pixels, and large.
    """
    samples, mask = pixels(WIDTH, HEIGHT), opacity(WIDTH, HEIGHT)
    packed = "/Filter /FlateDecode"

    def soft(width: int, height: int, data: bytes, keys: str = "") -> str:
        """Append a soft mask; return the image's entry for it."""
        start = image(width, height, "DeviceGray", f"{packed} {keys}")
        return f"/SMask {add(bodies, flate(start, data))} 0 R"

    def rgb(keys: str, data: bytes = samples) -> int:
        """Append an image of `data`, compressed."""
        start = image(WIDTH, HEIGHT, "DeviceRGB", f"{packed} {keys}")
        return add(bodies, flate(start, data))

    def cut(row: int, column: int, extra: int) -> bytes:
        """Return the samples up to `extra` bytes past a pixel."""
        return samples[: (row * WIDTH + column) * 3 + extra]

    matte = " ".join(f"{value / 255}" for value in MATTE)
    raw = image(WIDTH, HEIGHT, "DeviceRGB", "")
    inverting = image(WIDTH, HEIGHT, "DeviceRGB", "/Decode [1 0 1 0 1 0]")
    large = image(320, 240, "DeviceRGB", packed)
    gradient = bytes(
        value
        for y in range(240)
        for x in range(320)
        for value in (x // 8 * 6, y // 6 * 6, 255)
    )
    return [
        rgb(""),
        add(bodies, stream(inverting, samples)),
        rgb("/Decode [.2 .9 0 .5 .1 1]"),
        rgb("/Mask [0 90 0 255 40 255]"),
        rgb(soft(WIDTH, HEIGHT, mask)),
        rgb(soft(37, 41, opacity(37, 41))),
        rgb(soft(WIDTH, HEIGHT, mask, f"/Matte [{matte}]"), matted(samples, mask)),
        add(bodies, stream(raw, cut(23, 40, 1))),
        rgb("", cut(41, 17, 2)),
        rgb("", cut(30, 60, 0)),
        add(bodies, flate(large, gradient)),
    ]


def files() -> dict[str, bytes]:
    """Return the file by its path under tests/corpus: a page per image, then all."""
    bodies: list[str | bytes] = ["<< /Type /Catalog /Pages 2 0 R >>", ""]
    behind = backdrop(bodies)
    drawn = images(bodies)
    pages = [
        (f"/I {number} 0 R", " ".join(f"q {place} cm /I Do Q" for place in PLACES))
        for number in drawn[:-2]
    ]
    named = " ".join(f"/I{i} {number} 0 R" for i, number in enumerate(drawn))
    small = " ".join(
        f"q 1 0 0 1 {i % 4 * 77} {i // 4 * 62} cm {place} cm /I{i} Do Q"
        for i in range(len(drawn))
        for place in SMALL
    )
    pages.append((named, f"/A gs {small}"))
    kids: list[int] = []
    for entries, content in pages:
        number = add(bodies, stream("<< ", f"q /D Do Q {content}".encode()))
        page = f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {SIZE}] /Resources << "
        page += f"/ExtGState << /A << /ca 0.6 >> >> /XObject << /D {behind} 0 R "
        kids.append(add(bodies, f"{page}{entries} >> >> /Contents {number} 0 R >>"))
    refs = " ".join(f"{kid} 0 R" for kid in kids)
    bodies[1] = f"<< /Type /Pages /Kids [{refs}] /Count {len(kids)} >>"
    return {"render/rgb8-images.pdf": write(bodies)}
