"""Runs every check of an area.

That is ci/check/AREA.py; else, for a fuzz area, ci/fuzz.py; else, for ci-NAME,
tests/ci/test_NAME.py. With --list, prints each area and the systems CI runs it on,
"AREA OS...", from the "# Runs on: " line of its script or of ci/fuzz-areas.txt;
tests/ci runs on Linux.
"""

import os
import runpy
import sys
from pathlib import Path

import lib

HEADER = "# Runs on: "


def systems(path: Path) -> str:
    """Return the systems on the one header line of the file at `path`."""
    lines = path.read_text(encoding="utf-8").splitlines()
    found = [line.removeprefix(HEADER) for line in lines if line.startswith(HEADER)]
    named = found[0].split() if len(found) == 1 else []
    if not named or not {"linux", "macos", "windows"}.issuperset(named):
        sys.exit(
            f'{path.as_posix()}: name in one line "{HEADER}" the systems of linux, '
            "macos and windows to run it on"
        )
    return found[0]


def areas() -> list[tuple[str, str]]:
    """Return each area and its systems, sorted."""
    scripts = {path.stem: systems(path) for path in Path("ci/check").glob("*.py")}
    found = [*scripts.items()]
    fuzz = systems(Path("ci/fuzz-areas.txt"))
    # A script of its own runs a fuzz area and more.
    found += [
        (name, fuzz) for name in {row[0] for row in lib.fuzz_rows()} - scripts.keys()
    ]
    found += [
        (f"ci-{path.stem.removeprefix('test_').replace('_', '-')}", "linux")
        for path in Path("tests/ci").glob("test_*.py")
    ]
    names = [name for name, _ in found]
    twice = sorted({name for name in names if names.count(name) > 1})
    if twice:
        sys.exit("\n".join(["areas named twice:", *twice]))
    return sorted(found)


def main() -> None:
    """Run the area named, or list all."""
    os.chdir(lib.ROOT)
    listed = areas()
    area, *part = sys.argv[1:] or [""]
    if area == "--list":
        sys.stdout.writelines(f"{name} {on}\n" for name, on in listed)
        return
    names = [name for name, _ in listed]
    if area not in names or len(part) > (area in {"benchmark", "website"}):
        sys.stderr.write(f"usage: python3 ci/check.py --list|{'|'.join(names)}\n")
        sys.exit(2)
    script = f"ci/check/{area}.py"
    if Path(script).is_file():
        sys.argv = [script, *part]
        runpy.run_path(script, run_name="__main__")
    elif area.startswith("ci-"):
        name = area.removeprefix("ci-").replace("-", "_")
        test = "python3 -W error -X dev -bb ci/unit.py -s tests/ci -p"
        lib.run(test, f"test_{name}.py")
    else:
        lib.need("cargo-fuzz", area)
        lib.run("python3 ci/fuzz.py", area)


main()
