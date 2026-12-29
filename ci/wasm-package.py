"""Builds the npm package's files from bindings/javascript into OUT/package.

Usage: wasm-package.py OUT [--main]: both WebAssembly modules and the compiled
library; given --main, without the entry starlightpdf/without-rendering. OUT is
target/NAME.
"""

import os
import shutil
import sys
from pathlib import Path

import lib

WASM = Path("target/wasm32-unknown-unknown/release/starlightpdf_javascript.wasm")
# bindings/javascript/tsconfig.json, with its output in OUT/package.
TSCONFIG = (
    '{"extends":"../../bindings/javascript/tsconfig.json","compilerOptions":'
    '{"outDir":"package","rootDirs":["../../bindings/javascript/lib","package"]}}\n'
)


def module(directory: Path, *features: str) -> None:
    """Build the WebAssembly module with `features` into `directory`."""
    # So a build that writes no .wasm fails rather than ship a stale one.
    WASM.unlink(missing_ok=True)
    lib.run(
        "cargo build --release --locked "
        "--target wasm32-unknown-unknown -p starlightpdf-javascript",
        *features,
    )
    lib.run("wasm-bindgen --target web --out-dir", directory, WASM)


def build(out: Path, *, main: bool) -> None:
    """Build the package's files into `out`."""
    package = out / "package"
    # Without rendering, for starlightpdf/without-rendering; both builds write the
    # same file.
    without = package / "without-rendering"
    if out.exists():
        shutil.rmtree(out)
    module(package / "wasm")
    if not main:
        module(without / "wasm", "--no-default-features")
    for name in ("bindings/javascript/package.json", "LICENSE"):
        shutil.copy(name, package)
    lib.run(
        "python3 ci/notices.py --manifest-path Cargo.toml "
        "--package starlightpdf-javascript --target wasm32-unknown-unknown --output",
        package / "THIRD-PARTY-NOTICES.txt",
    )
    # TypeScript (Apache-2.0): the standard type checker and compiler.
    (out / "tsconfig.json").write_text(TSCONFIG, encoding="utf-8", newline="\n")
    lib.run("npx --offline -y -p typescript@7.1.2 tsc -p", out)
    # The same API over the other module: every URL in it is relative.
    if not main:
        for path in (*package.glob("*.js"), package / "index.d.ts"):
            shutil.copy(path, without)


os.chdir(lib.ROOT)
match sys.argv[1:]:
    case [target]:
        build(Path(target), main=False)
    case [target, "--main"]:
        build(Path(target), main=True)
    case _:
        sys.stderr.write("usage: python3 ci/wasm-package.py OUT [--main]\n")
        sys.exit(2)
