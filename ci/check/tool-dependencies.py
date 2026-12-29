# Runs on: linux
"""Checks the dependency tree of each crate ci/setup.py installs.

Each, locked in ci/tools/NAME/Cargo.lock, is checked against deny.toml's licenses and
advisories. A release archive's is its crate's own lockfile. ci/tools/NAME's
exceptions.toml may list, each with its reason, advisories to ignore and license
exceptions: they are added to deny.toml for that tree alone, and with -D warnings one
that no longer applies fails.
"""

import re
import shutil
import sys
import tempfile
from collections.abc import Iterator
from pathlib import Path

import lib

CRATE = r'crate = "[A-Za-z0-9_-]+@[0-9][^" ]*"'
EXCEPTION = "[[licenses.exceptions]]"
# Of each entry of exceptions.toml: a pattern for each line it needs, and what to say
# of one without.
ENTRIES = {
    "[[advisories.ignore]]": (
        rf'id = "RUSTSEC-[0-9]+-[0-9]+"|{CRATE}',
        'reason = ".+"',
        "an ignore needs an id or crate and a reason",
    ),
    EXCEPTION: (
        CRATE,
        r'allow = \["[A-Za-z0-9.+-]+"\]',
        "an exception needs a crate and one license",
    ),
}


def faults(path: Path) -> Iterator[str]:
    """Yield what is wrong with the exceptions.toml at `path`."""
    said = False
    needs: list[str] = []
    lack = ""
    number = 0
    lines = path.read_text(encoding="utf-8").splitlines()
    for number, line in enumerate(lines, 1):
        if line.startswith("#"):
            said = True
        elif not line:
            said = False
        elif line in ENTRIES:
            if needs:
                yield f"{path}:{number}: {lack}"
            if line == EXCEPTION and not said:
                yield f"{path}:{number}: say why above an exception"
            *needs, lack = ENTRIES[line]
        elif met := [need for need in needs if re.fullmatch(need, line)]:
            needs.remove(met[0])
        else:
            yield f"{path}:{number}: not an exception entry"
    if needs:
        yield f"{path}:{number}: {lack}"


def check_lockfiles(names: list[str]) -> None:
    """Exit unless ci/tools has the lockfile of each tool in `names` and no other."""
    tools = Path("ci/tools")
    have = [
        path.parent.relative_to(tools).as_posix() for path in tools.rglob("Cargo.lock")
    ]
    if sorted(names) != sorted(have):
        # Those of no tool indented.
        differ = sorted(set(names) ^ set(have))
        lines = [name if name in names else f"\t{name}" for name in differ]
        what = "lockfiles differ from the crates ci/setup.py installs"
        sys.exit("\n".join([f"ci/tools: {what}:", *lines]))


def check_files() -> bool:
    """Return whether each tool has only a lockfile and, at most, valid exceptions."""
    bad: list[str] = []
    for path in sorted(Path("ci/tools").glob("*/[!.]*")):
        if path.name == "exceptions.toml":
            bad += faults(path)
        elif path.name != "Cargo.lock":
            bad.append(f"{path}: ci/tools holds only Cargo.lock and exceptions.toml")
    sys.stderr.writelines(f"{fault}\n" for fault in bad)
    return not bad


def check_tree(how: str, name: str, version: str, tmp: Path) -> bool:
    """Return whether a tool's lockfile is the one it was built from and passes."""
    good = True
    lock = Path("ci/tools", name, "Cargo.lock")
    directory = Path("target/tools", f"{name}-{version}")
    archive = Path(f"{directory}.crate")
    if not archive.is_file():
        run = "run python3 ci/setup.py tool-dependencies"
        sys.exit(f"{name} {version} is missing: {run}")
    policy = Path("deny.toml").read_text(encoding="utf-8")
    if how == "fetch":
        shipped = tmp / "Cargo.lock"
        with shipped.open("wb") as file:
            packed = f"{directory.name}/Cargo.lock"
            failed = lib.status("tar -xzOf", archive, packed, stdout=file)
        if failed or shipped.read_bytes() != lock.read_bytes():
            ships = f"the lockfile {name} {version} ships"
            sys.stderr.write(
                f"{lock}: differs from {ships}, which built its release archive\n"
            )
            good = False
        # It cannot take the versions that fix an advisory its exceptions ignore.
        policy = re.sub(
            r"^\[advisories\]$", '\\g<0>\npatched = "allow"', policy, flags=re.MULTILINE
        )
    shutil.copy(lock, directory)
    exceptions = lock.with_name("exceptions.toml")
    if exceptions.is_file():
        policy += exceptions.read_text(encoding="utf-8")
    config = tmp / f"{name}.toml"
    config.write_text(policy, encoding="utf-8")
    failed = lib.status(
        "cargo deny --frozen --manifest-path",
        directory / "Cargo.toml",
        "--config",
        config,
        *("--exclude-dev", "check", "-D", "warnings", "licenses", "advisories"),
        stdin="",
    )
    return good and not failed


def main() -> None:
    """Check every tool, then fail if one is bad."""
    lib.need("cargo-deny", "tool-dependencies")
    crates = lib.tool_crates()
    check_lockfiles([name for _, name, _ in crates])
    good = check_files()
    with tempfile.TemporaryDirectory() as tmp:
        for how, name, version in crates:
            good &= check_tree(how, name, version, Path(tmp))
    sys.exit(not good)


main()
