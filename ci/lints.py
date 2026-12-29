"""Fails when the workspace's lints are not at their strictest.

That is when a stable rustc, clippy or rustdoc lint is neither denied nor allowed with
a reason, a member does not inherit the workspace lints, the core or a binding root
does not forbid unsafe code, a file other than tests/memory/src/lib.rs names it except
to forbid it or as the root deny, or clippy.toml lacks a strict setting or holds another
one without a reason.
"""

import os
import re
import subprocess
import sys
import tempfile
from pathlib import Path
from typing import NoReturn

import lib

# Lint to default level, and group to members; names use `_`.
Lints = dict[str, str]
Groups = dict[str, list[str]]

LEVELS = {"allow", "warn", "deny", "forbid"}
# clippy.toml: each of these, and any other setting only with a reason.
STRICT = """\
accept-comment-above-attributes = false
accept-comment-above-statement = false
allow-comparison-to-zero = false
allow-expect-in-consts = false
allow-large-stack-frames-in-tests = false
allow-mixed-uninlined-format-args = false
allow-unwrap-in-consts = false
check-grouped-late-init = true
check-incompatible-msrv-in-tests = true
check-inconsistent-struct-field-initializers = true
check-private-items = true
enable-raw-pointer-heuristic-for-send = false
enforce-iter-loop-reborrow = true
lint-commented-code = true
matches-for-let-else = "AllTypes"
module-items-ordered-within-groupings = "all"
pub-underscore-fields-behavior = "AllPubFields"
upper-case-acronyms-aggressive = true
warn-on-all-wildcard-imports = true
warn-unsafe-macro-metavars-in-private-macros = true
""".splitlines()
ROOTS = (
    "core/src/lib.rs",
    "bindings/javascript/src/lib.rs",
    "bindings/python/src/lib.rs",
)
FORBID = "#![forbid(unsafe_code)]"
NAMED = re.compile(
    r"[^:]+:[0-9]+:#!\[forbid\(unsafe_code\)\]"
    r'|Cargo\.toml:[0-9]+:unsafe_code = "deny"'
)


def unparsed(message: str) -> NoReturn:
    """Exit as what this script reads has a shape it does not know."""
    sys.stderr.write(f"lints.py: cannot {message}\n")
    sys.exit(2)


def read(path: str) -> list[str]:
    """Return the lines of the file at `path`."""
    return Path(path).read_text(encoding="utf-8").splitlines()


def known() -> tuple[Lints, Groups]:
    """Return the tools' lints and groups."""
    lints: Lints = {}
    groups: Groups = {}
    for tool in ("rustc", "clippy-driver", "rustdoc"):
        table = ""
        for line in lib.output(f"{tool} -W help").replace("-", "_").splitlines():
            words = line.split()
            if line.startswith(("Lint checks", "Lint groups")):
                table = words[1]
            elif len(words) > 1 and table == "checks" and words[1] in LEVELS:
                lints[words[0]] = words[1]
            elif (
                len(words) > 1
                and table == "groups"
                and not re.fullmatch("name|warnings|Lint|_+", words[0])
            ):
                members = [word.removesuffix(",") for word in words[1:]]
                groups.setdefault(words[0], []).extend(members)
    if (
        not {"unsafe_code", "clippy::unwrap_used", "rustdoc::bare_urls"} <= lints.keys()
        or "clippy::pedantic" not in groups
    ):
        unparsed("parse the lint tables")
    return lints, groups


def unstable(lints: Lints) -> set[str]:
    """Return the `lints` that cannot be named: the compiler reports them as unknown."""
    with tempfile.TemporaryDirectory() as tmp:
        probe = Path(tmp, "probe.rs")
        warned = "".join(f"#![warn({lint})]\n" for lint in lints)
        probe.write_text(f"#![warn(unknown_lints)]\n{warned}", encoding="utf-8")
        log = Path(tmp, "log")
        with log.open("wb") as file:
            for command in (
                "clippy-driver --crate-type lib --emit=metadata --out-dir",
                "rustdoc --out-dir",
            ):
                # Either may fail; a lint it does not report stays required.
                lib.status(command, tmp, probe, stdout=file, stderr=subprocess.STDOUT)
        text = log.read_text(encoding="utf-8")
    found: list[str] = re.findall(
        r"^warning.*unknown lint: `(.*)`$", text, re.MULTILINE
    )
    if "test_unstable_lint" not in found:
        unparsed("detect unstable lints")
    return set(found)


def manifest() -> dict[str, tuple[str, bool]]:
    """Return each lint Cargo.toml sets, its level and whether a comment follows."""
    found: dict[str, tuple[str, bool]] = {}
    tool = ""
    for line in read("Cargo.toml"):
        if line.startswith("["):
            section = re.match(r"\[workspace\.lints\.(rust|clippy|rustdoc)\]", line)
            tool = section[1] if section else ""
        elif tool and (setting := re.match(r"([A-Za-z0-9_-]+)[ \t]*=", line)):
            name: str = setting[1]
            name = name.replace("-", "_")
            if tool != "rust":
                name = f"{tool}::{name}"
            if name == "clippy::all":
                name = "clippy::default"
            named = re.search(r'"(allow|warn|deny|forbid|expect)"', line)
            level: str = named[1] if named else "?"
            found[name] = (level, re.search(r"#[ \t]*[^ \t]", line) is not None)
    return found


def check_levels() -> None:
    """Fail unless every lint is covered.

    It is when set to deny or forbid (a group covers its members), allowed with a
    reason, denied by default, or warned by default while `warnings` is denied.
    """
    lints, groups = known()
    levels = manifest()
    covered = unstable(lints)
    problems = []
    for name, (level, reason) in levels.items():
        if level in {"deny", "forbid"}:
            covered |= {name, *groups.get(name, [])}
        elif level == "allow" and name not in groups:
            if reason:
                covered.add(name)
            else:
                problems.append(f"invalid: {name} = {level} without reason")
        else:
            problems.append(f"invalid: {name} = {level}")
    fine = {"deny"}
    if levels.get("warnings", ("", False))[0] == "deny":
        fine.add("warn")
    problems += [
        f"missing: {name} ({level})"
        for name, level in lints.items()
        if name not in covered and level not in fine
    ]
    if problems:
        sys.exit("\n".join(sorted(problems)))


def check_clippy() -> None:
    """Fail unless clippy.toml has every strict setting, and a reason at any other."""
    if not Path("clippy.toml").is_file():
        sys.exit("clippy.toml: missing")
    settings = read("clippy.toml")
    unset = [line for line in STRICT if line not in settings]
    if unset:
        sys.exit("\n".join(f"clippy.toml: set {line}" for line in unset))
    reasoned = re.compile("[a-z-]+ = [^#]+ # [^ ]")
    bare = [s for s in settings if s not in STRICT and not reasoned.match(s)]
    if bare:
        sys.exit(
            "\n".join(f"clippy.toml: {line}: give a reason after #" for line in bare)
        )


def check_unsafe() -> None:
    """Fail unless unsafe code is forbidden, and named elsewhere only to do so."""
    for root in ROOTS:
        if FORBID not in read(root):
            sys.exit(f"{root}: add {FORBID}")
    # Finds at least those.
    hits = lib.output(
        "git grep -nE --untracked 'unsafe[_-]code' --"
        " ':!ci/lints.py' ':!tests/memory/src/lib.rs'"
    )
    bad = [hit for hit in hits.splitlines() if not NAMED.fullmatch(hit)]
    if bad:
        only = "outside tests/memory/src/lib.rs, name unsafe code only to forbid it"
        sys.exit("\n".join([*bad, f"lints.py: {only}"]))


def check_members() -> None:
    """Fail unless every member inherits the workspace's lints."""
    text = Path("Cargo.toml").read_text(encoding="utf-8")
    found = re.search(r"^members = \[(.*)\]$", text, re.MULTILINE)
    members: list[str] = re.findall(r'[^", ]+', found[1] if found else "")
    if not members:
        unparsed("parse the workspace members")
    for member in members:
        section = ""
        inherits = False
        for line in read(f"{member}/Cargo.toml"):
            if line.startswith("["):
                section = line
            elif section == "[lints]" and line == "workspace = true":
                inherits = True
        if not inherits:
            sys.exit(f"{member}/Cargo.toml: add [lints] workspace = true")


os.chdir(lib.ROOT)
check_levels()
check_clippy()
check_unsafe()
check_members()
