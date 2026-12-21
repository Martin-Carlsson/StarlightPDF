"""Fails unless every save digest list in DIR agrees; see ci/save-digests.sh.

Usage: digests.py DIR NAME... DIR holds one directory per CI artifact, each with
one `*.txt` list of lines: case, tab, file and options, tab, SHA-256. Each NAME
is an artifact the run must have. No NAME and no list passes.
"""

import pathlib
import sys


def read(path: pathlib.Path) -> dict[str, str]:
    """Return the list at `path`, case to digest."""
    return dict(line.rsplit("\t", 1) for line in path.read_text().splitlines())


def main() -> None:
    """Compare the lists, naming each case that differs or is missing."""
    base, names = pathlib.Path(sys.argv[1]), sys.argv[2:]
    lists = {path.parent.name: read(path) for path in sorted(base.glob("*/*.txt"))}
    # A lone artifact downloads into DIR itself.
    if len(names) == 1:
        lists.update((names[0], read(path)) for path in base.glob("*.txt"))
    errors = [f"{name}: no list" for name in names if name not in lists]
    for case in sorted({case for digests in lists.values() for case in digests}):
        groups: dict[str, list[str]] = {}
        for name, digests in lists.items():
            groups.setdefault(digests.get(case, "missing"), []).append(name)
        if len(groups) > 1:
            errors += [f"{case}: {d}: {' '.join(n)}" for d, n in groups.items()]
    if errors:
        sys.exit("\n".join(errors))


if __name__ == "__main__":
    main()
