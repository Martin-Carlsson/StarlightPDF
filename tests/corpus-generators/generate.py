"""Writes the corpus files the generators claim. Usage: generate.py DIR.

DIR/optimize/gray-mesh-bits.pdf is tests/corpus/optimize/gray-mesh-bits.pdf, and so on;
`generate.py tests/corpus` rebuilds them in place.
"""

import pathlib
import re
import sys
import zlib

import bookmarks
import content
import damaged
import document
import fallback
import flate
import fn
import gray
import images
import insert
import malformed
import masks
import mesh
import parse
import redact
import security
import seeds
import xref


def main() -> None:
    """Write every claimed file under the directory argument."""
    match sys.argv:
        case [_, directory]:
            root = pathlib.Path(directory)
        case _:
            sys.exit(__doc__)
    # zlib-ng and others compress differently; classic zlib reports a bare version.
    if not re.fullmatch(r"[0-9.]+", zlib.ZLIB_RUNTIME_VERSION):
        sys.exit(f"generate.py: needs classic zlib, not {zlib.ZLIB_RUNTIME_VERSION}")
    for family in (
        bookmarks.files(),
        content.files(),
        damaged.files(),
        document.files(),
        fallback.files(),
        flate.files(),
        fn.files(),
        gray.files(),
        images.files(),
        insert.files(),
        malformed.files(),
        masks.files(),
        mesh.files(),
        parse.files(),
        redact.files(),
        security.files(),
        seeds.files(),
        xref.files(),
    ):
        for name, data in family.items():
            path = root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data)


if __name__ == "__main__":
    main()
