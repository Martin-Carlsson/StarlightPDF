"""Prints the areas to run, sorted, for the changed paths on stdin, one per line.

Given the event pull_request or push, leaves out those whose script has a line
"# nightly": only the nightly and runs by hand run them.
"""

import os
import sys
from fnmatch import fnmatchcase
from pathlib import Path

import lib

# A `*` stands for any text, slashes included. In areas, "*" is every area and "ci-*"
# every area of tests/ci/.
Rules = tuple[tuple[tuple[str, ...], tuple[str, ...]], ...]

CORE = ("core", "core-no-default-features")
MEMORY = ("memory", "memory-pages", "memory-save", "memory-split")
DOCS = ("docs-javascript", "docs-python", "docs-rust")
JAVASCRIPT = (
    "javascript",
    "javascript-join",
    "javascript-main-thread",
    "javascript-main-thread-firefox",
    "javascript-main-thread-safari",
    "javascript-node",
    "javascript-split",
    "javascript-worker",
    "javascript-worker-firefox",
    "javascript-worker-safari",
)
FUZZ = tuple(row[0] for row in lib.fuzz_rows())
MANIFEST = ("audits", "dependencies", "dependency-licenses")
# What compiles the core.
BUILD = ("python", "website", *CORE, *MEMORY, *JAVASCRIPT, *DOCS, *FUZZ)

# In each table, the first rule a path matches selects its areas.
TABLES: tuple[Rules, ...] = (
    (
        # ci-release checks every workflow's permissions and secrets; ci-checkout these
        # two's check-out steps.
        (
            (".github/workflows/ci.yml", ".github/workflows/release.yml"),
            ("workflows", "ci-checkout", "ci-release"),
        ),
        ((".github/workflows/*",), ("workflows", "ci-release")),
        ((".github/actionlint.yaml",), ("workflows",)),
        ((".claude/settings.json", ".claude/skills/build/*.py"), ("hook",)),
        ((".claude/mods/*", ".claude-plugin/*"), ("mods",)),
        (
            ("Cargo.toml", "core/Cargo.toml", "bindings/javascript/Cargo.toml"),
            (*MANIFEST, "website"),
        ),
        (("*/Cargo.toml",), MANIFEST),
    ),
    (
        # What the workflows area lints with.
        (
            ("ci/mypy.py", "bindings/python/requirements-dev.txt", "ruff.toml"),
            ("ruff", "workflows"),
        ),
        (("*.py", "*.pyi"), ("ruff",)),
    ),
    (
        (
            (
                "bindings/python/requirements-dev.txt",
                "tests/corpus-generators/*",
                "tests/corpus/*",
            ),
            ("corpus",),
        ),
    ),
    (
        # In-crate tests do not ship.
        (("*.md", "core/src*/tests.rs", "core/src*/tests/*"), ()),
        (
            (
                "Cargo.lock",
                "Cargo.toml",
                "benchmark/*",
                "core/Cargo.toml",
                "core/data/*",
                "core/src/*",
                "rust-toolchain.toml",
            ),
            ("benchmark",),
        ),
    ),
    # Corpus files fuzz targets compile in.
    (
        (("tests/corpus/edit/fox.ttf",), ("fuzz", "fuzz-edit", "fuzz-replace")),
        (("tests/corpus/render/font-cff.cff",), ("fuzz", "fuzz-2")),
        (("tests/corpus/render/font-truetype.ttf",), ("fuzz",)),
        (
            ("tests/corpus/render/image-grey-alpha.png",),
            ("fuzz", "fuzz-save", "fuzz-save-2", "fuzz-save-3", "fuzz-save-4"),
        ),
    ),
    (
        (("README.md",), ("ci-dependencies", "dependencies", "website-dependencies")),
        (("website/package.json",), ("website", "website-dependencies")),
        (
            ("website/pnpm-lock.yaml",),
            ("website", "website-advisories", "website-dependencies"),
        ),
        (("website/src/docs/*",), ("website", *DOCS)),
        # ci-areas checks that the files they open select them.
        (("website/tests/*",), ("ci-areas", "website")),
        (("website/*",), ("website",)),
        (("ruff.toml",), ("docs-python",)),
        (("*.md", "ci/bundled_data.py"), ()),
        (("ci/licenses.py", "LICENSES/*", "REUSE.toml"), ("ci-licenses",)),
        (("ci/dependencies.py",), ("ci-dependencies", "dependencies")),
        (("ci/python-dependencies.py",), ("ci-python-dependencies", "dependencies")),
        (
            ("ci/website-dependencies.py",),
            ("ci-website-dependencies", "website-dependencies"),
        ),
        (("ci/check/benchmark.py",), ("ci-areas", "ci-benchmark", "ci-deploy")),
        (
            ("ci/check/corpus.py",),
            ("ci-areas", "ci-corpus", "ci-deploy", "corpus"),
        ),
        (
            ("ci/check/website-dependencies.py",),
            (
                "ci-areas",
                "ci-deploy",
                "ci-website-dependencies",
                "website-dependencies",
            ),
        ),
        # ci-deploy runs these two.
        (
            ("ci/wasm-package.py",),
            ("ci-deploy", "docs-javascript", "website", *JAVASCRIPT),
        ),
        (
            ("ci/notices.py",),
            (
                "ci-notices",
                "docs-javascript",
                "docs-python",
                "python",
                "website",
                *JAVASCRIPT,
            ),
        ),
        (
            ("ci/javascript-package.py",),
            ("ci-deploy", "docs-javascript", *JAVASCRIPT),
        ),
        (("ci/docs.py",), ("ci-docs", *DOCS)),
        (("ci/workflows.py",), ("ci-workflows", "workflows")),
        (("ci/release.py",), ("ci-release",)),
        (("ci/digests.py",), ("ci-digests",)),
        (("ci/unit.py",), ("python", "ci-*")),
        (("ci/newest.py",), ("ci-deploy",)),
        (("ci/pypi.py",), ("ci-pypi",)),
        (("ci/mypy.py",), ("corpus", "docs-python", "python")),
        (("ci/memory-tests.py",), ("ci-memory-tests", *MEMORY)),
        (("ci/fuzz.py",), ("ci-fuzz", *FUZZ)),
        (("ci/fuzz-areas.txt",), ("ci-areas", "ci-deploy", *FUZZ)),
        (("ci/lints.py",), ("core", "fuzz", "javascript", "memory", "python")),
        (
            ("clippy.toml",),
            ("docs-rust", "fuzz", "javascript", "memory", "python", *CORE),
        ),
        # The area map, its areas and what every area runs.
        (
            (
                "ci/areas.py",
                "ci/check.py",
                "ci/lib.py",
                "ci/setup.py",
                ".github/workflows/ci.yml",
            ),
            ("*",),
        ),
        # ci-areas checks the area list they make; ci-deploy reads it.
        (("ci/check/*.py",), ("ci-areas", "ci-deploy")),
        (("tests/ci/test_*.py",), ("ci-areas",)),
        (
            ("Cargo.lock",),
            ("advisories", "ci-dependencies", *MANIFEST, *BUILD),
        ),
        (
            ("deny.toml",),
            (
                "advisories",
                "dependencies",
                "dependency-licenses",
                "tool-dependencies",
                "website-dependencies",
            ),
        ),
        (("ci/tools/*",), ("tool-dependencies",)),
        (("supply-chain/*",), ("audits",)),
        (
            (
                "bindings/javascript/Cargo.toml",
                "bindings/javascript/package.json",
                "bindings/javascript/tsconfig.json",
                "bindings/javascript/lib/*",
                "bindings/javascript/node.d.ts",
                "bindings/javascript/src/*",
            ),
            ("docs-javascript", "website", *JAVASCRIPT),
        ),
        (
            (
                "bindings/javascript/tests/chrome.mts",
                "bindings/javascript/tests/reporter.mts",
            ),
            ("website", *JAVASCRIPT),
        ),
        (
            ("bindings/javascript/.prettierrc.json",),
            ("docs-javascript", *JAVASCRIPT),
        ),
        (("bindings/javascript/*",), JAVASCRIPT),
        (
            ("bindings/python/requirements-dev.txt",),
            ("dependencies", "docs-python", "python"),
        ),
        (("bindings/python/tests/*",), ("python",)),
        (("bindings/python/*",), ("docs-python", "python")),
        (("LICENSE",), ("python", "website", *JAVASCRIPT)),
        # The corpus generators the Python tests import.
        (
            (
                "tests/corpus-generators/pdf.py",
                "tests/corpus-generators/security.py",
                "tests/corpus-generators/signatures.py",
                "tests/corpus-generators/xref.py",
            ),
            ("python",),
        ),
        (("tests/ci/*", "tests/corpus-generators/*"), ()),
        (
            ("core/tests/conformance/inflate.rs", "core/tests/support/syntax.rs"),
            ("fuzz", "fuzz-redact", *CORE),
        ),
        (("core/tests/support/pdf.rs",), (*CORE, *MEMORY)),
        (("core/tests/*", "tests/unicode/*"), CORE),
        (("tests/memory/*",), MEMORY),
        # memory lints it.
        (("benchmark/*",), ("memory",)),
        (("core/*",), BUILD),
        # `corpus` adds to these.
        (("tests/corpus/*",), ("python", *CORE, *MEMORY, *JAVASCRIPT)),
        ((".cargo/*",), ("audits", "dependency-licenses", *BUILD)),
        (("tests/*", "ci/*"), ("python", *CORE, *MEMORY, *JAVASCRIPT)),
        (("fuzz/*",), FUZZ),
        # Need no area but those above.
        (
            (
                ".architecture-decisions/*",
                ".claude/*",
                ".claude-plugin/*",
                ".github/*",
                "assets/*",
                ".gitattributes",
                ".gitignore",
                ".mcp.json",
                "favicon.ico",
            ),
            (),
        ),
        # Unknown: every area.
        (("*/*",), ("*",)),
        (("*.toml",), BUILD),
        (("*",), ("*",)),
    ),
)


def mapped(path: str) -> set[str]:
    """Return the areas the tables select for `path`."""
    found = {"licenses"}
    for rules in TABLES:
        for patterns, areas in rules:
            if any(fnmatchcase(path, pattern) for pattern in patterns):
                found.update(areas)
                break
    return found


def made(path: str) -> set[str]:
    """Return the area the script or test at `path`, if still there, makes."""
    stem = Path(path).stem
    if Path(path).is_file():
        if fnmatchcase(path, "ci/check/*.py"):
            return {stem}
        if fnmatchcase(path, "tests/ci/test_*.py"):
            return {f"ci-{stem.removeprefix('test_').replace('_', '-')}"}
    return set()


def corpus(paths: list[str]) -> set[str]:
    """Return the areas that read or are seeded with a corpus file of `paths`."""
    found: set[str] = set()
    # As the website's tests name the files they open: "DIRECTORY", "NAME".
    website = [
        file.read_text(encoding="utf-8") for file in Path("website/tests").glob("*.mts")
    ]
    for path in paths:
        if fnmatchcase(path, "tests/corpus/*/*") or path.startswith(
            "tests/corpus-generators/"
        ):
            name = '"{}", "{}"'.format(*path.split("/")[-2:])
            if any(name in text for text in website):
                found.add("website")
    files = [
        path.removeprefix("tests/corpus/")
        for path in paths
        if path.startswith("tests/corpus/") and not path.endswith(".md")
    ]
    examples = Path("ci/docs.py").read_text(encoding="utf-8")
    if any(f'"{file}"' in examples for file in files):
        found.update(DOCS)
    found.update(row[0] for row in lib.fuzz_rows() if lib.seeded(row[1], files))
    return found


def select(paths: list[str]) -> set[str]:
    """Return the areas of `paths`."""
    found = corpus(paths).union(*map(mapped, paths), *map(made, paths))
    groups = {area for area in found if "*" in area}
    if groups:
        listed = lib.output("python3 ci/check.py --list").splitlines()
        names = [line.split()[0] for line in listed]
        found -= groups
        found.update(n for n in names if any(fnmatchcase(n, g) for g in groups))
    # Native and WebAssembly save digests meet in CI.
    if found & {"core", "javascript-node"}:
        found |= {"core", "javascript-node"}
    return found


def main() -> None:
    """Print the areas."""
    os.chdir(lib.ROOT)
    with open(0, encoding="utf-8", errors="surrogateescape") as file:
        given = file.read()
    found = select(given.removesuffix("\n").split("\n") if given else [])
    if sys.argv[1:2] in (["pull_request"], ["push"]):
        for script in Path("ci/check").glob("*.py"):
            if "# nightly" in script.read_text(encoding="utf-8").splitlines():
                found.discard(script.stem)
    sys.stdout.writelines(f"{area}\n" for area in sorted(found))


main()
