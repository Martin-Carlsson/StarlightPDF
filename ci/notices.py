"""Writes the third-party notices of a package: each crate built in, std, npm packages.

Per crate or `--npm` package: version, license used (Apache-2.0 where an OR offers it),
any NOTICE file (Apache License 2.0, 4(d)); an npm package's own license files too.
Each license text follows once, then the THIRD-PARTY-NOTICES.txt of each workspace
crate built in, for the data it bundles, but the sections whose starts its
`[package.metadata.notices]` lists under a feature that is off.
"""

import argparse
import json
import pathlib
import re
import subprocess
import sys
from typing import TypedDict, cast

LICENSES = pathlib.Path(__file__).resolve().parents[1] / "LICENSES"
RULE = f"{'=' * 72}\n"
STD = "Apache-2.0 AND Unicode-3.0 AND Apache-2.0 WITH LLVM-exception"
# A license identifier and its exception, if any.
Term = tuple[str, str | None]


class Package(TypedDict):
    """A `cargo metadata` package."""

    id: str
    name: str
    version: str
    license: str | None
    manifest_path: str
    metadata: dict[str, dict[str, list[str]]] | None


class Metadata(TypedDict):
    """`cargo metadata` output."""

    packages: list[Package]
    workspace_members: list[str]


def run(*args: str) -> str:
    """Return the standard output of `args`."""
    return subprocess.run(  # noqa: S603 arguments are this script's
        args, check=True, stdout=subprocess.PIPE, encoding="utf-8"
    ).stdout


OPERATORS = ("AND", "OR", "WITH")


def _identifier(stack: list[str]) -> str:
    if not stack or stack[-1] in ("(", ")", *OPERATORS):
        raise ValueError
    return stack.pop()


def _one(stack: list[str]) -> list[Term]:
    if stack and stack[-1] == "(":
        stack.pop()
        terms = _either(stack)
        if stack[-1:] != [")"]:
            raise ValueError
        stack.pop()
        return terms
    term = _identifier(stack)
    if stack and stack[-1] == "WITH":
        stack.pop()
        return [(term, _identifier(stack))]
    return [(term, None)]


def _every(stack: list[str]) -> list[Term]:
    terms = _one(stack)
    while stack and stack[-1] == "AND":
        stack.pop()
        terms += _one(stack)
    return terms


def _either(stack: list[str]) -> list[Term]:
    options = [_every(stack)]
    while stack and stack[-1] == "OR":
        stack.pop()
        options.append(_every(stack))
    apache = (o for o in options if any(i == "Apache-2.0" for i, _ in o))
    return next(apache, options[0])


def _whole(stack: list[str]) -> list[Term]:
    terms = _either(stack)
    if stack:
        raise ValueError
    return terms


def resolve(expression: str) -> list[Term]:
    """Return the licenses SPDX `expression` is used under: Apache-2.0 from an OR.

    Cargo's deprecated `/` reads as OR.
    """
    spaced = expression.replace("/", " OR ").replace("(", " ( ").replace(")", " ) ")
    stack = spaced.split()[::-1]
    try:
        return _whole(stack)
    except ValueError:
        sys.exit(f"invalid license expression: {expression}")


def read(path: pathlib.Path) -> str:
    """Return the text of `path`, trimmed."""
    lines = path.read_text(encoding="utf-8").strip().splitlines()
    return "\n".join(line.rstrip() for line in lines)


def text_file(package: Package, files: list[pathlib.Path], term: str) -> pathlib.Path:
    """Return the file with `term`'s text for `package`: its own, else LICENSES/."""
    keyword = term.split("-", maxsplit=1)[0].upper()
    own = [f for f in files if keyword in f.name.upper()]
    if len(own) == 1:
        return own[0]
    words = (package["license"] or "").replace("(", " ").replace(")", " ").split()
    ids = set(words) - set(OPERATORS)
    if len(ids) == 1 and len(files) == 1:
        return files[0]
    shared = LICENSES / f"{term}.txt"
    if shared.is_file():
        return shared
    sys.exit(f"{package['name']} {package['version']}: no text of {term}")


def bundled(
    metadata: Metadata, members: set[str], built: dict[str, set[str]], terms: set[Term]
) -> list[str]:
    """Return each `built` member's notices file, less the sections of features off.

    Add its license to `terms`.
    """
    data = []
    for p in metadata["packages"]:
        path = pathlib.Path(p["manifest_path"]).parent / "THIRD-PARTY-NOTICES.txt"
        if p["id"] in members and p["name"] in built and path.is_file():
            terms.update(resolve(p["license"] or ""))
            features = (p["metadata"] or {}).get("notices", {})
            off = tuple(
                start
                for feature, starts in features.items()
                if feature not in built[p["name"]]
                for start in starts
            )
            between = f"\n\n{RULE}"
            text = path.read_text(encoding="utf-8").removesuffix("\n")
            kept = (s for s in text.split(between) if not s.startswith(off))
            data.append(f"{RULE}{between.join(kept)}\n")
    return data


def lacks(metadata: Metadata, members: set[str], name: str, terms: set[Term]) -> None:
    """Fail when the license of member `name` lacks one of `terms`."""
    [declared] = [
        p["license"] or ""
        for p in metadata["packages"]
        if p["id"] in members and p["name"] == name
    ]
    if lacking := sorted(terms - set(resolve(declared)), key=str):
        sys.exit(f"{name}: license lacks {lacking}, which its notices use")


def npm(directory: pathlib.Path) -> Package:
    """Return npm package `directory` as a `Package`."""
    manifest = directory / "package.json"
    data = cast("dict[str, str]", json.loads(manifest.read_text(encoding="utf-8")))
    return {
        "id": str(directory),
        "name": data["name"],
        "version": data["version"],
        "license": data.get("license"),
        "manifest_path": str(manifest),
        "metadata": None,
    }


# Each license text: its number and identifier.
Texts = dict[str, tuple[int, str]]


def label(texts: Texts, path: pathlib.Path, term: str) -> str:
    """Return `term` and the number of `path`'s text in `texts`, adding it."""
    number, _ = texts.setdefault(read(path), (len(texts) + 1, term))
    return f"{term} [{number}]"


def entry(package: Package, *, is_npm: bool, texts: Texts) -> str:
    """Return the entry of `package`, adding its license texts to `texts`."""
    key = package["name"], package["version"]
    if package["license"] is None:
        sys.exit(f"{key[0]} {key[1]}: no license expression")
    directory = pathlib.Path(package["manifest_path"]).parent
    files = sorted(f for f in directory.iterdir() if f.is_file())
    licenses = [
        f for f in files if re.match(r"(LICEN[CS]E|COPYING)", f.name, re.IGNORECASE)
    ]
    if is_npm and not licenses:
        sys.exit(f"{key[0]} {key[1]}: no license file")
    used = " AND ".join(
        label(texts, text_file(package, licenses, term), term)
        + (
            f" WITH {label(texts, text_file(package, licenses, exception), exception)}"
            if exception
            else ""
        )
        for term, exception in resolve(package["license"])
    )
    # An npm package's own license texts hold its copyright: each is passed on.
    notices = "".join(
        f"\n{f.name}:\n{read(f)}\n"
        for f in files
        if f.name.upper().startswith("NOTICE")
        or (is_npm and f in licenses and read(f) not in texts)
    )
    return f"{key[0]} {key[1]}: {used}\n{notices}"


def main() -> None:
    """Write the notices."""
    parser = argparse.ArgumentParser(description=__doc__)
    for option in ("manifest-path", "package", "target", "output"):
        parser.add_argument(f"--{option}", required=True)
    parser.add_argument("--no-default-features", action="store_true")
    parser.add_argument("--npm", help="a file of npm package directories, one a line")
    args = parser.parse_args()
    manifest, name = cast("str", args.manifest_path), cast("str", args.package)
    target, output = cast("str", args.target), cast("str", args.output)
    npm_list = cast("str | None", args.npm)
    no_defaults = cast("bool", args.no_default_features)
    defaults = ("--no-default-features",) if no_defaults else ()
    cargo = ("cargo", "--offline")
    metadata = cast(
        "Metadata",
        json.loads(
            run(
                *cargo,
                "metadata",
                "--format-version",
                "1",
                "--manifest-path",
                manifest,
                "--filter-platform",
                target,
            )
        ),
    )
    members = set(metadata["workspace_members"])
    packages = {(p["name"], p["version"]): p for p in metadata["packages"]}
    own = {p["name"] for p in metadata["packages"] if p["id"] in members}
    built: set[tuple[str, str]] = set()
    # Each member built in: its features.
    members_built: dict[str, set[str]] = {}
    tree = run(
        *cargo,
        "tree",
        "-e",
        "normal,no-proc-macro",
        "--prefix",
        "none",
        "--manifest-path",
        manifest,
        "-p",
        name,
        "--target",
        target,
        "--format",
        "{p}|{f}",
        *defaults,
    )
    for line in tree.splitlines():
        package, _, features = line.removesuffix(" (*)").partition("|")
        parts = package.split(" ")
        if len(parts) > 1 and parts[0] not in own:
            built.add((parts[0], parts[1].removeprefix("v")))
        elif parts[0] in own:
            members_built[parts[0]] = set(features.split(","))

    texts: Texts = {}
    crates = [packages[key] for key in sorted(built)]
    lines = (
        pathlib.Path(npm_list).read_text(encoding="utf-8").splitlines()
        if npm_list
        else []
    )
    entries = [entry(c, is_npm=False, texts=texts) for c in crates] + [
        entry(npm(pathlib.Path(line)), is_npm=True, texts=texts) for line in lines
    ]
    # Each license the notices use.
    terms = set(resolve(STD))
    for crate in crates:
        terms.update(resolve(crate["license"] or ""))

    sysroot = pathlib.Path(run("rustc", "--print", "sysroot").strip())
    std_licenses = sysroot / "share/doc/rust/licenses"

    def std(term: str) -> str:
        path = std_licenses / f"{term}.txt"
        if not path.is_file():
            sys.exit(f"Rust standard library: no {path}")
        return label(texts, path, term)

    version = run("rustc", "--version").split()[1]
    used = " AND ".join(
        std(term) + (f" WITH {std(exception)}" if exception else "")
        for term, exception in resolve(STD)
    )
    entries.append(f"Rust standard library {version}: {used}\n")

    data = bundled(metadata, members, members_built, terms)
    head = (
        "Third-party notices: each crate built into this package and the Rust standard"
        "\nlibrary, with its version, the license it is used under and any notice file"
        "\nof its own. [n] names a license text below."
        + (" Then the data built in." if data else "")
        + ("\nEach npm package served with it is named the same way." if lines else "")
        + "\n"
    )
    license_texts = (
        f"{RULE}[{number}] {term}\n\n{text}\n" for text, (number, term) in texts.items()
    )
    lacks(metadata, members, name, terms)
    pathlib.Path(output).write_text(
        "\n".join([head, *entries, *license_texts, *data]),
        encoding="utf-8",
        newline="\n",
    )


if __name__ == "__main__":
    main()
