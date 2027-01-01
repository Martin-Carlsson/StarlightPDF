"""Checks the Python CI tools' dependencies; see rule 1 in CLAUDE.md.

Fails on a bindings/python/requirements-dev.txt package not pinned with `==`, one
whose license is off deny.toml's allow list, except the two named exceptions, and
one no README.md PyPI row names with its license, as `name (license)` or its own
row. With `fetch`, it saves every package's license from PyPI for the check instead.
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

REQUIREMENTS = pathlib.Path("bindings/python/requirements-dev.txt")
EXCEPTIONS = {"typing-extensions": "PSF-2.0", "pathspec": "MPL-2.0"}
# Classifiers naming one license, for packages without a license expression.
CLASSIFIERS = {
    "License :: OSI Approved :: MIT License": "MIT",
    "License :: OSI Approved :: Mozilla Public License 2.0 (MPL 2.0)": "MPL-2.0",
}
TOKEN = re.compile(r"\(|\)|[^\s()]+")
FETCHED = pathlib.Path("target/python-dependencies.json")
errors: list[str] = []


def normalize(name: str) -> str:
    """Return the PEP 503 normalized `name`."""
    return re.sub(r"[-_.]+", "-", name).lower()


def requirements() -> list[tuple[str, str]]:
    """Return each pinned package's normalized name and version."""
    found = []
    for line in REQUIREMENTS.read_text().splitlines():
        if not line or line.startswith(("#", " ")):
            continue
        pin = re.fullmatch(r"([A-Za-z0-9][A-Za-z0-9._-]*)==([^\s;=\\]+)(?: \\)?", line)
        if pin:
            found.append((normalize(pin[1]), pin[2]))
        else:
            errors.append(f"{REQUIREMENTS}: {line!r} is not exact")
    return found


def lookup(package: tuple[str, str]) -> str | None:
    """Return PyPI's license of `package`, or None, printing why."""
    name, version = package
    done = lib.download(
        f"https://pypi.org/pypi/{name}/{version}/json",
        "curl -fsS --retry 3 --retry-max-time 15 -m 10",
        timeout=25,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )
    value: object
    try:
        data: dict[str, object] = json.loads(done.stdout)
        info = cast("dict[str, object]", data["info"])
        value = info.get("license_expression")
        if not value:
            classifiers = cast("list[str]", info["classifiers"])
            named = [c for c in classifiers if c.startswith("License ::")]
            value = CLASSIFIERS.get(named[0]) if len(named) == 1 else None
    except (ValueError, KeyError, TypeError, AttributeError):
        value = None
    if done.returncode or not isinstance(value, str):
        reason = done.stderr.decode(errors="replace")
        sys.stderr.write(f"{name}=={version}: no license from PyPI: {reason}\n")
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


def documented(name: str, found: str, rows: list[str]) -> bool:
    """Return whether a README PyPI row names `name` with license `found`."""
    spelled = r"[-_.]+".join(map(re.escape, name.split("-")))
    inline = re.compile(rf"(?<![\w.-]){spelled} \({re.escape(found)}\)", re.IGNORECASE)
    own = re.compile(rf"\(https://pypi\.org/project/{spelled}/?\)", re.IGNORECASE)
    for row in rows:
        plain = re.sub(r"\[([^\]]*)\]\([^)]*\)", r"\1", row)
        cells = plain.split(" | ")
        if inline.search(plain) or (
            own.search(row) and len(cells) > 1 and cells[1] == found
        ):
            return True
    return False


def main() -> int:
    """Run the checks and return the exit status."""
    deny: dict[str, dict[str, list[str]]] = tomllib.loads(
        pathlib.Path("deny.toml").read_text()
    )
    allow = set(deny["licenses"]["allow"])
    wanted = requirements()
    if not wanted:
        errors.append(f"{REQUIREMENTS}: no packages")
    if sys.argv[1:] == ["fetch"]:
        with ThreadPoolExecutor(max_workers=8) as pool:
            looked_up = dict(
                zip(map("==".join, wanted), pool.map(lookup, wanted), strict=True)
            )
        FETCHED.parent.mkdir(exist_ok=True)
        FETCHED.write_text(json.dumps(looked_up))
        return 0
    fetched: dict[str, str | None] = json.loads(
        FETCHED.read_text() if FETCHED.exists() else "{}"
    )
    rows = [
        line
        for line in pathlib.Path("README.md").read_text().splitlines()
        if line.startswith("| ") and "(https://pypi.org/project/" in line
    ]
    for name, version in wanted:
        found = fetched.get(f"{name}=={version}") or ""
        extra = {EXCEPTIONS[name]} if name in EXCEPTIONS else set()
        if not found:
            errors.append(
                f"{name}=={version}: no license from PyPI: "
                "python3 ci/setup.py dependencies fetches it"
            )
        elif not accepted(found, allow | extra):
            errors.append(f"{name}=={version}: license {found!r} is off the allow list")
        elif not documented(name, found, rows):
            errors.append(f"README.md: {name}: no PyPI row names it as ({found})")
    sys.stderr.write("".join(f"{error}\n" for error in errors))
    return 1 if errors else 0


sys.exit(main())
