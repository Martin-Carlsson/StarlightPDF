"""RFC 3454's tables, from Python's stringprep, for the core crate's unit tests."""

import stringprep
import sys

TABLES = {
    "A.1": stringprep.in_table_a1,
    "B.1": stringprep.in_table_b1,
    "C.1.2": stringprep.in_table_c12,
    "C.2.1": stringprep.in_table_c21,
    "C.2.2": stringprep.in_table_c22,
    "C.3": stringprep.in_table_c3,
    "C.4": stringprep.in_table_c4,
    "C.6": stringprep.in_table_c6,
    "C.7": stringprep.in_table_c7,
    "C.8": stringprep.in_table_c8,
    "C.9": stringprep.in_table_c9,
}


def tables() -> bytes:
    """Return a line for each range of each table: name, first and last code point."""
    lines = []
    for name, holds in TABLES.items():
        first = None
        for code in range(sys.maxunicode + 2):
            held = code <= sys.maxunicode and holds(chr(code))
            if held and first is None:
                first = code
            elif not held and first is not None:
                lines.append(f"{name} {first:04X} {code - 1:04X}\n")
                first = None
    return "".join(lines).encode()


def files() -> dict[str, bytes]:
    """Return the file's path under tests/corpus and its bytes."""
    return {"stringprep/tables.txt": tables()}
