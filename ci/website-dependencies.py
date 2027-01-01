"""Checks the website's dependencies; see rule 1 in CLAUDE.md.

Fails on an inexact version in website/package.json, a direct dependency without a
README.md row of its license, and a lockfile package under a license off deny.toml's
allow list, except the four named exceptions. With `fetch`, it saves every package's
license from the registry for the check instead.
"""

import json
import pathlib
import re
import subprocess
import sys
import tomllib
from concurrent.futures import ThreadPoolExecutor
from typing import cast

# `python3 -I` leaves it out.
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import lib

EXACT = r"\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?"
NAME = r"(?:@[^/@']+/)?[^/@']+"
EXCEPTIONS = (
    (
        (
            r"lightningcss(?:-android-arm64|-darwin-arm64|-darwin-x64|-freebsd-x64"
            r"|-linux-arm-gnueabihf|-linux-arm64-gnu|-linux-arm64-musl|-linux-x64-gnu"
            r"|-linux-x64-musl|-win32-arm64-msvc|-win32-x64-msvc)?"
        ),
        "MPL-2.0",
    ),
    (r"@img/sharp-.+", "LGPL-3.0-or-later"),
    (r"graceful-fs", "BlueOak-1.0.0"),
    (r"@speed-highlight/core", "CC0-1.0"),
)
TOKEN = re.compile(r"\(|\)|[^\s()]+")
FETCHED = pathlib.Path("target/website-dependencies.json")
errors: list[str] = []


def package_json() -> dict[str, tuple[str, str]]:
    """Return each direct dependency's real package and version, keyed by its key."""
    data: dict[str, dict[str, str]] = json.loads(
        pathlib.Path("website/package.json").read_text()
    )
    direct: dict[str, tuple[str, str]] = {}
    for section in (
        "dependencies",
        "devDependencies",
        "optionalDependencies",
        "peerDependencies",
    ):
        for key, spec in data.get(section, {}).items():
            alias = re.fullmatch(rf"npm:({NAME})@({EXACT})", spec)
            if alias:
                direct[key] = (alias[1], alias[2])
            elif re.fullmatch(EXACT, spec):
                direct[key] = (key, spec)
            else:
                errors.append(f"website/package.json: {key}: {spec!r} is not exact")
    return direct


def lockfile() -> set[tuple[str, str]]:
    """Return the name and version of each package in every document."""
    text = pathlib.Path("website/pnpm-lock.yaml").read_text()
    found: set[tuple[str, str]] = set()
    blocks: list[str] = re.findall(r"^packages:\n((?:  .*\n|\n)*)", text, re.MULTILINE)
    for block in blocks:
        for line in block.splitlines():
            key = re.fullmatch(rf"  '?({NAME})@([^':]+)'?:", line)
            if key:
                found.add((key[1], key[2]))
            elif line.startswith("  ") and line[2:3] != " ":
                errors.append(f"website/pnpm-lock.yaml: cannot read {line.strip()!r}")
    return found


def lookup(package: tuple[str, str]) -> str | None:
    """Return the registry's license of `package`, or None, printing why."""
    name, version = package
    url = f"https://registry.npmjs.org/{name.replace('/', '%2F')}/{version}"
    done = lib.download(
        url,
        "curl -fsS --retry 3 --retry-max-time 15 -m 10",
        timeout=25,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )
    value: object
    try:
        data: dict[str, object] = json.loads(done.stdout)
        value = data["license"]
    except (ValueError, KeyError, TypeError):
        value = None
    if isinstance(value, dict):
        value = cast("dict[str, object]", value).get("type")
    if done.returncode or not isinstance(value, str):
        reason = done.stderr.decode(errors="replace")
        sys.stderr.write(f"{name}@{version}: no license from the registry: {reason}\n")
        return None
    return value


def accepted(expression: str, allow: set[str]) -> bool:
    """Return whether SPDX `expression` can be met with the licenses in `allow`."""
    tokens: list[str] = TOKEN.findall(expression)
    at = 0

    def atom() -> bool:
        nonlocal at
        if at < len(tokens) and tokens[at] == "(":
            at += 1
            value = either()
            at += 1
            return value
        name = tokens[at]
        at += 1
        if at + 1 < len(tokens) and tokens[at] == "WITH":
            name = f"{name} WITH {tokens[at + 1]}"
            at += 2
        return name in allow

    def both() -> bool:
        nonlocal at
        value = atom()
        while at < len(tokens) and tokens[at] == "AND":
            at += 1
            value = atom() and value
        return value

    def either() -> bool:
        nonlocal at
        value = both()
        while at < len(tokens) and tokens[at] == "OR":
            at += 1
            value = both() or value
        return value

    try:
        value = either()
    except IndexError:
        return False
    return value and at == len(tokens)


def readme_license(name: str, readme: list[str]) -> str | None:
    """Return the license column of `name`'s npm row in README.md, or None."""
    link = re.compile(rf"\(https://www\.npmjs\.com/package/{re.escape(name)}[)/]")
    for line in readme:
        row = re.match(r"\| (.*?) \| (.*?) \| (.*?) \| (.+?) \|", line)
        if row and link.search(row[3]):
            return re.sub(r"\[([^\]]*)\]\([^)]*\)", r"\1", row[2]).strip()
    return None


def main() -> int:
    """Run the checks and return the exit status."""
    deny: dict[str, dict[str, list[str]]] = tomllib.loads(
        pathlib.Path("deny.toml").read_text()
    )
    allow = set(deny["licenses"]["allow"])
    direct = package_json()
    packages = lockfile()
    if not packages:
        errors.append("website/pnpm-lock.yaml: no packages")
    wanted = sorted(packages | set(direct.values()))
    if sys.argv[1:] == ["fetch"]:
        with ThreadPoolExecutor(max_workers=16) as pool:
            looked_up = dict(
                zip(map("@".join, wanted), pool.map(lookup, wanted), strict=True)
            )
        FETCHED.parent.mkdir(exist_ok=True)
        FETCHED.write_text(json.dumps(looked_up))
        return 0
    fetched: dict[str, str | None] = json.loads(
        FETCHED.read_text() if FETCHED.exists() else "{}"
    )
    licenses: dict[tuple[str, str], str] = {}
    for name, version in wanted:
        licenses[name, version] = fetched.get(f"{name}@{version}") or ""
        if not licenses[name, version]:
            errors.append(
                f"{name}@{version}: no license from the registry: "
                "python3 ci/setup.py website-dependencies fetches it"
            )
    for (name, version), found in licenses.items():
        extra = {lic for pattern, lic in EXCEPTIONS if re.fullmatch(pattern, name)}
        if found and not accepted(found, allow | extra):
            errors.append(f"{name}@{version}: license {found!r} is off the allow list")
    readme = pathlib.Path("README.md").read_text().splitlines()
    for key, package in direct.items():
        row = readme_license(package[0], readme)
        if row is None:
            errors.append(f"README.md: {key}: no row with an npm link of {package[0]}")
        elif licenses.get(package) and row != licenses[package]:
            errors.append(
                f"README.md: {key}: row has {row!r}, not {licenses[package]!r}"
            )
    sys.stderr.write("".join(f"{error}\n" for error in errors))
    return 1 if errors else 0


sys.exit(main())
