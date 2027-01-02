"""Checks which areas ci/areas.py selects for changed paths."""

import pathlib
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from os import devnull, environ

ROOT = pathlib.Path(__file__).resolve().parents[2]
# Files every area depends on.
OWN = (
    "ci/areas.py",
    "ci/check.py",
    "ci/lib.py",
    "ci/setup.py",
    ".github/workflows/ci.yml",
)
CORE = {"core", "core-no-default-features"}
MEMORY = {"memory", "memory-pages", "memory-save", "memory-split"}
FUZZ = {
    "fuzz",
    "fuzz-2",
    "fuzz-3",
    "fuzz-4",
    "fuzz-edit",
    "fuzz-files",
    "fuzz-fonts",
    "fuzz-fonts-2",
    "fuzz-fonts-3",
    "fuzz-fonts-4",
    "fuzz-rebuild",
    "fuzz-redact",
    "fuzz-render",
    "fuzz-replace",
    "fuzz-save",
    "fuzz-save-2",
    "fuzz-save-3",
    "fuzz-save-4",
    "fuzz-search",
    "fuzz-shading",
    "fuzz-shape",
    "fuzz-signatures",
    "fuzz-structure",
    "fuzz-structure-2",
    "fuzz-tiff",
}
# Fuzz areas whose seeds are every PDF of the corpus.
PDF_FUZZ = {
    "fuzz-rebuild",
    "fuzz-redact",
    "fuzz-render",
    "fuzz-save",
    "fuzz-save-2",
    "fuzz-save-3",
    "fuzz-save-4",
    "fuzz-structure",
    "fuzz-structure-2",
}
DOCS = {"docs-javascript", "docs-python", "docs-rust"}
JAVASCRIPT = {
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
}
# Stands in for ci/mypy.py: notes the files given, and fails a run given FAILING.
MYPY = """import os
import pathlib
import sys

files = set()
for arg in map(pathlib.Path, sys.argv[2:]):
    for path in arg.rglob("*.py") if arg.is_dir() else [arg]:
        files.add(os.path.relpath(path.resolve()))
with open("typed.txt", "a", encoding="utf-8") as typed:
    typed.writelines(f"{file}\\n" for file in files)
sys.exit(os.environ["FAILING"] in files)
"""


def python(
    *args: str,
    cwd: pathlib.Path = ROOT,
    env: dict[str, str] | None = None,
    stdin: str = "",
    check: bool = True,
) -> subprocess.CompletedProcess[str]:
    """Run Python with `args` in `cwd`, `env` added to the environment."""
    return subprocess.run(  # noqa: S603 arguments are this test's
        [sys.executable, *args],
        cwd=cwd,
        env={**environ, **(env or {})},
        input=stdin,
        capture_output=True,
        text=True,
        check=check,
    )


def areas(*paths: str, event: str = "") -> set[str]:
    """Return the areas ci/areas.py selects for `paths` on `event`."""
    stdin = "".join(f"{path}\n" for path in paths)
    return set(python("ci/areas.py", event, stdin=stdin).stdout.split())


def systems(root: pathlib.Path = ROOT) -> dict[str, list[str]]:
    """Return the systems of each area `ci/check.py --list` prints in `root`."""
    out = python("ci/check.py", "--list", cwd=root).stdout
    return {area: os for area, *os in map(str.split, out.splitlines())}


class AreasTest(unittest.TestCase):
    """Areas selected for changed paths."""

    def accepted(self) -> set[str]:
        """Return the areas ci/check.py lists."""
        return set(systems())

    def test_includes(self) -> None:
        """Each path selects at least its areas."""
        cases = {
            "Cargo.lock": {
                "advisories",
                "audits",
                *CORE,
                "dependency-licenses",
                "dependencies",
                "javascript",
                "licenses",
                "python",
                "website",
            },
            "README.md": {"dependencies", "licenses", "website-dependencies"},
            "Cargo.toml": {
                "audits",
                "dependencies",
                "dependency-licenses",
                "licenses",
                "website",
            },
            "core/Cargo.toml": {
                "audits",
                "dependencies",
                "dependency-licenses",
                "licenses",
                "website",
            },
            "bindings/javascript/Cargo.toml": {
                "audits",
                "dependencies",
                "dependency-licenses",
                "licenses",
                "website",
            },
            "rust-toolchain.toml": {"website"},
            ".cargo/config.toml": {"website"},
            "website/src/routes/+page.svelte": {"website"},
            "website/CLAUDE.md": {"website"},
            "website/package.json": {"website", "website-dependencies"},
            "website/pnpm-lock.yaml": {
                "website",
                "website-advisories",
                "website-dependencies",
            },
            "bindings/python/Cargo.toml": {
                "audits",
                "dependencies",
                "dependency-licenses",
                "licenses",
            },
            "tests/memory/Cargo.toml": {
                "audits",
                "dependencies",
                "dependency-licenses",
                "licenses",
            },
            "ci/dependencies.py": {"ci-dependencies", "dependencies", "licenses"},
            "ci/workflows.py": {"ci-workflows", "licenses", "workflows"},
            ".claude-plugin/marketplace.json": {"licenses", "mods"},
            "tests/corpus/fonts/new.pdf": {"core", "corpus", *PDF_FUZZ, "licenses"},
            "tests/corpus/header/empty.pdf": {
                *CORE,
                *MEMORY,
                *PDF_FUZZ,
                "fuzz-files",
                *JAVASCRIPT,
                "python",
                "licenses",
            },
            "tests/corpus/render/dct-baseline.jpg": {
                "fuzz-2",
                "fuzz-files",
                "licenses",
            },
            "tests/corpus/blocks/ab.pdf": {*DOCS, "core", "python"},
            "tests/conformance/open.tsv": {"core", *JAVASCRIPT, "python", "licenses"},
            "tests/corpus/optimize/gray-fn-domain-defect.pdf": {"core", "corpus"},
            "tests/corpus/optimize/gray-mesh-bits.pdf": {"core", "corpus"},
            "tests/corpus/redact/forms-many.pdf": {"core", "corpus"},
            "tests/corpus/render/bundled-faces.pdf": {"core", "corpus"},
            "tests/corpus/page-count/xref-stream-index-overlap.pdf": {"core", "corpus"},
            "fuzz/fuzz_targets/page_count.rs": {*FUZZ, "licenses"},
            "bindings/python/src/lib.rs": {"python", "licenses"},
            "bindings/javascript/src/lib.rs": {*JAVASCRIPT, "licenses", "website"},
            "bindings/javascript/package.json": {*JAVASCRIPT, "licenses", "website"},
            "bindings/javascript/node.d.ts": {*JAVASCRIPT, "licenses", "website"},
            "bindings/javascript/tests/chrome.mts": {
                *JAVASCRIPT,
                "licenses",
                "website",
            },
            "bindings/javascript/tests/reporter.mts": {
                *JAVASCRIPT,
                "licenses",
                "website",
            },
            "ci/wasm-package.py": {
                *JAVASCRIPT,
                "ci-deploy",
                "licenses",
                "ruff",
                "website",
            },
            "ci/licenses.py": {"licenses", "ruff"},
            "tests/ci/test_areas.py": {"licenses", "ruff"},
            "bindings/python/starlightpdf/__init__.pyi": {"licenses", "python", "ruff"},
        }
        for path, expected in cases.items():
            with self.subTest(path=path):
                self.assertLessEqual(expected, areas(path))

    def test_exact(self) -> None:
        """Each path selects exactly its areas."""
        cases = {
            "ci/bundled_data.py": {"licenses", "ruff"},
            "ruff.toml": {"docs-python", "licenses", "ruff", "workflows"},
            "bindings/javascript/.prettierrc.json": {
                "core",
                "docs-javascript",
                *JAVASCRIPT,
                "licenses",
            },
            "ci/release.py": {"ci-release", "licenses", "ruff"},
            "ci/newest.py": {"ci-deploy", "licenses", "ruff"},
            "ci/pypi.py": {"ci-pypi", "licenses", "ruff"},
            "tests/ci/test_pypi.py": {"ci-areas", "ci-pypi", "licenses", "ruff"},
            ".github/workflows/release.yml": {
                "ci-checkout",
                "ci-release",
                "licenses",
                "workflows",
            },
            ".github/workflows/building.yml": {"ci-release", "licenses", "workflows"},
            "tests/ci/test_notices.py": {"ci-areas", "ci-notices", "licenses", "ruff"},
            "tests/ci/test_fuzz.py": {"ci-areas", "ci-fuzz", "licenses", "ruff"},
            "tests/ci/test_removed.py": {"ci-areas", "licenses", "ruff"},
            "REUSE.toml": {"ci-licenses", "licenses"},
            "ci/fuzz-areas.txt": {*FUZZ, "ci-areas", "ci-deploy", "licenses"},
            "ci/mypy.py": {
                "corpus",
                "docs-python",
                "licenses",
                "python",
                "ruff",
                "workflows",
            },
            "ci/memory-tests.py": {
                "ci-memory-tests",
                "licenses",
                *MEMORY,
                "ruff",
            },
            "tests/corpus-generators/generate.py": {"corpus", "licenses", "ruff"},
            "tests/corpus-generators/security.py": {
                "corpus",
                "licenses",
                "python",
                "ruff",
            },
            "bindings/python/requirements-dev.txt": {
                "corpus",
                "dependencies",
                "docs-python",
                "licenses",
                "python",
                "ruff",
                "workflows",
            },
            "core/tests/open.rs": {*CORE, "javascript-node", "licenses"},
            "core/tests/conformance/inflate.rs": {
                *CORE,
                "fuzz",
                "fuzz-redact",
                "javascript-node",
                "licenses",
            },
            "core/tests/support/syntax.rs": {
                *CORE,
                "fuzz",
                "fuzz-redact",
                "javascript-node",
                "licenses",
            },
            "core/tests/support/pdf.rs": {
                *CORE,
                "javascript-node",
                "licenses",
                *MEMORY,
            },
            "tests/memory/src/lib.rs": {"licenses", *MEMORY},
            "supply-chain/audits.toml": {"audits", "licenses"},
            "deny.toml": {
                "advisories",
                "dependencies",
                "dependency-licenses",
                "licenses",
                "tool-dependencies",
                "website-dependencies",
            },
            "ci/tools/cargo-fuzz/Cargo.lock": {"licenses", "tool-dependencies"},
            "website/src/app.css": {"licenses", "website"},
            "website/tests/tool.mts": {"ci-areas", "licenses", "website"},
            "bindings/javascript/README.md": {"licenses"},
            "bindings/javascript/tests/api.test.mts": {*JAVASCRIPT, "core", "licenses"},
            ".claude/skills/build/SKILL.md": {"licenses"},
            ".claude/skills/build/hook.py": {"hook", "licenses", "ruff"},
            ".claude/skills/build/test_hook.py": {"hook", "licenses", "ruff"},
            ".claude/settings.json": {"hook", "licenses"},
            ".claude/mods/version.py": {"licenses", "mods", "ruff"},
            "core/src/lib.rs": {
                *CORE,
                *DOCS,
                *MEMORY,
                *FUZZ,
                *JAVASCRIPT,
                "benchmark",
                "licenses",
                "python",
                "website",
            },
            "ci/fuzz.py": {*FUZZ, "ci-fuzz", "licenses", "ruff"},
            "ci/javascript-package.py": {
                *JAVASCRIPT,
                "ci-deploy",
                "core",
                "docs-javascript",
                "licenses",
                "ruff",
            },
            "ci/notices.py": {
                *JAVASCRIPT,
                "core",
                "ci-notices",
                "docs-javascript",
                "docs-python",
                "licenses",
                "python",
                "ruff",
                "website",
            },
            "ci/lints.py": {
                "core",
                "fuzz",
                "javascript",
                "javascript-node",
                "licenses",
                "memory",
                "python",
                "ruff",
            },
            "clippy.toml": {
                *CORE,
                "docs-rust",
                "fuzz",
                "javascript",
                "javascript-node",
                "licenses",
                "memory",
                "python",
            },
            "ci/new.py": {
                *CORE,
                *MEMORY,
                *JAVASCRIPT,
                "licenses",
                "python",
                "ruff",
            },
            "ci/check/removed.py": {"ci-areas", "ci-deploy", "licenses", "ruff"},
            "ci/docs.py": {*DOCS, "ci-docs", "licenses", "ruff"},
            "website/src/docs/features/pages.md": {*DOCS, "licenses", "website"},
            "bindings/python/tests/test_pages.py": {"licenses", "python", "ruff"},
        }
        for script in (ROOT / "ci" / "check").glob("*.py"):
            cases[f"ci/check/{script.name}"] = {
                script.stem,
                "ci-areas",
                "ci-deploy",
                "licenses",
                "ruff",
            }
        cases["ci/check/benchmark.py"] = {
            "benchmark",
            "ci-areas",
            "ci-benchmark",
            "ci-deploy",
            "licenses",
            "ruff",
        }
        cases["ci/check/corpus.py"].add("ci-corpus")
        cases["ci/check/website-dependencies.py"].add("ci-website-dependencies")
        cases["ci/check/core.py"].add("javascript-node")
        cases["ci/check/javascript-node.py"].add("core")
        cases["ci/unit.py"] = {"licenses", "python", "ruff"} | {
            f"ci-{test.stem.removeprefix('test_').replace('_', '-')}"
            for test in (ROOT / "tests" / "ci").glob("test_*.py")
        }
        for path, expected in cases.items():
            with self.subTest(path=path):
                self.assertEqual(expected, areas(path))

    def test_benchmark(self) -> None:
        """What the shipped core or the benchmark is built from selects its area."""
        cases = {
            True: (
                "core/src/lib.rs",
                "core/data/fonts/Sans.cff",
                "Cargo.lock",
                "Cargo.toml",
                "core/Cargo.toml",
                "rust-toolchain.toml",
                "benchmark/Cargo.toml",
                "benchmark/src/bin/save.rs",
                "ci/check/benchmark.py",
            ),
            False: (
                "core/tests/open.rs",
                "core/src/crypto/tests.rs",
                "core/src/crypto/tests/vectors.rs",
                "tests/memory/src/lib.rs",
                "tests/corpus/blocks/ab.pdf",
                "tests/ci/test_benchmark.py",
                "README.md",
                "bindings/python/Cargo.toml",
                "bindings/python/src/lib.rs",
                "bindings/javascript/Cargo.toml",
                "bindings/javascript/src/lib.rs",
                "website/package.json",
                "website/src/app.css",
            ),
        }
        for selected, paths in cases.items():
            for path in paths:
                with self.subTest(path=path):
                    self.assertEqual(selected, "benchmark" in areas(path))

    def test_all(self) -> None:
        """The area map and what every area runs select every area."""
        for path in OWN:
            with self.subTest(path=path):
                self.assertEqual(self.accepted(), areas(path))

    def test_every_area_reachable_and_accepted(self) -> None:
        """Tracked files select exactly the accepted areas."""
        paths = subprocess.run(
            ["git", "ls-files"], cwd=ROOT, capture_output=True, text=True, check=True
        ).stdout.split("\n")
        own = {"", *OWN}
        others = (p for p in paths if p not in own and not p.startswith("ci/check/"))
        self.assertEqual(self.accepted(), areas(*others))

    def test_corpus_file_selects_the_fuzz_areas_it_seeds(self) -> None:
        """A corpus file selects the fuzz areas whose seeds hold it, and only those."""
        cases = {
            "tests/corpus/render/text-cff.pdf": PDF_FUZZ,
            "tests/corpus/render/cmap.txt": {"fuzz"},
            "tests/corpus/render/shading-coons.bin": {"fuzz-shading"},
            "tests/corpus/render/font-truetype-named.ttf": {
                "fuzz-fonts",
                "fuzz-fonts-2",
                "fuzz-fonts-3",
            },
            "tests/corpus/fonts/sans.ttf": {"fuzz-fonts-4"},
            "tests/corpus/images/fax-page.tif": {"fuzz-tiff"},
            "tests/corpus/.gitattributes": set(),
        }
        for path, expected in cases.items():
            with self.subTest(path=path):
                self.assertEqual(expected, FUZZ & areas(path))

    def test_corpus_file_the_website_opens(self) -> None:
        """A file the website's tests open selects them; each is named in full."""
        # library.mts names this one without corpus().
        opened = {"insert/target.pdf"}
        for test in (ROOT / "website" / "tests").glob("*.mts"):
            text = test.read_text(encoding="utf-8")
            for found in re.finditer(r"(?<!function )\bcorpus\(([^)]*)\)", text):
                call = found[1]
                names = re.fullmatch(r'(?:"\.\.", )?"([\w-]+)", "([\w.-]+)"', call)
                with self.subTest(test=test.name, call=call):
                    self.assertIsNotNone(names)
                if names:
                    opened.add(f"{names[1]}/{names[2]}")
        self.assertGreater(len(opened), 1)
        for name in sorted(opened):
            path = f"tests/corpus/{name}"
            if name.startswith("corpus-generators/"):
                path = f"tests/{name}"
            with self.subTest(path=path):
                self.assertTrue((ROOT / path).is_file())
                self.assertIn("website", areas(path))
        self.assertNotIn("website", areas("tests/corpus/fonts/new.pdf"))

    def test_corpus_file_a_fuzz_target_compiles_in(self) -> None:
        """A corpus file a fuzz target compiles in selects the areas building it."""
        cases = {
            "tests/corpus/edit/fox.ttf": {"fuzz", "fuzz-edit", "fuzz-replace"},
            "tests/corpus/render/font-cff.cff": {"fuzz", "fuzz-2", "fuzz-fonts-2"},
            "tests/corpus/render/font-truetype.ttf": {
                "fuzz",
                "fuzz-fonts",
                "fuzz-fonts-2",
                "fuzz-fonts-3",
            },
            "tests/corpus/render/image-grey-alpha.png": {
                "fuzz",
                "fuzz-files",
                "fuzz-save",
                "fuzz-save-2",
                "fuzz-save-3",
                "fuzz-save-4",
            },
        }
        for path, expected in cases.items():
            with self.subTest(path=path):
                self.assertEqual(expected, FUZZ & areas(path))

    def test_unknown_selects_every_area(self) -> None:
        """A path no rule names selects every area; one listed as needing none, none."""
        for path in ("new/lib.rs", "core-two/src/lib.rs", "new.txt"):
            with self.subTest(path=path):
                self.assertEqual(self.accepted(), areas(path))
        for path in (
            ".architecture-decisions/figure.png",
            ".claude/skills/issue/SKILL.md",
            ".github/ISSUE_TEMPLATE/config.yml",
            "assets/logo.png",
            ".gitignore",
        ):
            with self.subTest(path=path):
                self.assertSetEqual({"licenses"}, areas(path))

    def test_licenses_alone(self) -> None:
        """Prose selects only licenses."""
        self.assertSetEqual({"licenses"}, areas("GLOSSARY.md"))

    def test_binding_without_core(self) -> None:
        """A binding alone skips fuzz, the other binding and, for Python, core."""
        every = {*CORE, *MEMORY, *FUZZ, *JAVASCRIPT, "python"}
        for binding, own in (
            ("javascript", {*JAVASCRIPT, "core"}),
            ("python", {"python"}),
        ):
            with self.subTest(binding=binding):
                skipped = every - own
                path = f"bindings/{binding}/src/lib.rs"
                self.assertSetEqual(set(), skipped & areas(path))

    def test_native_with_wasm(self) -> None:
        """Core and javascript-node run together, so their save digests meet."""
        for path in ("bindings/javascript/tests/api.test.mts", "ci/check/core.py"):
            with self.subTest(path=path):
                self.assertLessEqual({"core", "javascript-node"}, areas(path))

    def test_firefox_and_safari_only_nightly_or_by_hand(self) -> None:
        """A JavaScript path selects them, but on no pull request or push."""
        path = "bindings/javascript/lib/index.ts"
        others = {a for a in JAVASCRIPT if not a.endswith(("-firefox", "-safari"))}
        for event, expected in {
            "schedule": JAVASCRIPT,
            "workflow_dispatch": JAVASCRIPT,
            "pull_request": others,
            "push": others,
        }.items():
            with self.subTest(event=event):
                self.assertEqual(expected, JAVASCRIPT & areas(path, event=event))

    def test_systems(self) -> None:
        """Each area runs on its systems; one naming none fails to list."""
        listed = systems()
        want: dict[str, list[str]] = {
            "core": ["linux", "macos", "windows"],
            "fuzz-save": ["linux"],
            "ci-areas": ["linux"],
        }
        for area, os in want.items():
            self.assertEqual(os, listed[area])
        broken = {"no line": "", "unknown system": "# Runs on: linux beos\n"}
        for case, line in broken.items():
            with self.subTest(case), tempfile.TemporaryDirectory() as tmp:
                root = pathlib.Path(tmp)
                shutil.copytree(ROOT / "ci", root / "ci")
                script = root / "ci" / "check" / "core.py"
                text = script.read_text(encoding="utf-8")
                text = text.replace("# Runs on: linux macos windows\n", line)
                script.write_text(text, encoding="utf-8")
                run = python("ci/check.py", "--list", cwd=root, check=False)
                self.assertNotEqual(0, run.returncode)

    def test_ci_scripts_typed(self) -> None:
        """The ruff area type checks each script and fails if any run of mypy does."""
        scripts = {"ci/check/planted.py", "ci/lib.py"}
        env = {"GIT_CONFIG_GLOBAL": devnull, "GIT_CONFIG_NOSYSTEM": "1"}
        for failing in ("", *sorted(scripts)):
            with self.subTest(failing=failing), tempfile.TemporaryDirectory() as tmp:
                root = pathlib.Path(tmp)
                shutil.copytree(ROOT / "ci", root / "ci")
                shutil.copy(ROOT / "ruff.toml", root)
                planted = '# Runs on: linux\n"""Planted."""\n'
                (root / "ci/check/planted.py").write_text(planted, encoding="utf-8")
                (root / "ci/mypy.py").write_text(MYPY, encoding="utf-8")
                ruff = root / "target/bin/ruff"
                ruff.parent.mkdir(parents=True)
                ruff.write_text("#!/bin/sh\n", encoding="utf-8")
                ruff.chmod(0o755)
                subprocess.run(
                    ["git", "init", "-q"],
                    cwd=root,
                    env={**environ, **env},
                    check=True,
                )
                run = python(
                    "ci/check.py",
                    "ruff",
                    cwd=root,
                    env={**env, "FAILING": failing},
                    check=False,
                )
                self.assertEqual(not failing, run.returncode == 0, run.stderr)
                if not failing:
                    typed = (root / "typed.txt").read_text(encoding="utf-8")
                    self.assertLessEqual(scripts, set(typed.splitlines()))

    def test_no_paths(self) -> None:
        """No paths select nothing."""
        self.assertSetEqual(set(), areas())


if __name__ == "__main__":
    unittest.main()
