"""Builds and packs the npm package into target/javascript, as its tests install it.

Usage: javascript-package.py [--main], which it passes on to wasm-package.py.
"""

import json
import os
import sys
from pathlib import Path

import lib

OUT = Path("target/javascript")


def describe() -> None:
    """Add to package.json what bindings/javascript/Cargo.toml states, as npm does."""
    path = OUT / "metadata.json"
    with path.open("wb") as file:
        lib.run("cargo metadata --locked --no-deps --format-version 1", stdout=file)
    metadata: dict[str, list[dict[str, object]]] = json.loads(path.read_bytes())
    crate = next(
        package
        for package in metadata["packages"]
        if package["name"] == "starlightpdf-javascript"
    )
    manifest = OUT / "package" / "package.json"
    fields: dict[str, object] = json.loads(manifest.read_bytes())
    for key in ("version", "description", "keywords", "homepage", "license"):
        fields[key] = crate[key]
    fields["repository"] = {"type": "git", "url": f"git+{crate['repository']}.git"}
    text = json.dumps(fields, indent=2, ensure_ascii=False)
    manifest.write_text(f"{text}\n", encoding="utf-8", newline="\n")


os.chdir(lib.ROOT)
lib.need("wasm-bindgen", "javascript")
lib.need_node_24()
lib.run("python3 ci/wasm-package.py", OUT, *sys.argv[1:])
describe()
lib.run("npm pack --pack-destination ..", cwd=OUT / "package")
