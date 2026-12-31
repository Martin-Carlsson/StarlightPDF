"""Builds and packs the npm package into target/javascript, as its tests install it.

Given STARLIGHTPDF_PACKAGE, the path of a package CI built, it takes that one instead.
"""

import json
import os
import shutil
import sys
from hashlib import sha256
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


def build() -> None:
    """Build and pack the package, and print its SHA-256."""
    lib.need("wasm-bindgen", "javascript")
    lib.run("python3 ci/wasm-package.py", OUT)
    describe()
    lib.run("npm pack --pack-destination ..", cwd=OUT / "package")
    [package] = OUT.glob("*.tgz")
    sys.stdout.write(f"package sha256 {sha256(package.read_bytes()).hexdigest()}\n")


def take(package: Path) -> None:
    """Make `package` the only file of target/javascript."""
    # Read first, as it may be there.
    content = package.read_bytes()
    if OUT.exists():
        shutil.rmtree(OUT)
    OUT.mkdir(parents=True)
    (OUT / package.name).write_bytes(content)


os.chdir(lib.ROOT)
lib.need_node_24()
if given := os.environ.get("STARLIGHTPDF_PACKAGE"):
    take(Path(given))
else:
    build()
