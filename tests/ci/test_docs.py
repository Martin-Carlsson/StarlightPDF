"""Runs `ci/docs.py generate` on small pages and declaration files of its own."""

import pathlib
import subprocess
import sys
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
# Each language's declaration file name, page fence and a listing with its source.
FILES = {"rust": "lib.rs", "ts": "index.d.ts", "python": "stub.pyi"}
METHOD = (
    "impl Document {\n    pub fn count(&self) -> Result<u32, E> {\n"
    '        let _ = "{";\n        Ok(0)\n    }\n}\n'
)
EXACT = {
    "rust": (
        "Document.count",
        "pub fn count(&self) -> Result<u32, E>",
        f"pub struct Document;\n{METHOD}",
    ),
    "ts": (
        "Document.count",
        "count(): Promise<number>",
        "export declare class Document {\n    count(): Promise<number>;\n}\n",
    ),
    "python": (
        "Document.count",
        "def count(self) -> int",
        "class Document:\n    def count(self) -> int: ...\n",
    ),
}


def check(
    lang: str,
    heading: str,
    listing: str,
    source: str | dict[str, str],
    quote: str = "",
) -> tuple[int, str]:
    """Return the status and errors of checking `listing` under `heading`.

    `source` is the declaration file, or the files of a source directory; `quote`
    starts each line of the fence.
    """
    with tempfile.TemporaryDirectory() as tmp:
        pages = pathlib.Path(tmp) / "pages"
        pages.mkdir()
        page = f"# Page\n\nText.\n\n## API reference\n\n### `{heading}`\n\n"
        fence = f"```{lang}\n{listing}\n```\n"
        quoted = "".join(f"{quote}{line}\n" for line in fence.splitlines())
        (pages / "page.md").write_text(page + quoted)
        files = source if isinstance(source, dict) else {FILES[lang]: source}
        declared = pathlib.Path(tmp) / "src"
        for name, text in files.items():
            (declared / name).parent.mkdir(parents=True, exist_ok=True)
            (declared / name).write_text(text)
        out = pathlib.Path(tmp) / "out"
        command = [sys.executable, "ci/docs.py", "generate", lang, str(out)]
        done = subprocess.run(  # noqa: S603 arguments are this test's
            [*command, "--pages", str(pages), str(declared)],
            cwd=ROOT,
            capture_output=True,
            text=True,
            check=False,
        )
        return done.returncode, done.stderr


class DocsTest(unittest.TestCase):
    """Declarations the pages list."""

    def fails(
        self,
        lang: str,
        heading: str,
        listing: str,
        source: str | dict[str, str],
        quote: str = "",
    ) -> None:
        """Assert that the check fails, naming the fence rather than crashing."""
        status, errors = check(lang, heading, listing, source, quote)
        self.assertEqual(1, status)
        self.assertRegex(errors, r"\A\S*pages/page\.md:9: ")

    def test_exact(self) -> None:
        """A listing the source declares, as its owner's, passes."""
        for lang, case in EXACT.items():
            with self.subTest(lang=lang):
                self.assertEqual((0, ""), check(lang, *case))
        array = METHOD.replace(
            "count(&self) -> Result<u32, E>", "quad(&self) -> [f64; 2]"
        )
        array = f"pub struct Document;\n{array}"
        listing = "pub fn quad(&self) -> [f64; 2]"
        self.assertEqual((0, ""), check("rust", "Document.quad", listing, array))

    def test_prefix(self) -> None:
        """A listing that is only the start of the declaration fails."""
        bound = METHOD.replace("count(&self)", "count<T>(&self)").replace(
            "E> {", "E> where T: Copy {"
        )
        bound = f"pub struct Document;\n{bound}"
        cases = {
            "rust": ("pub fn count(&self)", EXACT["rust"][2]),
            "rust where": ("pub fn count<T>(&self) -> Result<u32, E>", bound),
            "ts": (
                "count(): Promise<number>",
                (
                    "export declare class Document {\n"
                    "    count(): Promise<number> | undefined;\n}\n"
                ),
            ),
            "python": (
                "def count(self) -> int",
                "class Document:\n    def count(self) -> int | None: ...\n",
            ),
            "python class": ("class Document", "@final\nclass Document: ...\n"),
        }
        for case, (listing, source) in cases.items():
            with self.subTest(case=case):
                lang = case.partition(" ")[0]
                self.fails(lang, "Document.count", listing, source)

    def test_owner(self) -> None:
        """A listing another type, or only test or private code, declares fails."""
        cases = {
            "rust": EXACT["rust"][2].replace("Document", "Page"),
            "ts": EXACT["ts"][2].replace("class Document", "class Page"),
            "python": EXACT["python"][2].replace("class Document", "class Page"),
        }
        for lang, source in cases.items():
            with self.subTest(lang=lang):
                _, listing, _ = EXACT[lang]
                self.fails(lang, "Document.count", listing, source)
        _, listing, method = EXACT["rust"]
        hidden = {
            "test module": "#[cfg(test)]\n#[expect(x)]\nmod tests {\n",
            "test impl": "#[cfg(test)]\n",
        }
        for case, before in hidden.items():
            with self.subTest(case=case):
                after = "}\n" if "{" in before else ""
                self.fails("rust", "Document.count", listing, before + method + after)
        test = {"lib.rs": "#[cfg(test)]\nmod tests;\n", "tests.rs": method}
        self.fails("rust", "Document.count", listing, test)
        function = "pub fn count() -> u32 { 0 }\n"
        inner = {"lib.rs": "mod inner;\n", "inner.rs": function}
        self.fails("rust", "count", "pub fn count() -> u32", inner)
        inline = f"mod inner {{\n{function}}}\n"
        self.fails("rust", "count", "pub fn count() -> u32", inline)
        # A public type's method is public in a private module too, a private's not.
        inner = {"lib.rs": "pub struct Document;\nmod inner;\n", "inner.rs": METHOD}
        self.assertEqual((0, ""), check("rust", "Document.count", listing, inner))
        self.fails("rust", "Document.count", listing, f"struct Document;\n{METHOD}")
        function = "declare function count(): number;\n"
        self.fails("ts", "count", "function count(): number", function)

    def test_private(self) -> None:
        """A listing of a public name fails against a private one."""
        for lang in ("ts", "python"):
            with self.subTest(lang=lang):
                heading, listing, source = EXACT[lang]
                self.fails(lang, heading, listing, source.replace("count(", "_count("))
        self.fails("python", "Document", "class Document", "class _Document: ...\n")
        heading, listing, source = EXACT["ts"]
        hidden = source.replace("    count(", "    private count(")
        self.fails("ts", heading, f"private {listing}", hidden)

    def test_suppression(self) -> None:
        """A fence that turns a check off fails, as rule 2 forbids it."""
        cases = {
            "rust": ["#[expect(dead_code)]", "#[cfg_attr(test, allow(dead_code))]"],
            "python": [
                "# noqa: ANN001 even with a reason",
                "# mypy: disable-error-code=misc",
                "# isort: skip",
            ],
            "ts": ["// @ts-expect-error", "// prettier-ignore"],
        }
        for lang, comments in cases.items():
            heading, listing, source = EXACT[lang]
            for comment in comments:
                with self.subTest(comment=comment):
                    self.fails(lang, heading, f"{comment}\n{listing}", source)

    def test_nested(self) -> None:
        """A fence in a list or blockquote, which the check would not read, fails."""
        for quote in ("> ", "- ", "  ", "- > ", "> - ", "1. "):
            for lang, case in EXACT.items():
                with self.subTest(quote=quote, lang=lang):
                    self.fails(lang, *case, quote=quote)

    def test_not_python(self) -> None:
        """A Python listing that does not parse fails, naming its fence."""
        self.fails("python", "Document.count", "def count(self) ->", EXACT["python"][2])


if __name__ == "__main__":
    unittest.main()
