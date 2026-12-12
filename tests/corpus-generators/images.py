"""Corpus files of images made smaller: optimize/images-*.pdf."""

from collections.abc import Sequence

from pdf import BINARY, document, flate, stream

CALRGB = (
    "[/CalRGB << /WhitePoint [0.9505 1 1.089] /Gamma [2.2 2.2 2.2] /Matrix "
    "[0.4124 0.2126 0.0193 0.3576 0.7152 0.1192 0.1805 0.0722 0.9505] >>]"
)

BLACK = b"0 g 0 0 72 72 re f "


def pdf(bodies: Sequence[str | bytes]) -> bytes:
    """Return the file of objects 1 on."""
    header, trailer = b"%PDF-1.7\n" + BINARY, "<< /Size {size} /Root 1 0 R >>"
    return document(bodies, header=header, eol=b" \n", trailer=trailer)


def copied() -> bytes:
    """Return 2 pages each drawing an RGB image over 1 in, the second by DefaultRGB."""
    pixels = bytes(v for y in range(64) for x in range(64) for v in (x * 4, y * 4, 128))
    image = "<< /Type /XObject /Subtype /Image /Width 64 /Height 64 "
    image += "/ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode "
    page = "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 72 72] /Contents 5 0 R "
    drawn = "/XObject << /Im 6 0 R >> >> >>"
    return pdf(
        [
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>",
            page + "/Resources << " + drawn,
            page + f"/Resources << /ColorSpace << /DefaultRGB {CALRGB} >> " + drawn,
            flate("<< /Filter /FlateDecode ", b"72 0 0 72 0 0 cm /Im Do"),
            flate(image, pixels),
        ],
    )


# Probability estimates: Qe, next index after an MPS, after an LPS, whether an LPS
# swaps the MPS (ITU-T T.800, Table C.2).
QE = (
    (0x5601, 1, 1, 1),
    (0x3401, 2, 6, 0),
    (0x1801, 3, 9, 0),
    (0x0AC1, 4, 12, 0),
    (0x0521, 5, 29, 0),
    (0x0221, 38, 33, 0),
    (0x5601, 7, 6, 1),
    (0x5401, 8, 14, 0),
    (0x4801, 9, 14, 0),
    (0x3801, 10, 14, 0),
    (0x3001, 11, 17, 0),
    (0x2401, 12, 18, 0),
    (0x1C01, 13, 20, 0),
    (0x1601, 29, 21, 0),
    (0x5601, 15, 14, 1),
    (0x5401, 16, 14, 0),
    (0x5101, 17, 15, 0),
    (0x4801, 18, 16, 0),
    (0x3801, 19, 17, 0),
    (0x3401, 20, 18, 0),
    (0x3001, 21, 19, 0),
    (0x2801, 22, 19, 0),
    (0x2401, 23, 20, 0),
    (0x2201, 24, 21, 0),
    (0x1C01, 25, 22, 0),
    (0x1801, 26, 23, 0),
    (0x1601, 27, 24, 0),
    (0x1401, 28, 25, 0),
    (0x1201, 29, 26, 0),
    (0x1101, 30, 27, 0),
    (0x0AC1, 31, 28, 0),
    (0x09C1, 32, 29, 0),
    (0x08A1, 33, 30, 0),
    (0x0521, 34, 31, 0),
    (0x0441, 35, 32, 0),
    (0x02A1, 36, 33, 0),
    (0x0221, 37, 34, 0),
    (0x0141, 38, 35, 0),
    (0x0111, 39, 36, 0),
    (0x0085, 40, 37, 0),
    (0x0049, 41, 38, 0),
    (0x0025, 42, 39, 0),
    (0x0015, 43, 40, 0),
    (0x0009, 44, 41, 0),
    (0x0005, 45, 42, 0),
    (0x0001, 45, 43, 0),
    (0x5601, 46, 46, 0),
)

# A byte after it holds 7 bits (C.2.7).
STUFFED = 0xFF
# The carry bit of C (C.2.7).
CARRY = 0x8000000


class MQ:
    """The MQ coder (ITU-T T.800, C.2)."""

    def __init__(self) -> None:
        """Begin: INITENC, a byte before the data (C.2.8)."""
        self.a, self.c, self.ct = 0x8000, 0, 12
        self.out = bytearray(1)
        self.contexts: dict[int, list[int]] = {}

    def byteout(self) -> None:
        """BYTEOUT (C.2.7)."""
        if self.out[-1] == STUFFED:
            self.out.append(self.c >> 20)
            self.c &= 0xFFFFF
            self.ct = 7
            return
        if self.c >= CARRY:
            self.out[-1] += 1
            self.c &= 0x7FFFFFF
            self.byteout()
            return
        self.out.append(self.c >> 19)
        self.c &= 0x7FFFF
        self.ct = 8

    def encode(self, context: int, bit: int, start: int) -> None:
        """CODE `bit` in `context`, whose state begins at `start` (C.2.2 to C.2.6)."""
        state = self.contexts.setdefault(context, [start, 0])
        qe, nmps, nlps, switch = QE[state[0]]
        self.a -= qe
        if bit == state[1]:
            if self.a & 0x8000:
                self.c += qe
                return
            if self.a < qe:
                self.a = qe
            else:
                self.c += qe
            state[0] = nmps
        else:
            if self.a < qe:
                self.c += qe
            else:
                self.a = qe
            state[1] ^= switch
            state[0] = nlps
        while True:
            self.a <<= 1
            self.c <<= 1
            self.ct -= 1
            if self.ct == 0:
                self.byteout()
            if self.a & 0x8000:
                break

    def flush(self) -> bytes:
        """FLUSH, SETBITS first, the data without a last 0xFF (C.2.9)."""
        top = self.c + self.a
        self.c |= 0xFFFF
        if self.c >= top:
            self.c -= 0x8000
        for _ in range(2):
            self.c <<= self.ct
            self.byteout()
        data = bytes(self.out[1:])
        return data.removesuffix(b"\xff")


def box(kind: bytes, body: bytes) -> bytes:
    """Return a JP2 box (ISO/IEC 15444-1, I.4)."""
    return (len(body) + 8).to_bytes(4, "big") + kind + body


def jpx(bits: int, tiles: Sequence[Sequence[bool]], alpha: int) -> bytes:
    """Return a JP2 file of 1 row of grey with `alpha`, a tile a pixel of `bits`.

    `alpha` is 1 for opacity, 2 for premultiplied; each sample is its lowest where
    `tiles` says, else its middle: 0 levels, reversible, one code-block of one pass
    (ITU-T T.800, A, B.10, D; ISO/IEC 15444-1, I.5).
    """
    width = len(tiles)
    lowest = MQ()
    # Significant by context 0, from state 4; negative by context 9, sign XOR 0
    # (D.3.1, D.3.2).
    lowest.encode(0, 1, 4)
    lowest.encode(9, 1, 0)
    data = lowest.flush()
    # Included, no missing bit-plane, 1 pass, Lblock 3 bits of length
    # (B.10.2 to B.10.7).
    packet = bytes([0b11100000 | len(data)]) + data
    siz = (38 + 3 * 2).to_bytes(2, "big") + bytes(2)
    for value in (width, 1, 0, 0, 1, 1, 0, 0):
        siz += value.to_bytes(4, "big")
    siz += (2).to_bytes(2, "big") + bytes([bits - 1, 1, 1]) * 2
    code = b"\xff\x4f\xff\x51" + siz[:2] + siz[2:]
    code += b"\xff\x52\x00\x0c\x00\x00\x00\x01\x00\x00\x04\x04\x00\x01"
    code += b"\xff\x5c\x00\x04\x20" + bytes([bits << 3])
    for index, lows in enumerate(tiles):
        body = b"".join(packet if low else b"\x00" for low in lows)
        sot = index.to_bytes(2, "big") + (14 + len(body)).to_bytes(4, "big")
        sot += b"\x00\x01"
        code += b"\xff\x90\x00\x0a" + sot + b"\xff\x93" + body
    code += b"\xff\xd9"
    ihdr = (1).to_bytes(4, "big") + width.to_bytes(4, "big") + b"\x00\x02"
    ihdr += bytes([bits - 1, 7, 0, 0])
    colr = b"\x01\x00\x00" + (17).to_bytes(4, "big")
    cdef = b"\x00\x02" + b"\x00\x00\x00\x00\x00\x01" + b"\x00\x01"
    cdef += bytes([0, alpha, 0, 0])
    header = box(b"ihdr", ihdr) + box(b"colr", colr) + box(b"cdef", cdef)
    return b"".join(
        (
            box(b"jP  ", b"\r\n\x87\n"),
            box(b"ftyp", b"jp2 \x00\x00\x00\x00jp2 "),
            box(b"jp2h", header),
            box(b"jp2c", code),
        ),
    )


def alpha(mode: int, under: bytes) -> bytes:
    """Return a page of 1 in drawing `under`, then 32 x 1 JPX grey pixels of 1 bit.

    By turns white and opaque, then black and transparent, with opacity (`mode` 1)
    or premultiplied by it (2).
    """
    image = "<< /Type /XObject /Subtype /Image /Width 32 /Height 1 "
    image += "/Filter /JPXDecode "
    image += f"/SMaskInData {mode} "
    page = "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 72 72] /Contents 4 0 R "
    return pdf(
        [
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            page + "/Resources << /XObject << /I 5 0 R >> >> >>",
            stream("<< ", under + b"72 0 0 72 0 0 cm /I Do"),
            stream(image, jpx(1, [[False, False], [True, True]] * 16, mode)),
        ],
    )


def files() -> dict[str, bytes]:
    """Return this family's files by path under tests/corpus."""
    return {
        "optimize/images-gray-copy.pdf": copied(),
        "optimize/images-jpx-alpha.pdf": alpha(1, b""),
        "optimize/images-jpx-alpha-black.pdf": alpha(1, BLACK),
        "optimize/images-jpx-premultiplied.pdf": alpha(2, b""),
        "optimize/images-jpx-premultiplied-black.pdf": alpha(2, BLACK),
    }
