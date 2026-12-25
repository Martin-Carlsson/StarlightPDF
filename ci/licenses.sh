#!/bin/sh
# Fails when a file lacks a declared copyright or license, a license is off the allow list or its allowed paths, LICENSES/ differs from the licenses declared,
# core/Cargo.toml's license lacks one core/THIRD-PARTY-NOTICES.txt uses,
# or a line of REUSE.toml, LICENSES/, deny.toml, the README's dependency table, a THIRD-PARTY-NOTICES.txt or a file under
# core/data/, raw or inflated, names Adobe's copyright or AFM licence.
# Reads only REUSE.toml (no in-file tags or .license files); replaces `reuse lint`, which is partly GPL.
set -eu -o pipefail
cd "$(dirname "$0")/.."
exec "${PY:?run through ci/check.sh}" -I - <<'PY'
"""REUSE check; see the comments above."""

import contextlib
import itertools
import pathlib
import re
import subprocess
import sys
import tomllib
import zlib
from typing import cast

KEYS = {"path", "precedence", "SPDX-FileCopyrightText", "SPDX-License-Identifier"}
ALLOWED = {"Apache-2.0", "BSD-3-Clause", "MIT", "LLVM-exception"}
# Allowed on these paths only.
SCOPED = {
    "MPL-2.0": {"supply-chain/imports.lock"},
    "Unicode-3.0": {"core/data/scripts.bin"},
}
# Adobe's AFM licence id, split so that no file names it.
ADOBE_LICENSE = b"apa" + b"fml"
errors: list[str] = []


def fail(message: str) -> None:
    """Record an error."""
    errors.append(message)


def glob(pattern: str) -> re.Pattern[str]:
    """Compile a REUSE.toml path glob."""
    out, i = [], 0
    while i < len(pattern):
        if pattern[i] == "\\" and i + 1 < len(pattern):
            out.append(re.escape(pattern[i + 1]))
            i += 2
        elif pattern.startswith("**", i):
            out.append(".*")
            i += 2
        elif pattern[i] == "*":
            out.append("[^/]*")
            i += 1
        else:
            out.append(re.escape(pattern[i]))
            i += 1
    return re.compile("".join(out))


def strings(table: dict[str, object], key: str) -> list[str]:
    """Return `key` of `table` as a list of non-empty strings."""
    value = table.get(key, [])
    items = cast("list[object]", value) if isinstance(value, list) else [value]
    found = [v for v in items if isinstance(v, str) and v.strip()]
    if len(found) < len(items):
        fail(f"REUSE.toml: {key} must be non-empty strings")
        return []
    return found


try:
    with pathlib.Path("REUSE.toml").open("rb") as f:
        config: dict[str, object] = tomllib.load(f)
except (OSError, ValueError) as e:  # TOMLDecodeError is a ValueError
    sys.exit(f"REUSE.toml: {e}")
if config.get("version") != 1:
    fail("REUSE.toml: version must be 1")
annotations: list[tuple[list[re.Pattern[str]], list[str], list[str]]] = []
for a in cast("list[dict[str, object]]", config.get("annotations", [])):
    if not set(a) <= KEYS:
        fail(f"REUSE.toml: unsupported keys {sorted(set(a) - KEYS)}")
    if not a.get("path"):
        fail("REUSE.toml: annotation lacks path")
    if a.get("precedence", "closest") not in ("closest", "override"):
        fail("REUSE.toml: precedence must be closest or override")
    annotations.append(
        (
            [glob(p) for p in strings(a, "path")],
            strings(a, "SPDX-FileCopyrightText"),
            strings(a, "SPDX-License-Identifier"),
        )
    )

listed = (
    subprocess.run(
        ["git", "ls-files", "-z", "-co", "--exclude-standard"],
        check=True,
        capture_output=True,
    )
    .stdout.decode()
    .split("\0")
)
paths = sorted({p for p in listed if p})


def ignored(path: str) -> bool:
    """Return whether REUSE ignores `path`."""
    name = path.rsplit("/", 1)[-1]
    return (
        path.startswith(("LICENSES/", ".reuse/"))
        or path == "REUSE.toml"
        or re.fullmatch(r"(LICEN[CS]E|COPYING)([-.].*)?", name) is not None
        or name.endswith(".license")
        or re.search(r"\.spdx(\.|$)", name) is not None
        or pathlib.Path(path).is_symlink()
        or not pathlib.Path(path).exists()
        or pathlib.Path(path).stat().st_size == 0
    )


used: set[str] = set()
for path in paths:
    if ignored(path):
        continue
    last = None
    for patterns, copyrights, licenses in annotations:
        if any(p.fullmatch(path) for p in patterns):
            last = (copyrights, licenses)
    if last is None or not last[0]:
        fail(f"{path}: no copyright notice")
    if last is None or not last[1]:
        fail(f"{path}: no license")
    for expression in last[1] if last else []:
        for token in expression.replace("(", " ").replace(")", " ").split():
            if token.upper() in ("AND", "OR", "WITH"):
                continue
            license_id = token.removesuffix("+")
            if license_id not in ALLOWED and path not in SCOPED.get(license_id, ()):
                fail(f"{path}: license {license_id} not allowed")
            used.add(license_id)

present = {p for p in paths if p.startswith("LICENSES/")}
wanted = {f"LICENSES/{i}.txt" for i in used}
for p in sorted(wanted - present):
    fail(f"{p}: missing")
for p in sorted(wanted & present):
    if not pathlib.Path(p).read_bytes().strip():
        fail(f"{p}: lacks the text")
for p in sorted(present - wanted):
    fail(f"{p}: not a declared license text")


def from_adobe(path: str, data: bytes) -> None:
    """Fail if a line of `data` names Adobe's copyright or AFM licence."""
    for line in data.lower().splitlines():
        if ADOBE_LICENSE in line or (b"copyright" in line and b"adobe" in line):
            fail(f"{path}: names Adobe's copyright or AFM licence")
            return


readme = pathlib.Path("README.md").read_bytes()
from_adobe("README.md", readme.split(b"### Dependencies", 1)[-1])
for path in paths:
    if not pathlib.Path(path).is_file():
        continue
    if path.startswith("core/data/"):
        data = pathlib.Path(path).read_bytes()
        from_adobe(path, data)
        with contextlib.suppress(zlib.error):
            from_adobe(path, zlib.decompress(data))
    elif (
        path in ("REUSE.toml", "deny.toml")
        or path.startswith("LICENSES/")
        or path.rsplit("/", 1)[-1] == "THIRD-PARTY-NOTICES.txt"
    ):
        from_adobe(path, pathlib.Path(path).read_bytes())

with pathlib.Path("core/Cargo.toml").open("rb") as f:
    manifest: dict[str, object] = tomllib.load(f)
crate = cast("dict[str, object]", manifest["package"])["license"]
# Each entry's header line, after a rule, ends in its license.
lines = pathlib.Path("core/THIRD-PARTY-NOTICES.txt").read_text().splitlines()
notices = {
    header.rsplit(": ", 1)[-1]
    for rule, header in itertools.pairwise(lines)
    if rule.startswith("=")
}
for license_id in sorted(notices - set(str(crate).split(" AND "))):
    fail(f"core/Cargo.toml: license lacks {license_id}, which its notices use")

if errors:
    sys.exit("\n".join(errors))
PY
