"""Corpus PNG files (ISO/IEC 15948), valid and broken, and a BMP and a GIF: images/."""

import struct
import zlib
from dataclasses import dataclass, replace
from itertools import pairwise

from flate import paeth
from metadata import GREY_PROFILE, RGB_PROFILE, exif

SIGNATURE = b"\x89PNG\r\n\x1a\n"
# Samples a pixel per colour type (ISO/IEC 15948, 6.1).
CHANNELS = {0: 1, 2: 3, 3: 1, 4: 2, 6: 4}
# Adam7 passes (ISO/IEC 15948, 8.2): first column and row, then their steps.
ADAM7 = [
    (0, 0, 8, 8),
    (4, 0, 8, 8),
    (0, 4, 4, 8),
    (2, 0, 4, 4),
    (0, 2, 2, 4),
    (1, 0, 2, 2),
    (0, 1, 1, 2),
]
NAME = b"StarlightPDF test"

# Width, height and IDAT chunks of each file of random or striped samples; its name
# gives its colour type, bit depth, interlacing and whether it has tRNS.
SIZES = {
    "c0-b1": (13, 5, 3),
    "c0-b1-interlaced": (13, 11, 1),
    "c0-b2": (7, 3, 2),
    "c0-b2-interlaced": (3, 2, 3),
    "c0-b2-trns-interlaced": (9, 7, 1),
    "c0-b4": (5, 4, 1),
    "c0-b4-interlaced": (9, 9, 2),
    "c0-b8": (11, 7, 3),
    "c0-b8-interlaced": (1, 1, 1),
    "c0-b8-trns": (7, 5, 1),
    "c0-b16": (6, 5, 2),
    "c0-b16-interlaced": (10, 3, 3),
    "c0-b16-trns": (5, 3, 1),
    "c2-b8": (9, 6, 1),
    "c2-b8-interlaced": (13, 11, 2),
    "c2-b8-trns": (6, 5, 1),
    "c2-b16": (5, 5, 3),
    "c2-b16-interlaced": (7, 5, 1),
    "c2-b16-trns": (3, 3, 1),
    "c3-b1": (17, 3, 2),
    "c3-b1-interlaced": (11, 9, 3),
    "c3-b2": (6, 6, 1),
    "c3-b2-interlaced": (5, 13, 2),
    "c3-b4": (9, 2, 3),
    "c3-b4-interlaced": (13, 11, 1),
    "c3-b4-trns": (9, 4, 1),
    "c3-b8": (7, 7, 2),
    "c3-b8-interlaced": (9, 5, 3),
    "c3-b8-trns-interlaced": (5, 9, 1),
    "c4-b8": (8, 3, 1),
    "c4-b8-interlaced": (13, 11, 2),
    "c4-b16": (3, 4, 3),
    "c4-b16-interlaced": (6, 7, 1),
    "c6-b8": (7, 5, 2),
    "c6-b8-interlaced": (11, 13, 3),
    "c6-b16": (4, 3, 1),
    "c6-b16-interlaced": (5, 9, 2),
}

# Random data, as made: samples (rows top to bottom, each packed) and palettes.
SAMPLES = {
    "c0-b1-interlaced": bytes.fromhex("b6e89ab06f889c2000a06e88c358a970065804282448"),
    "c0-b1": bytes.fromhex("5688f9a0fbd0dbb06ac8"),
    "c0-b16-interlaced": bytes.fromhex(
        "6bc674df167b5f6aef4299d32e1ee75e9a4a162c68f856f31a15bac3830246c2"
        "b75b8defffb440e28e56a389220558eb46bb74e8646d43f74bc5b8e5"
    ),
    "c0-b16": bytes.fromhex(
        "df292faa1b01526cacb1e123c3782ba0a62bdd6fb8fcf093592fbe477ee55dbd"
        "94d400e2760c7f1701b3bdf834c8281939e3e1c35ef2ebba60fce3f8"
    ),
    "c0-b2-interlaced": bytes.fromhex("68bc"),
    "c0-b2": bytes.fromhex("14fcb0146234"),
    "c0-b4-interlaced": bytes.fromhex(
        "2b52036510862e2d0ea047a72092003426720b50c474943c20b76efaa6804f1f"
        "ee7b00e2517749301117531de0"
    ),
    "c0-b4": bytes.fromhex("57c4f03073b0918600b7ccd0"),
    "c0-b8-interlaced": bytes.fromhex("8c"),
    "c0-b8": bytes.fromhex(
        "ef400f7090c32c23eff502d2644eaab4c5c7bc826dd84f733278fc406c1fda20"
        "f4c681cc21e40a7bcc720de64ce8a1447a3d5f4eaee95e3bbee536c405a90020"
        "592c540812e649b309d078d995"
    ),
    "c2-b16-interlaced": bytes.fromhex(
        "9e3989b204609363f9847c92d8b6d6576ac2f92028ebf0751dacacb49377ead4"
        "4179c2242653480cc0e239cbd6f71c367a1ec17f7a5aa4eaf6e60c983cf4613f"
        "a471abef9abea9ce8b7765dbd730c8ae88320e35f54191770257de542f697943"
        "25214d11efa12ea7974566c34761b1bdb2fea543e7a0ec1d3e0147e998d6c8de"
        "a1892b8c32fccc98a24b228415892d659881ccaa1f766ada27e3ef55273b6611"
        "77a84d5ef2cff9a2ea89ff1cafaa11a456bd4a68eac543b0bdfdfa990898e6dd"
        "858038883d1aabc32dffe28d03c3b47b8bb1"
    ),
    "c2-b16": bytes.fromhex(
        "119c447d08e78665b6f3c3e26e101a9976a4c06378ee8a145cc6b0378f5a01cf"
        "1ef235179cab8642343f543ae9baeb646d452e5974df4cad0c1d37abc9f00516"
        "5c5fefe95a482717cb221a4a54bd74a77eff7587fda7d73e700df3d786df57d5"
        "ffe472f367bc96e3119df4123517c461a1d053edf94717c7de9482bb0c25c80c"
        "bf823c356b0983a81db13f9290c968944bb9078bcdc0"
    ),
    "c2-b8-interlaced": bytes.fromhex(
        "ff486e6763326adb86a6f2b4e0bb3dcb6a0a03779caa7e916d33637055bfeded"
        "4de3d15fcdb94a9fccd90d05c25a5568a8d4d720f561cd06a296ef71278d743a"
        "7bde15b816a009c4f16c09b584594c64c6ff8b292f77fddab8595bd2d9bcdce7"
        "8939397140e7a949f75ee5c625b724c1c38a1f9149ee0d0fae7ca7936a4b24f3"
        "76f33d8a4a8d292eddb1a137a776dc7ea175925a43c5fda484fed2b3dc3a4c60"
        "440e200234948972a3643c080995749b5fbfe6831cfccc9939e1de342e88532d"
        "f289e4dbfdfbc8174877b8384b14eb17fd6a1a0cd6927cedcf24ca1560373b5a"
        "80648814a7c2e81ccee914c96cf243f47a752ef470890ca245c79656714603e6"
        "ed9e0cad31e8e88134bc50ba6e317b31d8e0213deae07cb79bc941f663b5abd3"
        "3b396fa59b6fc8457aef6b0b50d093ce16aaf5e64397cb2cd02ccdf735833220"
        "6934b3fee456876a9f8267bb12cf8aca34d5a9ef7dadfb00e6ef3958e7b29acd"
        "778fd7b70e9d27efa57443ccb32d622731603d5797240b35dc1285197841e2d9"
        "6449dbd01843a7d48bc7ff3d35ec1ae40f4bb02091fbfbcab294b039ea300a46"
        "3264be48024a0718517a9a0e97"
    ),
    "c2-b8": bytes.fromhex(
        "6214f469d283c41c68e9f554fb3f1fc6e3fc5cacf91941be940ee8338dd2e9c4"
        "3bdd5ba87728d798982b74cb77ddcafa6cb6f25c4daf84aa7540971bba60c468"
        "748722c87cae49f4294c5223545ad50e5450e9ec02252776b651a6e346cdfeec"
        "0d1148c8e1141c301a4e915b91b840019dca405c177b29215643158b331b994f"
        "057bcfa8a55a4f4b6b3030732ef60ad54623f7ab8cb08cad5715e31280499493"
        "5ec4"
    ),
    "c3-b1-interlaced": bytes.fromhex("b800cb0021404880ca80c820cc60dfe0d720"),
    "c3-b1": bytes.fromhex("515a007e6980ef5b00"),
    "c3-b2-interlaced": bytes.fromhex(
        "8600594055402600544055402000128069802080a68008002800"
    ),
    "c3-b2": bytes.fromhex("566090a01140891064400060"),
    "c3-b4-interlaced": bytes.fromhex(
        "89328879241370750a673701a9601780933729a04046449435600a6006995a94"
        "784120382002817a7020a91930a8475590936504314068a02035031380305033"
        "699040a4193098394483948750"
    ),
    "c3-b4-trns": bytes.fromhex("122952956067610219a04a90a368303907a83a60"),
    "c3-b4": bytes.fromhex("19931459508841860070"),
    "c3-b8-interlaced": bytes.fromhex(
        "0600040605060301040605000000060201030006000206030501020306000500"
        "00010403050302030005000402"
    ),
    "c3-b8-trns-interlaced": bytes.fromhex(
        "0204010204020605000402040106000505040302010402060503030200040204"
        "05030105030602050204040300"
    ),
    "c3-b8": bytes.fromhex(
        "0001050000000505000400050103040103030502030206010001030004040502"
        "0104040202000302030304000303020005"
    ),
    "c4-b16-interlaced": bytes.fromhex(
        "3593c82cce112f4d184924d2d87ea342dc2ba1fd68c3bcf928708286c4d7d70a"
        "dfd15ec49a325d8c5885fc90f5cd66181445a741bc20c7c5f84807b0a122b32b"
        "05477c35a04bca638f79f0a6f494b905f697365e90754c28ddd8dc3315e50a65"
        "e3f5867d4e5c4bd3db25c71522d3d20a8121755213c1e023b720860d311fd2b6"
        "39db639d926537dad989c5db4e8a672831e30a1ff40699b7e2200b3f80d2821f"
        "44f97996da666479"
    ),
    "c4-b16": bytes.fromhex(
        "a8f682f7d298224ed5b96c226dd8e784e80d6940b8c65699678b860ac0baee05"
        "bd4ad1b7108a9bc1cbe2170008913545"
    ),
    "c4-b8-interlaced": bytes.fromhex(
        "5ac21f50297232c6ef83ca39a58d9c01c2aae2f73f6f547294f6294bb8d71ad9"
        "23295ef5ce85aef6310241b54338d08a7c40924bd5b24053c6a5117846b2be12"
        "cdf07efa54f70a8752e09992c043e472163722004b550c94d7b4d904b3ec42ab"
        "57167e5fbaca4678541fd1cf1eaed7bb908e9215a157b734c92381f10187a5a3"
        "c19d5e2300fd61c936bee96c5c78ab64e945e18ad6ba43359bf1083e2f82e9fc"
        "0a841d4825905d79f8bde0687aa35f6d235b115eec7daf964d2070eb3ddd0db5"
        "34cbbdcd2b82398a991bb8c5772ef3d53dd22193e2a0fb57deafb8f72a9711ce"
        "3e713db211d5f5fb1bda70825519669e37a91128b8222677509ee064f8b2f446"
        "28789df6d78890cc7df9089f1363bac710e0e01d6d0532f8a2ece731a62d"
    ),
    "c4-b8": bytes.fromhex(
        "bd8da55298c28c07d1c6cdd8bf117ffc3b9c3b2c9cdf189fbbd1ae0ef0ea16b0"
        "1123e83e79f43beffe54a87cf8bb461c"
    ),
    "c6-b16-interlaced": bytes.fromhex(
        "6807dcffbbf76345228b07918317923baca484f128b6567b2c077477d54c7b1c"
        "69ef92fac0d264b68b1192d2aabf296347a7f3d8d20c28b8a3695b636d3123cf"
        "258e6c4ca225d54090cf1eeafe6009221b6399166edb350e27038627b80e901b"
        "78e6eef66df0aae1f1c591db6bf98779c5d7baaccd22317b34d59ac463e3d5fe"
        "c1f620f9b2335b9bebf351a3618a7a6965031e9b3ae15400cadfbf389eaf8b79"
        "debe88537ceddd6c3d594443cd1337f096e70ae18618529e672199851674c68d"
        "2d3e2b055c20a65523f7cfbc1c94960f79834580fcc76353079b4fa9f9311d38"
        "8b768f105dcbac575dccda0c3e0deac7aad714766cee3c202a4c87a5f4e6a57c"
        "5766ba720fee657028dac9349f7e0c1648e33dc4248d1306cd36677a3793f557"
        "6f0e332d8089c7a1432083352ee64ffef1a6076bf1a39e036e5895266f3822ca"
        "306dff3f3d9c48ebea9e6e0d5a478c7dc3223769223213190bb236aac9d5c3d6"
        "7985a4a95527df4c"
    ),
    "c6-b16": bytes.fromhex(
        "db6a97cac07e5647dffb4ee21871d67db8854c3478b9f01a6b2277fad12f9217"
        "476705ec372aa2ecfe6ead41bd83f8903acf60b2cc91d07bb8a18676fa2dc7a6"
        "dd7db04661ae5289d07ad3597bedb51b1230006877427ad494b89baa0f836ead"
    ),
    "c6-b8-interlaced": bytes.fromhex(
        "cd9504496a32cabf6777bcba3c7e1113e0df8221cbb146bdf68d163ed98a297d"
        "6b4038d224c87a13fdbaa89b6e2df9406eba265a757866c27cff72cffa68815a"
        "e84b4cbabebf0ac8735d74dc7f3cc1ccdbf4aaf3ff9e6627e2d2aec0fca7b997"
        "46b63f0338167addc95f1f7c71ab69b9298f0deb692546eb2805c911de46d134"
        "848013ac91cdc952fec2ab7d4379f006578a5144b20c05104d98c5c1a045c830"
        "a2abc7b5cbe3f926148517def5a858b365e575fddc53a595538aa1d241a3a08d"
        "9f365b1de55a095b0aa8639f8637a0bf529f7916e6f9257a39dd5d43c362584a"
        "7d21cee6df31f9f0e02a8ebff826c82c20ba5c8ed00085beff90f8142581f067"
        "3b6b220fb868c8e5950d9a404a74cff9ce3520679967c463a4a37444670067e3"
        "d916569872fe78392b5086217c23b7265c10c4a0432ee4682a15d0d588debfc0"
        "56216a800cf508eea1f352628d327fb2c94a4839cd54e4cd90e80cc68a1df7fd"
        "b48c5dc9864c7803f7f5fd027fa1279f17e5ab3137dbc491d61b27176cbc0f9a"
        "f2563172df03c7782c588903516faeec45e0ef8a80c283b6fbae23c72ebb0696"
        "1081e57b1919f74c421bf564039e1699533b1343aa09233b01a0ffd8cf19def3"
        "0d0c79e333900781383e4125942d5ea540f5175cb4afa320e7f3bb4951d896b0"
        "ebf7ecac2d67f7160ec06c45061c86120e10fad49eb60364ada6561ab3f72ecd"
        "a94140d5069ec60bc3a378c6586a8ddfbc8bbead671d420952b9d24af576a549"
        "47ec745ec034765f59e664a78a19750c4a6662e611e4620ed82b2edb"
    ),
    "c6-b8": bytes.fromhex(
        "30618b4bda82240049bac05a5602f40e58d2da5728210aea1e679b02119d2554"
        "593ac21acf37070cca0c0e6123b06fd2319b4196cdc61d664ea91a798d3bd088"
        "e2f458ca23cd4af8ab3ebd49503e4a766a4508b6d24c8fc2dfcaf8d16ab8db9c"
        "ca8e4f5ad843edc4ec4fcc11dcab84fa03cf2eb637b262fed0cc3709a716468f"
        "1308a6caed99ef6f8c413bb9"
    ),
    "icc-rgb": bytes.fromhex(
        "eda6c2360f11472d94da9b7e355836402964110c2955a4f96c04e69fabc94f17"
        "1d7ad8f97b72f95cfc87a9d959"
    ),
    "icc-grey": bytes.fromhex("8adb3c34a0c1edecb39797de1bd454"),
    "orientation-6": bytes.fromhex(
        "270fb532307193aad154943f01517149387f61a16f761d9e1d4fdc193ba25769"
        "4186c5672694df6b62e3dc4bee0b75624225e18655c9d90f9f0e94d6198dca32"
        "3b5db5fcfc160a8b"
    ),
}
PALETTES = {
    "c3-b1-interlaced": bytes.fromhex("156d0a02dd50"),
    "c3-b1": bytes.fromhex("783891044ca0"),
    "c3-b2-interlaced": bytes.fromhex("4fd6fdfefdafbc791b"),
    "c3-b2": bytes.fromhex("b2a183006dff16bbfd"),
    "c3-b4-interlaced": bytes.fromhex(
        "8940f0fa1e0f08f6587c308aecdee0d0150e0f608864355180b74b3bb25fc83858"
    ),
    "c3-b4-trns": bytes.fromhex(
        "568d86dd260e69da394dfb9048a2b4188ae38d0ab86bfe7d0910fe0a362a05c876"
    ),
    "c3-b4": bytes.fromhex(
        "ec0b76fc8e5f62373abf332a0762c2cc8d016795e5d3f87ea791d0ffea72c50f47"
    ),
    "c3-b8-interlaced": bytes.fromhex("c2aae2f73f6f547294f6294bb8d71ad923295ef5ce"),
    "c3-b8-trns-interlaced": bytes.fromhex(
        "f3c200dbb7be0f98570af7f12e1ed11d12f135d55b"
    ),
    "c3-b8": bytes.fromhex("267569f9afbfaeb476392dead25bfdd59c1cb62a2b"),
}
# The 3 colours of each striped file, the second its tRNS key.
STRIPES = {
    "c0-b2-trns-interlaced": (1, 2, 3),
    "c0-b8-trns": (0xA4, 0x34, 0x70),
    "c0-b16-trns": (0x8140, 0x6769, 0xB2EA),
    "c2-b8-trns": (0x7AD2DD, 0x3ECD51, 0xAF341C),
    "c2-b16-trns": (0x27173707A556, 0xA43C6F5EA301, 0x98553CF2713A),
}


@dataclass(frozen=True)
class Image:
    """A PNG's fields and samples: rows top to bottom, each packed (7.2)."""

    width: int
    height: int
    bits: int
    colour: int
    samples: bytes
    interlaced: bool = False
    palette: bytes | None = None
    alpha: bytes | None = None
    # Chunks right after IHDR.
    extra: tuple[bytes, ...] = ()
    idats: int = 1
    level: int = 9
    # Filter types 0 to 4 in turn, else 0 throughout.
    cycled: bool = True


def chunk(kind: bytes, body: bytes) -> bytes:
    """Return a chunk (5.3): length, type, data and CRC."""
    crc = zlib.crc32(kind + body).to_bytes(4, "big")
    return len(body).to_bytes(4, "big") + kind + body + crc


def header(image: Image, interlace: int | None = None) -> bytes:
    """Return the IHDR chunk (11.2.2), of interlace method `interlace` if given."""
    method = int(image.interlaced) if interlace is None else interlace
    fields = (image.width, image.height, image.bits, image.colour, 0, 0, method)
    return chunk(b"IHDR", struct.pack(">IIBBBBB", *fields))


def packed(pixels: list[str]) -> bytes:
    """Return `pixels`, strings of bits, as a row, its last byte filled with 0."""
    bits = "".join(pixels)
    bits += "0" * (-len(bits) % 8)
    return int(bits, 2).to_bytes(len(bits) // 8, "big")


def passes(image: Image) -> list[list[bytes]]:
    """Return the image's rows, or if interlaced, each Adam7 pass's (8.2)."""
    pixel = image.bits * CHANNELS[image.colour]
    stride = -(-image.width * pixel // 8)
    samples = image.samples
    rows = [samples[at : at + stride] for at in range(0, len(samples), stride)]
    if not image.interlaced:
        return [rows]
    bits = ["".join(f"{byte:08b}" for byte in row) for row in rows]
    return [
        [
            packed(
                [
                    row[x * pixel : (x + 1) * pixel]
                    for x in range(left, image.width, across)
                ]
            )
            for row in bits[top::down]
            if left < image.width
        ]
        for left, top, across, down in ADAM7
    ]


def filtered(image: Image, rows: list[bytes], first: int) -> bytes:
    """Return `rows` each after its filter type (9.2), types cycling from `first`."""
    step = max(1, image.bits * CHANNELS[image.colour] // 8)
    out = bytearray()
    for y, row in enumerate(rows):
        kind = (first + y) % 5 if image.cycled else 0
        out.append(kind)
        up = rows[y - 1] if y else bytes(len(row))
        for i, sample in enumerate(row):
            left = row[i - step] if i >= step else 0
            corner = up[i - step] if i >= step else 0
            guesses = (0, left, up[i], (left + up[i]) // 2, paeth(left, up[i], corner))
            out.append((sample - guesses[kind]) % 256)
    return bytes(out)


def chunks(image: Image) -> list[bytes]:
    """Return the image's chunks: IHDR, extra, PLTE, tRNS, IDATs of even size, IEND."""
    rows = (filtered(image, rows, first) for first, rows in enumerate(passes(image)))
    data = zlib.compress(b"".join(rows), image.level)
    cuts = [len(data) * i // image.idats for i in range(image.idats + 1)]
    return [
        header(image),
        *image.extra,
        *([] if image.palette is None else [chunk(b"PLTE", image.palette)]),
        *([] if image.alpha is None else [chunk(b"tRNS", image.alpha)]),
        *(chunk(b"IDAT", data[start:end]) for start, end in pairwise(cuts)),
        chunk(b"IEND", b""),
    ]


def png(image: Image) -> bytes:
    """Return the file of `image`."""
    return SIGNATURE + b"".join(chunks(image))


def spliced(parts: list[bytes], at: int, *new: bytes) -> bytes:
    """Return the file of chunks `parts`, `new` inserted before `parts[at]`."""
    return SIGNATURE + b"".join([*parts[:at], *new, *parts[at:]])


def striped(width: int, height: int, size: int, colours: tuple[int, ...]) -> bytes:
    """Return rows of `size`-bit pixels, pixel (x, y) `colours[(x - y) % 3]`."""
    return b"".join(
        packed([f"{colours[(x - y) % 3]:0{size}b}" for x in range(width)])
        for y in range(height)
    )


def made(name: str, width: int, height: int, idats: int) -> Image:
    """Return the image `name` of SIZES."""
    kind, depth, *rest = name.split("-")
    colour, bits = int(kind[1:]), int(depth[1:])
    image = Image(width, height, bits, colour, b"", "interlaced" in rest, idats=idats)
    if name in STRIPES:
        # tRNS (11.3.2.1): the key's samples, 2 bytes each.
        key = STRIPES[name][1]
        parts = [key >> bits * i & (1 << bits) - 1 for i in range(CHANNELS[colour])]
        alpha = b"".join(part.to_bytes(2, "big") for part in reversed(parts))
        pixels = striped(width, height, bits * CHANNELS[colour], STRIPES[name])
        return replace(image, samples=pixels, alpha=alpha)
    image = replace(image, samples=SAMPLES[name], palette=PALETTES.get(name))
    if "trns" in rest:
        # Alpha for all entries but the last 2.
        entries = len(PALETTES[name]) // 3 - 2
        return replace(image, alpha=bytes((3 + 97 * i) % 256 for i in range(entries)))
    return image


def iccp(profile_: bytes, name: bytes = NAME, method: int = 0) -> bytes:
    """Return an iCCP chunk (11.3.3.3) of `profile_`, zlib's default level."""
    return chunk(b"iCCP", name + b"\0" + bytes([method]) + zlib.compress(profile_, 6))


def phys(unit: int) -> bytes:
    """Return a pHYs chunk (11.3.5.3) of 10000 by 5000 pixels a `unit`."""
    return chunk(b"pHYs", struct.pack(">IIB", 10000, 5000, unit))


def valid() -> dict[str, Image]:
    """Return the valid images by name."""
    images = {name: made(name, *size) for name, size in SIZES.items()}
    profiled = iccp(RGB_PROFILE)
    # A row of bytes (i * 37 + 11) mod 256 (tests/conformance/draw_image.tsv).
    ramp = bytes((i * 37 + 11) % 256 for i in range(70000 // 8))
    # Samples x(n + 1) = (1103515245 x(n) + 12345) mod 2^31, from x(0) = 1, each >> 23.
    lcg = [1]
    for _ in range(64 * 64 * 3):
        lcg.append((1103515245 * lcg[-1] + 12345) % 2**31)
    return images | {
        "c0-b1-max-width": Image(65536, 1, 1, 0, ramp[: 65536 // 8]),
        "c0-b1-wide": Image(70000, 1, 1, 0, ramp),
        "c2-b8-large": Image(
            64, 64, 8, 2, bytes(x >> 23 for x in lcg[1:]), cycled=False
        ),
        "icc-grey": Image(5, 3, 8, 0, SAMPLES["icc-grey"], extra=(iccp(GREY_PROFILE),)),
        "icc-rgb": Image(5, 3, 8, 2, SAMPLES["icc-rgb"], extra=(profiled,)),
        # pHYs (11.3.5.3): 10000 by 5000 a metre, or of no unit.
        "phys-metre": replace(made("c0-b8", 11, 7, 1), extra=(phys(1),)),
        "phys-no-unit": replace(made("c0-b8", 11, 7, 1), extra=(phys(0),)),
        "orientation-6": Image(
            6, 4, 8, 2, SAMPLES["orientation-6"], extra=(chunk(b"eXIf", exif(6)),)
        ),
    }


def past_end(whole: bytes) -> bytes:
    """Return `whole` cut 1 byte past its eXIf chunk, whose length runs past the end.

    As found, the chunk's type is also nXIf and its Make offset 49.
    """
    at = whole.index(b"eXIf") - 4
    cut = bytearray(whole[: at + 4 + 4 + 64 + 4 + 1])
    cut[at : at + 5] = (0x65400000).to_bytes(4, "big") + b"n"
    cut[at + 8 + 18 : at + 8 + 22] = (49).to_bytes(4, "big")
    return bytes(cut)


def broken(images: dict[str, Image]) -> dict[str, bytes]:
    """Return the broken files by name, most an edit of a valid one."""
    grey, truecolour, indexed = images["c0-b8"], images["c2-b8"], images["c3-b8"]
    plain = replace(images["icc-rgb"], extra=())
    profiled = iccp(RGB_PROFILE)
    g, i = chunks(grey), chunks(indexed)
    ramp = bytes(range(6))
    return {
        # CR made LF.
        "bad-signature": SIGNATURE.replace(b"\r", b"\n") + b"".join(g),
        "chunk-past-end": past_end(png(images["orientation-6"])),
        # A type byte not a letter (5.4).
        "chunk-type": spliced(g, 1, chunk(b"a1bc", b"")),
        # IHDR's CRC, its low bit flipped.
        "crc": spliced(g[1:], 0, g[0][:-1] + bytes([g[0][-1] ^ 1])),
        # A zlib header, then a last block of reserved type 3 (RFC 1951, 3.2.3).
        "damaged": spliced(
            [chunk(b"IDAT", b"x\x01\x07\0\0\0"), chunk(b"IEND", b"")],
            0,
            header(Image(4, 4, 8, 2, b"")),
        ),
        "height-zero": png(Image(1, 0, 8, 0, b"", level=6)),
        "icc-mismatch": png(replace(grey, extra=(profiled,))),
        "iccp-after-plte": spliced(i, 2, profiled),
        "iccp-empty-name": png(replace(plain, extra=(iccp(RGB_PROFILE, b""),))),
        "iccp-method": png(replace(plain, extra=(iccp(RGB_PROFILE, method=1),))),
        "iccp-name-unterminated": png(
            replace(plain, extra=(chunk(b"iCCP", b"a" * 90),))
        ),
        "iccp-twice": png(replace(plain, extra=(profiled, profiled))),
        "idat-after-other-chunk": spliced(
            g, -1, chunk(b"tEXt", b"k\0v"), chunk(b"IDAT", b"")
        ),
        # IHDR's length 99, not 13.
        "ihdr-length": spliced(g[1:], 0, (99).to_bytes(4, "big") + g[0][4:]),
        "ihdr-twice": spliced(g, 1, g[0]),
        "interlace-2": spliced(g[1:], 0, header(grey, 2)),
        # Index 5 of 2 entries.
        "palette-index": png(Image(1, 1, 8, 3, b"\x05", palette=bytes(6), level=6)),
        "plte-257-entries": png(
            replace(indexed, palette=bytes(7 * i % 256 for i in range(257 * 3)))
        ),
        "plte-after-idat": spliced(chunks(truecolour), -1, chunk(b"PLTE", ramp)),
        "plte-after-trns": spliced(
            chunks(replace(truecolour, alpha=bytes(6))), 2, chunk(b"PLTE", ramp)
        ),
        "plte-empty": png(replace(truecolour, palette=b"")),
        "plte-in-grey": png(replace(grey, palette=ramp)),
        "plte-length": png(replace(indexed, palette=PALETTES["c3-b8"] + b"\0")),
        # 3 entries for 1-bit indices.
        "plte-too-many": png(
            replace(images["c3-b1"], palette=PALETTES["c3-b1"] + bytes(3))
        ),
        "plte-twice": spliced(i, 2, i[1]),
        # 6 of 7 rows.
        "rows-missing": spliced(
            chunks(replace(grey, samples=grey.samples[: 6 * 11], level=6, idats=1))[1:],
            0,
            g[0],
        ),
        "trns-after-idat": spliced(g, -1, chunk(b"tRNS", b"\0\1")),
        "trns-in-alpha": png(replace(images["c6-b8"], alpha=bytes(6))),
        "trns-length": png(replace(grey, alpha=b"\0\1\0\2")),
        # 8 entries for 7 in PLTE.
        "trns-past-plte": png(replace(indexed, alpha=bytes(range(0, 256, 32)))),
        "trns-too-long": png(
            Image(1, 1, 8, 3, b"\0", palette=bytes(768), alpha=bytes(257), level=6)
        ),
        "trns-twice": spliced(
            chunks(replace(grey, alpha=b"\0\1")), 2, chunk(b"tRNS", b"\0\2")
        ),
        # A critical chunk (5.4) no decoder knows.
        "unknown-critical-chunk": spliced(g, 1, chunk(b"ABCD", b"")),
    }


def bmp() -> bytes:
    """Return a 2 x 2 24-bit BMP, each row red then blue (BGR), padded to 4 bytes."""
    pixels = (b"\0\0\xff" + b"\xff\0\0" + bytes(2)) * 2
    # Header size, width, height, planes, bits, compression, image size, 72 dpi.
    info = struct.pack(
        "<IiiHHIIiiII", 40, 2, 2, 1, 24, 0, len(pixels), 2835, 2835, 0, 0
    )
    start = 14 + len(info)
    return b"BM" + struct.pack("<I4xI", start + len(pixels), start) + info + pixels


def gif() -> bytes:
    """Return a 1 x 1 GIF89a of colour 0 of 2, black and white."""
    screen = struct.pack("<HHBBB", 1, 1, 0x80, 0, 0) + b"\0\0\0\xff\xff\xff"
    # LZW, 2-bit minimum: 3-bit codes clear (4), 0 and end (5), low bits first.
    codes = 4 | 0 << 3 | 5 << 6
    data = bytes([2, 2]) + codes.to_bytes(2, "little") + b"\0"
    return (
        b"GIF89a" + screen + b"," + struct.pack("<HHHHB", 0, 0, 1, 1, 0) + data + b";"
    )


def files() -> dict[str, bytes]:
    """Return every images/ file but the JPEGs and pages.pdf, by path."""
    images = valid()
    found = {f"{name}.png": png(image) for name, image in images.items()}
    found |= {f"{name}.png": data for name, data in broken(images).items()}
    found |= {"other.bmp": bmp(), "other.gif": gif()}
    return {f"images/{name}": data for name, data in found.items()}
