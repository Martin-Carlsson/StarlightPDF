"""Checks which areas ci/areas.sh selects for changed paths."""

import pathlib
import subprocess
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
FUZZ = {
    "fuzz",
    "fuzz-files",
    "fuzz-fonts",
    "fuzz-redact",
    "fuzz-render",
    "fuzz-save",
    "fuzz-save-2",
    "fuzz-save-3",
    "fuzz-save-4",
    "fuzz-shading",
    "fuzz-structure",
}
JAVASCRIPT = {
    "javascript",
    "javascript-main-thread",
    "javascript-node",
    "javascript-worker",
}


def areas(*paths: str) -> set[str]:
    """Return the areas ci/areas.sh selects for `paths`."""
    stdin = "".join(f"{path}\n" for path in paths)
    out = subprocess.run(
        ["sh", "ci/areas.sh"],
        cwd=ROOT,
        input=stdin,
        capture_output=True,
        text=True,
        check=True,
    ).stdout
    return set(out.split())


class AreasTest(unittest.TestCase):
    """Areas selected for changed paths."""

    def accepted(self) -> set[str]:
        """Return the areas ci/check.sh accepts."""
        run = subprocess.run(
            ["sh", "ci/check.sh"], cwd=ROOT, capture_output=True, text=True, check=False
        )
        self.assertEqual(2, run.returncode)
        return set(run.stderr.strip().removeprefix("usage: sh ci/check.sh ").split("|"))

    def test_includes(self) -> None:
        """Each path selects at least its areas."""
        cases = {
            "Cargo.lock": {
                "advisories",
                "audits",
                "core",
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
            "ci/dependencies.sh": {"dependencies", "licenses"},
            "ci/workflows.sh": {"licenses", "workflows"},
            "tests/corpus/header/empty.pdf": {
                "core",
                "memory",
                "memory-pages",
                *FUZZ,
                *JAVASCRIPT,
                "python",
                "licenses",
            },
            "tests/corpus/render/dct-baseline.jpg": {
                "fuzz",
                "fuzz-files",
                "fuzz-fonts",
                "fuzz-redact",
                "fuzz-render",
                "fuzz-shading",
                "fuzz-structure",
                "licenses",
            },
            "tests/conformance/open.tsv": {"core", *JAVASCRIPT, "python", "licenses"},
            "tests/corpus/optimize/gray-fn-domain-defect.pdf": {"core", "corpus"},
            "tests/corpus/optimize/gray-mesh-bits.pdf": {"core", "corpus"},
            "tests/corpus/redact/forms-many.pdf": {"core", "corpus"},
            "tests/corpus/render/bundled-cmaps.pdf": {"core", "corpus"},
            "tests/corpus/page-count/xref-stream-index-overlap.pdf": {"core", "corpus"},
            "fuzz/fuzz_targets/page_count.rs": {*FUZZ, "licenses"},
            "bindings/python/src/lib.rs": {"python", "licenses"},
            "bindings/javascript/src/lib.rs": {*JAVASCRIPT, "licenses", "website"},
            "bindings/javascript/package.json": {*JAVASCRIPT, "licenses", "website"},
            "bindings/javascript/node.d.ts": {*JAVASCRIPT, "licenses", "website"},
            "bindings/javascript/tests/api.mts": {*JAVASCRIPT, "licenses", "website"},
            "ci/wasm-package.sh": {*JAVASCRIPT, "licenses", "shell", "website"},
            "ci/licenses.sh": {"licenses", "ruff", "shell"},
            "tests/ci/test_areas.py": {"licenses", "ruff"},
            "bindings/python/starlightpdf/__init__.pyi": {"licenses", "python", "ruff"},
        }
        for path, expected in cases.items():
            with self.subTest(path=path):
                self.assertLessEqual(expected, areas(path))

    def test_exact(self) -> None:
        """Each path selects exactly its areas."""
        cases = {
            "ci/areas.sh": {"licenses", "shell"},
            "ci/bundled_data.py": {"licenses", "ruff"},
            "tests/ci/test_notices.py": {"licenses", "python", "ruff"},
            "ci/mypy.sh": {"corpus", "licenses", "python", "shell"},
            "tests/corpus-generators/generate.py": {"corpus", "licenses", "ruff"},
            "bindings/python/requirements-dev.txt": {"corpus", "licenses", "python"},
            "core/tests/open.rs": {"core", "licenses"},
            "core/tests/conformance/inflate.rs": {
                "core",
                "fuzz",
                "fuzz-redact",
                "licenses",
            },
            "tests/memory/src/lib.rs": {"licenses", "memory", "memory-pages"},
            "supply-chain/audits.toml": {"audits", "licenses"},
            "deny.toml": {
                "advisories",
                "dependency-licenses",
                "licenses",
                "website-dependencies",
            },
            "website/src/app.css": {"licenses", "website"},
            "bindings/javascript/README.md": {"licenses"},
            "bindings/javascript/tests/api.test.mts": {*JAVASCRIPT, "licenses"},
            ".claude/skills/build/SKILL.md": {"licenses"},
            ".claude/skills/build/hook.sh": {"hook", "licenses", "shell"},
            "core/src/lib.rs": {
                "core",
                "memory",
                "memory-pages",
                *FUZZ,
                *JAVASCRIPT,
                "licenses",
                "python",
                "website",
            },
            "ci/shellcheck.sh": {"licenses", "shell", "workflows"},
            "ci/fuzz.sh": {*FUZZ, "licenses", "shell"},
            "ci/javascript-package.sh": {*JAVASCRIPT, "licenses", "shell"},
            "ci/notices.py": {*JAVASCRIPT, "licenses", "python", "ruff", "website"},
            "ci/lints.sh": {
                "core",
                "fuzz",
                "javascript",
                "licenses",
                "memory",
                "python",
                "shell",
            },
            "ci/new.sh": {
                "core",
                "memory",
                "memory-pages",
                *JAVASCRIPT,
                "licenses",
                "python",
                "shell",
            },
            "ci/check/removed.sh": {"licenses", "shell"},
        }
        for area in self.accepted():
            cases[f"ci/check/{area}.sh"] = {area, "licenses", "shell"}
        save = {"fuzz-save", "fuzz-save-2", "fuzz-save-3", "fuzz-save-4"}
        cases["ci/check/fuzz-save.sh"] = {*save, "licenses", "shell"}
        for path, expected in cases.items():
            with self.subTest(path=path):
                self.assertEqual(expected, areas(path))

    def test_all(self) -> None:
        """CI's own files select every accepted area."""
        for path in ("ci/check.sh", "ci/setup.sh", ".github/workflows/ci.yml"):
            with self.subTest(path=path):
                self.assertEqual(self.accepted(), areas(path))

    def test_every_area_reachable_and_accepted(self) -> None:
        """Tracked files select exactly the accepted areas."""
        paths = subprocess.run(
            ["git", "ls-files"], cwd=ROOT, capture_output=True, text=True, check=True
        ).stdout.split("\n")
        own = {"", "ci/check.sh", "ci/setup.sh", ".github/workflows/ci.yml"}
        others = (p for p in paths if p not in own and not p.startswith("ci/check/"))
        self.assertEqual(self.accepted(), areas(*others))

    def test_render_corpus_skips_file_fuzzing(self) -> None:
        """A render PDF selects fuzz-render, not the file targets it does not seed."""
        render = areas("tests/corpus/render/text-cff.pdf")
        corpus = {"fuzz", "fuzz-fonts", "fuzz-redact", "fuzz-render", "fuzz-shading"}
        self.assertLessEqual({*corpus, "licenses"}, render)
        files = {
            "fuzz-files",
            "fuzz-structure",
            "fuzz-save",
            "fuzz-save-2",
            "fuzz-save-3",
            "fuzz-save-4",
        }
        self.assertEqual(set(), files & render)

    def test_licenses_alone(self) -> None:
        """Prose selects only licenses."""
        self.assertEqual({"licenses"}, areas("GLOSSARY.md"))

    def test_binding_without_core(self) -> None:
        """A binding alone skips core, fuzz and the other binding."""
        every = {"core", "memory", "memory-pages", *FUZZ, *JAVASCRIPT, "python"}
        for binding, own in (("javascript", JAVASCRIPT), ("python", {"python"})):
            with self.subTest(binding=binding):
                skipped = every - own
                path = f"bindings/{binding}/src/lib.rs"
                self.assertEqual(set(), skipped & areas(path))

    def test_no_paths(self) -> None:
        """No paths select nothing."""
        self.assertEqual(set(), areas())


if __name__ == "__main__":
    unittest.main()
