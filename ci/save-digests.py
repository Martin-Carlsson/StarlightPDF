"""Lists the SHA-256 of every save of the save.tsv cases two processes agree on.

Each process lists the saves unencrypted or by cipher=Rc4; fails unless both give the
same lines, sorted. Leaves them at target/digests/KIND.txt and prints them.

Usage: save-digests.py native|wasm [LIST]. LIST, which a run with STARLIGHTPDF_DIGESTS
made already, stands for the first process.
"""

import difflib
import os
import sys
from pathlib import Path

import lib

DIGESTS = Path("target/digests")
NATIVE = "cargo test --locked -p starlightpdf --test conformance save_tsv"
WASM = (
    r"node --test --test-name-pattern='^conformance passes in Node\.js$' "
    "bindings/javascript/tests/conformance-node.test.mts"
)


def digests(kind: str, listed: Path) -> None:
    """Run the cases in a process of its own, listing to `listed`."""
    listed.unlink(missing_ok=True)
    # Absolute, as cargo runs tests in the crate's directory.
    env = {"STARLIGHTPDF_DIGESTS": str(lib.ROOT / listed)}
    if kind == "wasm":
        env["STARLIGHTPDF_CASE"] = "save.tsv"
    lib.run(NATIVE if kind == "native" else WASM, env=env, stdout=sys.stderr)


def lines(listed: Path) -> list[str]:
    """Return the lines of `listed`, sorted; exit if there is none."""
    found = listed.read_text(encoding="utf-8").splitlines() if listed.exists() else []
    if not found:
        sys.exit(f"{listed.as_posix()}: no save listed")
    return sorted(found)


def main() -> None:
    """List the saves of two processes and compare."""
    os.chdir(lib.ROOT)
    kind, given = [*sys.argv[1:], "", ""][:2]
    if kind not in {"native", "wasm"}:
        sys.stderr.write("usage: python3 ci/save-digests.py native|wasm [LIST]\n")
        sys.exit(2)
    if kind == "wasm":
        lib.run("python3 ci/javascript-package.py", stdout=sys.stderr)
    DIGESTS.mkdir(parents=True, exist_ok=True)
    agreed = DIGESTS / f"{kind}.txt"
    agreed.unlink(missing_ok=True)
    first, second = DIGESTS / f"{kind}-1", DIGESTS / f"{kind}-2"
    if not given:
        digests(kind, first)
    digests(kind, second)
    one, two = lines(Path(given) if given else first), lines(second)
    if one != two:
        found = difflib.unified_diff(one, two, "first", "second", n=0, lineterm="")
        sys.exit("\n".join(["two processes saved different bytes:", *found]))
    text = "".join(f"{line}\n" for line in one)
    agreed.write_text(text, encoding="utf-8", newline="\n")
    first.unlink(missing_ok=True)
    second.unlink()
    sys.stdout.write(text)


main()
