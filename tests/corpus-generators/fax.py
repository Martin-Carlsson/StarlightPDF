"""A Group 3 and Group 4 fax encoder (ITU-T T.4, T.6) for corpus files."""

# Codes of the runs the files need, by colour, 0 white (T.4, Tables 2 and 3).
RUNS = (
    {0: "00110101", 4: "1011", 5: "1100", 8: "10011"},
    {0: "0000110111", 3: "10", 4: "011", 8: "000101"},
)
EOL = "000000000001"
# By b1 - a1 (T.4, Table 4).
VERTICAL = {
    0: "1",
    1: "010",
    2: "000010",
    3: "0000010",
    -1: "011",
    -2: "000011",
    -3: "0000011",
}

# A row, 1 black.
Row = list[int]


def change(row: Row, at: int, colour: int) -> int:
    """Return the first pixel from `at` on that is not `colour`, or the row's end."""
    return next((x for x in range(at, len(row)) if row[x] != colour), len(row))


def line(row: Row) -> str:
    """Return the one-dimensional codes of `row` (T.4, 4.1)."""
    bits, at, colour = "", 0, 0
    while at < len(row):
        end = change(row, at, colour)
        bits += RUNS[colour][end - at]
        at, colour = end, 1 - colour
    return bits


def below(row: Row, over: Row) -> str:
    """Return the two-dimensional codes of `row` under `over` (T.4, 4.2)."""
    bits, at, colour = "", 0, 0
    while at < len(row):
        a1 = change(row, at, colour)
        # Past a0, or from the first pixel on, of the colour opposite a0's.
        start = at + 1 if at else 0
        while start < len(over) and (
            over[start] == colour or (over[start - 1] if start else 0) != colour
        ):
            start += 1
        b1, b2 = start, change(over, start, 1 - colour)
        if b2 < a1:
            bits += "0001"
            at = b2
        elif b1 - a1 in VERTICAL:
            bits += VERTICAL[b1 - a1]
            at, colour = a1, 1 - colour
        else:
            a2 = change(row, a1, 1 - colour)
            bits += "001" + RUNS[colour][a1 - at] + RUNS[1 - colour][a2 - a1]
            at = a2
    return bits


def filled(bits: str) -> bytes:
    """Return `bits`, the last byte filled with 0."""
    bits += "0" * (-len(bits) % 8)
    return int(bits, 2).to_bytes(len(bits) // 8, "big")


def group3(rows: list[Row], *, k: int = 1, aligned: bool = False) -> bytes:
    """Return `rows` in Group 3, each after an EOL, every `k`th one-dimensional.

    With `k` over 1 a tag bit follows each EOL (T.4, 4.2.2); `aligned`, each EOL ends
    on a byte boundary.
    """
    bits = ""
    for y, row in enumerate(rows):
        if aligned:
            bits += "0" * ((4 - len(bits)) % 8)
        bits += EOL
        if k > 1:
            bits += "0" if y % k else "1"
        bits += below(row, rows[y - 1]) if y % k else line(row)
    return filled(bits)


def group4(rows: list[Row]) -> bytes:
    """Return `rows` in Group 4, EOFB last (T.6, 2.2, 2.4.1.1)."""
    over = [[0] * len(rows[0]), *rows]
    return filled("".join(map(below, rows, over)) + EOL * 2)
