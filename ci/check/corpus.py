# Runs on: linux macos
"""Checks the corpus against its generators.

The corpus files that tests/corpus-generators claims equal what it writes, it type
checks, and every other corpus file is listed in hand-made.txt, which lists nothing
generated or missing.
"""

import sys
import tempfile
from pathlib import Path

import lib

CORPUS = Path("tests/corpus")
LIST = "tests/corpus-generators/hand-made.txt"


def same(made: Path, name: str) -> bool:
    """Return whether the corpus holds the generated file `made` as `name`."""
    path = CORPUS / name
    return path.is_file() and path.read_bytes() == made.read_bytes()


def problems(out: Path) -> list[str]:
    """Return what is wrong with the corpus, whose generators wrote `out`."""
    generated = sorted(
        path.relative_to(out).as_posix()
        for path in out.rglob("*")
        if path.is_file() and not path.is_symlink()
    )
    listed = sorted(Path(LIST).read_text(encoding="utf-8").splitlines())
    tracked = lib.output("git ls-files -co --exclude-standard tests/corpus")
    corpus = sorted(path.removeprefix("tests/corpus/") for path in tracked.splitlines())
    known = {".gitattributes", *generated, *listed}
    found = [
        f"{name} differs from or is missing for its generator's output"
        for name in generated
        if not same(out / name, name)
    ]
    found += [
        f"{name}: no generator writes it and {LIST} does not list it"
        for name in corpus
        if name not in known
    ]
    found += [
        f"{name}: a generator writes it, so {LIST} must not list it"
        for name in generated
        if name in listed
    ]
    found += [
        f"{name}: {LIST} lists it, but it does not exist"
        for name in listed
        if not (CORPUS / name).is_file()
    ]
    for glob in ("optimize/gray-mesh-*", "optimize/gray-fn-*"):
        paths = sorted(CORPUS.glob(glob))
        # At least one of each.
        names = [path.relative_to(CORPUS).as_posix() for path in paths] or [glob]
        found += [
            f"{name}: no generator writes it" for name in names if name not in generated
        ]
    return [f"tests/corpus/{problem}\n" for problem in found]


with tempfile.TemporaryDirectory() as tmp:
    lib.run("python3 -W error -X dev -bb tests/corpus-generators/generate.py", tmp)
    bad = problems(Path(tmp))
sys.stderr.writelines(bad)
lib.run("python3 ci/mypy.py - tests/corpus-generators")
if bad:
    sys.exit(1)
