"""Checks the crates of Cargo.lock and their README.md rows.

Fails on a package from git or outside the workspace, or a crates.io row that misses
or misdescribes a crate or CI tool.
"""

import os
import re
import sys
import tomllib
from collections import Counter
from pathlib import Path
from typing import NamedTuple, NotRequired, TypedDict

import lib

REGISTRIES = {
    "registry+https://github.com/rust-lang/crates.io-index",
    "sparse+https://index.crates.io/",
}
SECTION = "README.md Dependencies"


class Package(TypedDict):
    """A package of Cargo.lock."""

    name: str
    version: str
    source: NotRequired[str]
    # Each "NAME" or, of several versions, "NAME VERSION".
    dependencies: NotRequired[list[str]]


class Row(NamedTuple):
    """A crates.io row of README.md."""

    name: str
    slug: str
    license: str
    why: str


def workspace() -> dict[str, Path]:
    """Return the manifest of each package in the repository, by name."""
    found = {}
    for path in sorted(Path().rglob("Cargo.toml"), key=Path.as_posix):
        text = path.read_text(encoding="utf-8")
        name = re.search(r'^name = "(.*)"$', text, re.MULTILINE)
        if path.parts[0] != "target" and name:
            found[str(name[1])] = path
    return found


def check_sources(packages: list[Package], members: dict[str, Path]) -> None:
    """Exit unless each package is of crates.io or the workspace."""
    bad = []
    for package in packages:
        named = f"{package['name']} {package['version']}"
        if "source" not in package:
            if package["name"] not in members:
                bad.append(f"{named}: path outside the workspace")
        elif package["source"] not in REGISTRIES:
            bad.append(f"{named}: from {package['source']}")
    if bad:
        what = "packages must come from crates.io or the workspace"
        sys.exit("\n".join([f"Cargo.lock: {what}:", *bad]))


def declared(crates: set[tuple[str, str]]) -> dict[str, str]:
    """Return each crate's license under the name its row has.

    That is "NAME", or "NAME VERSION" when the crate's versions differ in license.
    """
    found: dict[str, dict[str, str]] = {}
    for name, version in sorted(crates):
        info = lib.output("cargo info", f"{name}@{version}", stdin="")
        lines: list[str] = re.findall("^license: (.+)$", info, re.MULTILINE)
        if len(lines) != 1:
            sys.exit(f"{name} {version}: no license declared")
        found.setdefault(name, {})[version] = lines[0].replace("/", " OR ")
    keys = {}
    for name, versions in found.items():
        several = len(set(versions.values())) > 1
        for version, terms in versions.items():
            keys[f"{name} {version}" if several else name] = terms
    return keys


def documented(readme: str) -> list[Row]:
    """Return the crates.io rows of README.md's Dependencies section."""
    rows = []
    for line in readme.partition("\n### Dependencies\n")[2].splitlines():
        if not re.match(r"\|.*\(https://crates\.io/crates/", line):
            continue
        name, terms, links, why = [*line.split(" | "), "", "", ""][:4]
        slugs: list[str] = re.findall(r"\(https://crates\.io/crates/([^)/]*)", links)
        rows.append(
            Row(
                name.removeprefix("| "),
                slugs[-1] if slugs else "",
                re.sub(r"\[([^]]*)\]\([^)]*\)", r"\1", terms),
                why.removesuffix(" |"),
            )
        )
    return rows


def check_rows(rows: list[Row], keys: dict[str, str]) -> None:
    """Exit unless the rows are the crates, each with its link and license."""
    names = [row.name for row in rows]
    if sorted(names) != sorted(keys):
        count = Counter([*names, *keys])
        once = sorted(name for name, times in count.items() if times == 1)
        what = "crates.io rows differ from the Cargo.lock packages and CI tools"
        sys.exit("\n".join([f"{SECTION}: {what} (name, or name version):", *once]))
    for row in rows:
        if row.name.split(" ")[0] != row.slug:
            sys.exit(f"{SECTION}: {row.name}: links crates.io/crates/{row.slug}")
        terms = keys[row.name]
        if row.license != terms:
            has = f"row has '{row.license}', declared '{terms}'"
            sys.exit(f"{SECTION}: {row.name}: {has}")


def check_tools(readme: str, tools: set[tuple[str, str]]) -> None:
    """Exit unless each CI tool's row links the version ci/setup.py installs."""
    for name, version in sorted(tools):
        link = f"crates.io/crates/{name}/{version}"
        if not any(
            f"| {name} | " in line and f"(https://{link})" in line
            for line in readme.splitlines()
        ):
            sys.exit(f"{SECTION}: {name}: link {link}, as ci/setup.py installs")


def reasons(manifest: Path, dependency: str) -> list[str]:
    """Return the comment on each line of `manifest` that names the dependency."""
    name = re.sub("[-_]", "[-_]", dependency)
    entry = re.compile(
        rf'(^\s*"?{name}"?\s*[.=]|^\[.*dependencies\."?{name}"?\]'
        rf'|package\s*=\s*"{dependency}").*#\s*\S'
    )
    lines = manifest.read_text(encoding="utf-8").splitlines()
    return [line.split("#", 1)[1].strip() for line in lines if entry.search(line)]


def check_reasons(
    packages: list[Package], members: dict[str, Path], rows: list[Row]
) -> None:
    """Exit unless each direct dependency has a reason, which is its row's sentence."""
    versions = {package["name"]: package["version"] for package in packages}
    whys = {row.name: row.why for row in rows}
    direct = {
        (members[package["name"]].as_posix(), *dependency.split(" ")[:2])
        for package in packages
        if package["name"] in members
        for dependency in package.get("dependencies", [])
        if dependency.split(" ")[0] not in members
    }
    for manifest, name, *version in sorted(direct):
        key = " ".join([name, *(version or [versions[name]])])
        if key not in whys:
            key = name
        found = reasons(Path(manifest), name)
        if not found:
            sys.exit(f"{manifest}: {name}: no reason (add a `#` comment on the line)")
        for reason in found:
            if reason.removesuffix(".") != whys[key].removesuffix("."):
                differs = f"differs from the reason '{reason}' in {manifest}"
                sys.exit(f"{SECTION}: {key}: sentence '{whys[key]}' {differs}")


def main() -> None:
    """Run each check, in order of what the next relies on."""
    os.chdir(lib.ROOT)
    members = workspace()
    text = Path("Cargo.lock").read_text(encoding="utf-8")
    lock: dict[str, list[Package]] = tomllib.loads(text)
    packages = lock["package"]
    check_sources(packages, members)
    tools = {(name, version) for _, name, version in lib.tool_crates()}
    locked = {(p["name"], p["version"]) for p in packages if "source" in p}
    keys = declared(locked | tools)
    readme = Path("README.md").read_text(encoding="utf-8")
    rows = documented(readme)
    check_rows(rows, keys)
    check_tools(readme, tools)
    check_reasons(packages, members, rows)


main()
