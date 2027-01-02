"""Writes the corpus files the generators claim. Usage: generate.py DIR.

DIR/optimize/gray-mesh-bits.pdf is tests/corpus/optimize/gray-mesh-bits.pdf, and so on;
`generate.py tests/corpus` rebuilds them in place.
"""

import pathlib
import re
import sys
import zlib

import annotate
import blocks
import bookmarks
import carry
import content
import convert
import damaged
import document
import draw
import edit
import edit_annotations
import edit_bidi
import edit_content
import edit_failures
import edit_fonts
import edit_layout
import edit_seeds
import edit_style
import fallback
import flate
import fn
import fonts
import forms
import gray
import images
import impose
import insert
import jpeg
import kids
import lost
import malformed
import masks
import mesh
import parse
import png
import redact
import reduce
import repair
import replace_seeds
import rfc3454
import rgb8
import runs
import salvage
import save
import search
import security
import seeds
import shape
import shape_seeds
import signatures
import split
import stamp
import text
import tiff
import unread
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
        annotate.files(),
        blocks.files(),
        bookmarks.files(),
        carry.files(),
        content.files(),
        convert.files(),
        damaged.files(),
        document.files(),
        draw.files(),
        edit.files(),
        edit_annotations.files(),
        edit_bidi.files(),
        edit_content.files(),
        edit_failures.files(),
        edit_fonts.files(),
        edit_layout.files(),
        edit_seeds.files(),
        edit_style.files(),
        fallback.files(),
        flate.files(),
        fn.files(),
        fonts.files(),
        forms.files(),
        gray.files(),
        images.files(),
        impose.files(),
        insert.files(),
        jpeg.files(),
        kids.files(),
        lost.files(),
        malformed.files(),
        masks.files(),
        mesh.files(),
        parse.files(),
        png.files(),
        redact.files(),
        reduce.files(),
        repair.files(),
        replace_seeds.files(),
        rfc3454.files(),
        rgb8.files(),
        runs.files(),
        salvage.files(),
        save.files(),
        search.files(),
        security.files(),
        seeds.files(),
        shape.files(),
        shape_seeds.files(),
        signatures.files(),
        split.files(),
        stamp.files(),
        text.files(),
        tiff.files(),
        unread.files(),
        xref.files(),
    ):
        for name, data in family.items():
            path = root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data)


if __name__ == "__main__":
    main()
