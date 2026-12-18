"""Entropy-coded data of the JPEG corpus files, and the code tables made for it.

The pixels behind it are lost, so it is kept as written (ITU-T T.81, F.1.2, G.1.2).
"""

from typing import NamedTuple

# A Huffman table: class and destination, codes of each length, symbols (B.2.4.2).
Table = tuple[int, tuple[int, ...], str]


class Scan(NamedTuple):
    """A scan's code tables, header fields (B.2.3) and data."""

    tables: tuple[Table, ...]
    components: tuple[tuple[int, int], ...]
    start: int
    end: int
    approximation: int
    data: bytes


BASELINE_GREY = bytes.fromhex(
    "c3f14f8561f875f0c746f83fa2c7343e2ff17c105c6a2f0c52a2db68e5d95c09"
    "55946e9a48bcad98706213870bb90b747e30f8c5ac7ecde6c3c03f0db41d175c"
    "d734f8525f113ebfa6cf24503cb1c725b4713473c459fcb66773865c3c4036e0"
    "eab041ff0027d1e38fae93ff00a6cb2ae3342ff92b7f19bfec74d57ff4b27a"
)


BASELINE_RGB = bytes.fromhex(
    "6cda65c788f5bb6f879616863d234cb9469d9216df248b98dfe6217685632441"
    "46430f359890c98c9d6d354f881a9b47a569f6b71a3e991adbda9b849995d492"
    "7cdd8766d775d8c700617cb43cc64993e187fc8a1e36ff00b03cbffa40f5da7c"
    "13ff00916ef7febf66ff00d0cd563717478770b5b1d88a5edd61614e6d3938ba"
    "9571128a9d493b35749a51f75dbde49da565cf8ead5b24956965f2f673a555e1"
    "a125bc634f99ce5adfdfab2d5be8af15a356"
)


ICC_RGB = bytes.fromhex(
    "bfe24d3add6e2dbc170fd9a0d274e8c4d7b33b45b239950890b484b61563668f"
    "a261bcf2df7171cf78ba297c637f00d0e3b7b9d26c6048201a846e808c64c813"
    "cc1b59ce4f2aa7cb10e4022a1f853ff227f8cffec112ff00e90b5763f08bfe40"
    "7a8ffd846e3ff43358e6159e4186c463ea255a58584276968aa54c44a2a7395b"
    "aa4ed1b691574b49332c6626a64bed63819384e8d47868495bdd8c2ee734adf1"
    "d592d5b7a45f26a926bf"
)


ICC_GREY = bytes.fromhex(
    "cdd574b1f07be1be8ff0abc3b0795e2ff18590fed277b1122db68d20961976bb"
    "6144933298d701caa2ca7f76c6263a3e25f8d7e21fd9ab5183e1ff00c3af0a68"
    "3ad5d69f6704daddceb96d732f933ca9e64502049211f2c4c92170d22b79caa3"
    "698db72e9fff0027e3e35ffaeba37fe9aad2b83b1ff92aff0017ff00ec72d57f"
    "f4b26a"
)


ORIENTATION = bytes.fromhex(
    "e7fe31eb47c2fa168fe1db3b2b46d292286f4c534658b4a5ae23049ce40558ce"
    "00c7323939f97694515f5d91d2a73c3d49ce29b756addb5abfde4b73ec720c5e"
    "230793e12186a928270bda2da57bbd74ebe67f"
)


BASELINE_CMYK = (
    Scan(
        (
            (0x00, (0, 0, 6), "02 03 04 05 06 07"),
            (
                0x10,
                (0, 0, 0, 0, 31),
                (
                    "00 01 02 03 04 05 06 07 11 12 13 14 15 21 22 31 "
                    "32 33 35 36 37 41 51 71 75 81 82 84 b1 b3 c1"
                ),
            ),
        ),
        ((1, 0), (2, 0), (3, 0), (4, 0)),
        0,
        63,
        0x00,
        bytes.fromhex(
            "097e2068746c496a6d49caa34383218e092ac6c50e0d86253090830954539141"
            "0a0910c20c40413e104e9f08021438452a8b1238d891211a034c494a10908308"
            "21434323a10618a44682148254100911c14d841080c370122100f22128904722"
            "128af30e441f1d1a1e1c0d7459928589084861a21431c0820820d2842c240409"
            "0830d04430848618618619c4b648b72a46c64822c499c33e4712948e28746c50"
            "628744862431410a1b101a018b0830c3121862c5061229830c20c50610605c48"
            "2b8b22788181c2d0b62399d1908684844621082386382c6c43c109142420c484"
            "368041090c2121221841068061090c24008cb02015a2c48d0e9ae2e89a36598e"
            "a22858c90890361081909a4040618620526156861068368048a0886021892b08"
            "449248c15e52920d592420c4864a248e10d701081483494484243086c4861842"
            "830826c30eb14290090094e5993074709424ef8a11b10441a16907c7c48b1010"
            "6382910c5041063a382820c70309306d221a508504f2210238686918a2c508fd"
            "e240ec754f1acdb723a0693054785c62a3bd43405a7cb1a3fabd008f02580b3e"
            "41559e14b81dc1826071b340b0c587ba8640b4626a99bc2c8fd4241f"
        ),
    ),
)


PROGRESSIVE_GREY = (
    Scan(
        ((0x00, (1, 1, 1), "05 02 04"),),
        ((1, 0),),
        0,
        0,
        0x01,
        bytes.fromhex("c28c0b"),
    ),
    Scan(
        ((0x10, (0, 1, 4, 3), "04 00 01 03 05 06 35 36"),),
        ((1, 0),),
        1,
        5,
        0x02,
        bytes.fromhex("2856aeac32e26c6d377506db"),
    ),
    Scan(
        (
            (
                0x10,
                (0, 2, 0, 5, 1, 9),
                "01 03 00 02 04 05 11 71 13 22 41 61 74 83 b2 b3 c1",
            ),
        ),
        ((1, 0),),
        6,
        63,
        0x02,
        bytes.fromhex(
            "4d9d208abab0266601dd4ebcc8c69989282da84bdeb19a8dbac903201940c11c"
            "3e45776bd7245e7ad6f998"
        ),
    ),
    Scan(
        ((0x10, (1, 1, 1, 0, 3), "01 11 21 10 31 41"),),
        ((1, 0),),
        1,
        63,
        0x21,
        bytes.fromhex("5a5f84288e137237d652c4d8abca02a695ecdd5a1c4cc7"),
    ),
    Scan(
        (),
        ((1, 0),),
        0,
        0,
        0x10,
        bytes.fromhex("5f"),
    ),
    Scan(
        ((0x10, (1, 1, 1, 0, 3), "01 11 00 10 41 a1"),),
        ((1, 0),),
        1,
        63,
        0x10,
        bytes.fromhex("6507b7448474394934e20d036bc53a8e40c869ece1e5"),
    ),
)


PROGRESSIVE_RGB = (
    Scan(
        ((0x00, (0, 3, 1), "01 02 04 05"), (0x01, (1, 1), "01 03")),
        ((1, 0), (2, 16), (3, 16)),
        0,
        0,
        0x01,
        bytes.fromhex("1236d33f"),
    ),
    Scan(
        ((0x10, (0, 2, 2, 3), "03 05 01 34 02 04 13"),),
        ((1, 0),),
        1,
        5,
        0x02,
        bytes.fromhex("91e5b063756045951256"),
    ),
    Scan(
        ((0x11, (0, 2, 1, 3, 5), "01 02 04 00 03 11 12 13 51 71 d1"),),
        ((3, 1),),
        1,
        63,
        0x01,
        bytes.fromhex("beef08b98e74956db0780b9c9ed8f95f"),
    ),
    Scan(
        ((0x11, (0, 2, 1, 3, 5, 1), "02 03 01 11 12 51 00 05 13 21 31 c1"),),
        ((2, 1),),
        1,
        63,
        0x01,
        bytes.fromhex("73436e51bd837f140cfb4b89931529f9d673af"),
    ),
    Scan(
        (
            (
                0x10,
                (0, 1, 3, 1, 6, 7),
                "02 00 01 03 11 04 05 12 21 31 91 51 61 72 73 b2 d1 f0",
            ),
        ),
        ((1, 0),),
        6,
        63,
        0x02,
        bytes.fromhex("1bbc06914659e5abe9edb7548a3128636c238abbfdcb82b6f65fc11f5baf"),
    ),
    Scan(
        ((0x10, (1, 0, 2, 2, 2, 3), "01 11 21 00 51 31 f0 41 61 71"),),
        ((1, 0),),
        1,
        63,
        0x21,
        bytes.fromhex("8dbb2c7216ba8868f367930a41284c4f4a8521f90c779be743bc"),
    ),
    Scan(
        (),
        ((1, 0), (2, 0), (3, 0)),
        0,
        0,
        0x10,
        bytes.fromhex("03"),
    ),
    Scan(
        ((0x11, (1, 1, 1, 1, 1), "01 11 21 41 31"),),
        ((3, 1),),
        1,
        63,
        0x10,
        bytes.fromhex("a20737b436bdcbc28c49"),
    ),
    Scan(
        ((0x11, (1, 1, 1), "01 11 21"),),
        ((2, 1),),
        1,
        63,
        0x10,
        bytes.fromhex("981aa2908644a086930320"),
    ),
    Scan(
        ((0x10, (1, 1, 1, 1, 0, 3), "01 11 21 00 31 51 f0"),),
        ((1, 0),),
        1,
        63,
        0x10,
        bytes.fromhex("57faf523510411416245c9082895dfcda8129d4bd9fe37bf7f"),
    ),
)


PROGRESSIVE_CMYK = (
    Scan(
        ((0x00, (0, 2, 3, 1), "01 03 02 04 05 06"),),
        ((1, 0), (2, 0), (3, 0), (4, 0)),
        0,
        0,
        0x01,
        bytes.fromhex("06737a40cdb751c795d87f"),
    ),
    Scan(
        ((0x10, (0, 1, 3, 5), "03 00 01 02 04 05 11 33 35"),),
        ((1, 0),),
        1,
        5,
        0x02,
        bytes.fromhex("3e1da4324d54746e1bbf"),
    ),
    Scan(
        ((0x10, (0, 2, 3, 1), "00 03 02 05 11 33"),),
        ((2, 0),),
        1,
        5,
        0x02,
        bytes.fromhex("d8a98c82caa2c3bf"),
    ),
    Scan(
        ((0x10, (1, 0, 2, 3), "02 04 05 13 34 35"),),
        ((3, 0),),
        1,
        5,
        0x02,
        bytes.fromhex("29123185039f47a9"),
    ),
    Scan(
        ((0x10, (0, 2, 2, 3), "01 03 02 05 13 31 34"),),
        ((4, 0),),
        1,
        5,
        0x02,
        bytes.fromhex("9646a92c99373b1cbf"),
    ),
    Scan(
        ((0x10, (0, 1, 2, 4, 7), "01 02 11 00 03 04 13 10 12 22 73 91 b1 d1"),),
        ((1, 0),),
        6,
        63,
        0x02,
        bytes.fromhex("bb5ab7043da0e398066cd4d386d28caede448dd4f787"),
    ),
    Scan(
        ((0x10, (0, 1, 3, 1, 9), "01 00 02 04 03 10 21 34 41 61 82 91 c1 d1"),),
        ((2, 0),),
        6,
        63,
        0x02,
        bytes.fromhex("68c4497700e9ea065d678a8726385ca5edeecf"),
    ),
    Scan(
        ((0x10, (0, 2, 2, 1, 4, 3), "01 02 00 03 04 12 22 73 b1 42 d1 f1"),),
        ((3, 0),),
        6,
        63,
        0x02,
        bytes.fromhex("6af054904eeb1bdc615d2d94de4c5357c97729e84b394f427f"),
    ),
    Scan(
        ((0x10, (0, 1, 2, 2, 11), "01 00 02 04 31 03 11 12 15 24 32 51 71 73 81 b1"),),
        ((4, 0),),
        6,
        63,
        0x02,
        bytes.fromhex("01987876e5ac4f64ebbe8059133af6668a86e26f8b"),
    ),
    Scan(
        ((0x10, (0, 2, 1, 3, 5), "01 11 21 00 10 51 41 61 a1 b1 f0"),),
        ((1, 0),),
        1,
        63,
        0x21,
        bytes.fromhex("10208888635417b7340d4b2181822308eabc8c6c7f"),
    ),
    Scan(
        ((0x10, (0, 2, 1, 4, 3), "01 31 11 00 10 21 41 51 61 71"),),
        ((2, 0),),
        1,
        63,
        0x21,
        bytes.fromhex("2101851b6997ae35458c99188ea8c9b85f"),
    ),
    Scan(
        ((0x10, (0, 1, 4, 2, 3), "01 11 21 31 61 00 10 81 91 d1"),),
        ((3, 0),),
        1,
        63,
        0x21,
        bytes.fromhex("7cccb84e68b03ac068aa20682327d3b41b7f"),
    ),
    Scan(
        ((0x10, (0, 2, 1, 4, 3), "01 11 00 21 31 41 51 81 b1 f0"),),
        ((4, 0),),
        1,
        63,
        0x21,
        bytes.fromhex("7ec08888c13619c54ef30221190c8aaf736e1ceccf6349"),
    ),
    Scan(
        (),
        ((1, 0), (2, 0), (3, 0), (4, 0)),
        0,
        0,
        0x10,
        bytes.fromhex("2098"),
    ),
    Scan(
        ((0x10, (1, 0, 2, 2, 3), "01 11 31 00 10 51 81 b1"),),
        ((1, 0),),
        1,
        63,
        0x10,
        bytes.fromhex("9f3620202540944961c8c17009ea500880204a0c222354a8efdc"),
    ),
    Scan(
        ((0x10, (1, 1, 0, 3, 0, 3), "01 11 00 21 31 61 71 f0"),),
        ((2, 0),),
        1,
        63,
        0x10,
        bytes.fromhex("06108202ad18d21760375a655658a16a35f308cdc2caf3f3dcf4f4e7"),
    ),
    Scan(
        ((0x10, (1, 1, 1, 0, 3), "01 11 21 10 31 41"),),
        ((3, 0),),
        1,
        63,
        0x10,
        bytes.fromhex("623c8a4d3a8060c259512aa1f1aa2259042220d5f604e37a2f"),
    ),
    Scan(
        ((0x10, (1, 1, 0, 2, 3, 1), "01 11 00 21 10 31 71 f0"),),
        ((4, 0),),
        1,
        63,
        0x10,
        bytes.fromhex("dd0a04520989552c5a450e4513fb6881228ad560754cfbbde217"),
    ),
)
