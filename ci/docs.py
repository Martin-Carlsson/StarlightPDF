"""Checks the code of the documentation pages, website/src/docs.

Usage: docs.py generate LANG OUT [DECLARATIONS...]
       docs.py run OUT COMMAND...

generate reads every fence in LANG (rust, ts or python). One under "## API
reference" that starts with a declaration must appear, ignoring comments,
attributes and spacing, in a DECLARATIONS file or a file under a DECLARATIONS
directory. Every other one is an example, written to OUT as a program: after
the page's first example in LANG unless it is that one, a Rust `fn main`
program or marked `alone`. Each runs in OUT/work/NAME with the corpus files it
names. run runs each example not marked `no_run`: COMMAND and its argument, in
its work directory; it fails on a nonzero exit.

After the language, a fence's info string may hold `ignore` (not checked),
`no_run` (compiled or type checked only) and `alone`.
"""

import dataclasses
import os
import pathlib
import re
import shutil
import subprocess
import sys
from dataclasses import dataclass
from typing import cast

ROOT = pathlib.Path(__file__).resolve().parents[1]
DOCS = ROOT / "website" / "src" / "docs"
CORPUS = ROOT / "tests" / "corpus"
MARKERS = frozenset({"alone", "ignore", "no_run"})
CHECKED = ("rust", "ts", "python")
API = "## API reference"
# The first code line of a declaration.
DECLARES = {
    "rust": re.compile(r"pub |#\["),
    "ts": re.compile(r"static |function |interface |type |[a-z]\w*\("),
    "python": re.compile(r"def |class |@"),
}
COMMENT = {"rust": "//", "ts": "//", "python": "#"}
# The corpus file of each file name the examples read; input.pdf by page below.
FILES = {
    "a.pdf": "page-count/nested-tree.pdf",
    "b.pdf": "split/pages.pdf",
    "bookmarked.pdf": "split/bookmarks.pdf",
    "broken.pdf": "header/not-pdf.pdf",
    "cmaps/90ms-RKSJ-H": "render/cmap-supplied.txt",
    "damaged.pdf": "repair/xref-damaged.pdf",
    "deep-bookmarks.pdf": "bookmarks/deep.pdf",
    "encrypted.pdf": "encryption/r4-aes-128.pdf",
    "input.pdf": "page-count/nested-tree.pdf",
    "japanese.pdf": "render/predefined-cmap.pdf",
    "logo.png": "images/c6-b8.png",
    "photo.jpg": "images/baseline-rgb.jpg",
    "photos.pdf": "optimize/images-resolution.pdf",
    "signed.pdf": "save/signed.pdf",
    "with-bookmarks.pdf": "bookmarks/read.pdf",
}
INPUT = {
    "concepts/api-model.md": "bookmarks/read.pdf",
    "features/annotations.md": "redact/annotations.pdf",
    "features/bookmarks.md": "bookmarks/read.pdf",
    "features/metadata.md": "info/full.pdf",
    "features/objects.md": "blocks/ab.pdf",
    "features/redaction.md": "blocks/ab.pdf",
    "features/render.md": "blocks/ab.pdf",
    "features/save.md": "optimize/duplicates.pdf",
    "features/text.md": "blocks/ab.pdf",
    "languages/javascript.md": "bookmarks/read.pdf",
    "languages/python.md": "bookmarks/read.pdf",
    "languages/rust.md": "bookmarks/read.pdf",
}
RUST = """//! The documentation's Rust examples; `docs-examples NAME` runs one.

/// An example's outcome.
trait Outcome {
    /// The outcome as one error type.
    fn result(self) -> Result<(), Box<dyn std::error::Error>>;
}

impl Outcome for () {
    fn result(self) -> Result<(), Box<dyn std::error::Error>> {
        Ok(())
    }
}

impl<E: Into<Box<dyn std::error::Error>>> Outcome for Result<(), E> {
    fn result(self) -> Result<(), Box<dyn std::error::Error>> {
        self.map_err(Into::into)
    }
}
"""
# A workspace of its own, so its lints and lockfile stay out of the repository's.
CARGO = """[package]
name = "docs-examples"
version = "0.0.0"
edition = "2024"
publish = false

[[bin]]
name = "docs-examples"
path = "main.rs"

[dependencies]
starlightpdf = {{ path = "{core}" }}

[lints.rust]
warnings = "deny"
rust_2018_idioms = {{ level = "deny", priority = -1 }}

[workspace]
"""
TIMEOUT = 120


@dataclass(frozen=True)
class Fence:
    """A fenced block of a page."""

    page: str
    line: int
    lang: str
    markers: frozenset[str]
    code: str
    section: str
    heading: str

    @property
    def location(self) -> str:
        """Return the page and line of the opening fence."""
        return f"website/src/docs/{self.page}:{self.line}"

    @property
    def name(self) -> str:
        """Return an identifier unique to the fence."""
        return re.sub(r"\W", "_", self.page.removesuffix(".md")) + f"_{self.line}"

    def declares(self) -> bool:
        """Return whether the fence lists declarations."""
        code = [
            line
            for line in self.code.splitlines()
            if line.strip() and not line.startswith(COMMENT[self.lang])
        ]
        return (
            self.section == API
            and bool(code)
            and DECLARES[self.lang].match(code[0]) is not None
        )


def close(fence: Fence, code: list[str], errors: list[str]) -> list[Fence]:
    """Return `fence` with `code` if checked, adding to `errors` misplaced markers."""
    if fence.lang in CHECKED and fence.markers <= MARKERS:
        return [dataclasses.replace(fence, code="".join(f"{c}\n" for c in code))]
    if fence.markers:
        errors.append(f"{fence.location}: only {sorted(MARKERS)}, after {CHECKED}")
    return []


def fences(page: pathlib.Path, errors: list[str]) -> list[Fence]:
    """Return the fences of `page`, adding to `errors` any it cannot check."""
    name = page.relative_to(DOCS).as_posix()
    found: list[Fence] = []
    section = heading = ""
    opened: Fence | None = None
    code: list[str] = []
    for number, line in enumerate(page.read_text(encoding="utf-8").splitlines(), 1):
        if opened is None and re.match(r"\s*(```|~~~)", line):
            lang, *words = line[3:].split() or [""]
            opened = Fence(name, number, lang, frozenset(words), "", section, heading)
            code = []
            if not re.fullmatch(r"```\w.*", line):
                errors.append(
                    f"{opened.location}: open a fence with ``` and a language"
                )
        elif opened is None:
            if line.startswith("## "):
                section, heading = line, ""
            elif line.startswith("### "):
                heading = line[4:].strip("`")
        elif line != "```":
            code.append(line)
        else:
            found += close(opened, code, errors)
            opened = None
    if opened is not None:
        errors.append(f"{opened.location}: an unclosed fence")
    return found


def normalize(text: str, lang: str) -> str:
    """Return `text` without comments, attributes and spacing that do not matter."""
    # A private name, such as a stub's alias, reads as the public one.
    text = re.sub(r"(?<![\w$])_(?=[A-Za-z])", "", text)
    if lang == "python":
        text = re.sub(r"#.*", "", text)
        # A stub writes `...` for a mutable default.
        text = re.sub(r"=\s*(\[\]|\(\)|\{\})", "=...", text)
    else:
        text = re.sub(r"/\*.*?\*/|//[^\n]*", "", text, flags=re.DOTALL)
    if lang == "rust":
        text = re.sub(r"#!?\[[^\[\]]*(\[[^\[\]]*\][^\[\]]*)*\]", "", text)
    if lang == "ts":
        text = re.sub(r"\b(export|declare|async) ", "", text)
    text = re.sub(r"\s+", " ", text)
    text = re.sub(r" ?([^\w\s]) ?", r"\1", text)
    return re.sub(r"[,;]([)\]}>])", r"\1", text).strip()


def declarations(fence: Fence) -> list[str]:
    """Return the declarations of `fence`, each normalized."""
    if fence.lang == "python":
        # Each class line and decorated def: a stub may hold more between them.
        parts, decorated = [""], False
        for line in fence.code.splitlines():
            if re.match(r"\s*(class |def |@)", line) and not decorated:
                parts.append("")
            decorated = line.lstrip().startswith("@")
            parts[-1] += f"{line}\n"
    else:
        parts = re.split(r"\n\s*\n", fence.code)
    normal = (normalize(part, fence.lang) for part in parts)
    return [part.removesuffix(":...") for part in normal if part]


def check_declarations(
    lang: str, found: list[Fence], sources: list[str], errors: list[str]
) -> None:
    """Add to `errors` each declaration of `found` that no source holds."""
    paths = [pathlib.Path(s) for s in sources]
    files = [f for p in paths for f in (sorted(p.rglob("*.*")) if p.is_dir() else [p])]
    texts = [normalize(f.read_text(encoding="utf-8"), lang) for f in files]
    for fence in found:
        for part in declarations(fence):
            # Whole tokens: spacing stays only between two word characters.
            before = r"(?<![\w$])" if re.match(r"[\w$]", part) else ""
            after = r"(?![\w$])" if re.search(r"[\w$]$", part) else ""
            text = re.escape(part)
            # Rust's `Self` in the type the heading names.
            owner = fence.heading.partition(".")[0] if "." in fence.heading else ""
            if fence.lang == "rust" and owner:
                text = re.sub(rf"(?<![\w$]){owner}(?![\w$])", f"(?:{owner}|Self)", text)
            pattern = re.compile(before + text + after)
            if not any(pattern.search(text) for text in texts):
                errors.append(f"{fence.location}: not declared: {part}")


def program(fence: Fence) -> bool:
    """Return whether `fence` is a whole program rather than a body."""
    return (
        fence.lang == "rust"
        and re.search(r"^fn main\(", fence.code, re.MULTILINE) is not None
    )


def imports(code: str) -> tuple[list[str], str]:
    """Return the import statements of TypeScript `code` and the rest."""
    pattern = re.compile(r'^import\b[^;"]*(?:"[^"]*")?;[ \t]*\n', re.MULTILINE)
    return cast("list[str]", pattern.findall(code)), pattern.sub("", code)


def merge(statements: list[str]) -> str:
    """Return TypeScript import `statements` with each module's names imported once."""
    named: dict[tuple[str, str], list[str]] = {}
    others: list[str] = []
    for statement in statements:
        match = re.fullmatch(
            r'import (type )?\{([^}]*)\} from ("[^"]*");\s*', statement, re.DOTALL
        )
        if match is None:
            if statement not in others:
                others.append(statement)
            continue
        kind, names, module = cast("tuple[str | None, str, str]", match.groups())
        known = named.setdefault((kind or "", module), [])
        for item in names.split(","):
            if item.strip() and item.strip() not in known:
                known.append(item.strip())
    lines = [
        f"import {kind}{{ {', '.join(names)} }} from {module};\n"
        for (kind, module), names in named.items()
    ]
    return "".join(lines + others)


def source(fence: Fence, lead: Fence | None) -> str:
    """Return the program of example `fence`, continuing `lead` if any."""
    if fence.lang == "ts":
        own, body = imports(fence.code)
        if lead is None:
            return merge(own) + body + "export {};\n"
        theirs, before = imports(lead.code)
        return f"{merge(theirs + own)}{before}{{\n{body}}}\nexport {{}};\n"
    if lead is None:
        return fence.code
    if fence.lang == "rust":
        return f"{lead.code}{{\n{fence.code}}}\n"
    return f"{lead.code}\n{fence.code}"


def write(lang: str, examples: list[Fence], out: pathlib.Path) -> list[str]:
    """Write `examples` to `out`; return the run list's lines."""
    leads: dict[str, Fence] = {}
    rust = [RUST]
    arms: list[str] = []
    runs: list[str] = []
    for fence in examples:
        first = leads.setdefault(fence.page, fence)
        alone = first is fence or "alone" in fence.markers or program(first)
        lead = None if alone or program(fence) else first
        code = source(fence, lead)
        work = out / "work" / fence.name
        work.mkdir(parents=True)
        inputs = dict(FILES, **{"input.pdf": INPUT.get(fence.page, FILES["input.pdf"])})
        for named, corpus in inputs.items():
            if re.search(f"[\"']{re.escape(named)}[\"']", code):
                (work / named).parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(CORPUS / corpus, work / named)
        runs_it = "no_run" not in fence.markers and (
            lead is None or "no_run" not in lead.markers
        )
        arg = fence.name
        if lang == "rust":
            if program(fence):
                code = re.sub(
                    r"^fn main\(",
                    "pub(super) fn main(",
                    code,
                    count=1,
                    flags=re.MULTILINE,
                )
                rust.append(f"\n// {fence.location}\nmod {fence.name} {{\n{code}}}\n")
                arms.append(
                    f'        "{fence.name}" => {fence.name}::main().result(),\n'
                )
            else:
                rust.append(
                    f"\n// {fence.location}\nfn {fence.name}()"
                    f" -> Result<(), starlightpdf::PdfError> {{\n{code}Ok(())\n}}\n"
                )
                arms.append(f'        "{fence.name}" => {fence.name}().result(),\n')
        else:
            file = out / f"{fence.name}.{'mts' if lang == 'ts' else 'py'}"
            file.write_text(
                f"// {fence.location}\n{code}"
                if lang == "ts"
                else f"# {fence.location}\n{code}"
            )
            arg = str(file.resolve())
        if runs_it:
            runs.append(f"{arg}\t{fence.location}\t{work.resolve()}\n")
    if lang == "rust":
        rust.append(
            "\nfn main() -> Result<(), Box<dyn std::error::Error>> {\n"
            "    let name = std::env::args().nth(1).unwrap_or_default();\n"
            "    match name.as_str() {\n"
            + "".join(arms)
            + '        _ => Err(format!("no example {name}").into()),\n    }\n}\n'
        )
        (out / "main.rs").write_text("".join(rust))
        core = pathlib.Path(os.path.relpath(ROOT / "core", out)).as_posix()
        (out / "Cargo.toml").write_text(CARGO.format(core=core))
        # The workspace's versions.
        shutil.copyfile(ROOT / "Cargo.lock", out / "Cargo.lock")
    return runs


def generate(lang: str, out: pathlib.Path, sources: list[str]) -> None:
    """Check the declarations in `lang` and write its examples to `out`."""
    errors: list[str] = []
    found = [
        fence
        for page in sorted(DOCS.rglob("*.md"))
        for fence in fences(page, errors)
        if fence.lang == lang
    ]
    checked = [fence for fence in found if "ignore" not in fence.markers]
    listed = [fence for fence in checked if fence.declares()]
    examples = [fence for fence in checked if not fence.declares()]
    check_declarations(lang, listed, sources, errors)
    if errors:
        sys.exit("\n".join(errors))
    shutil.rmtree(out, ignore_errors=True)
    out.mkdir(parents=True)
    runs = write(lang, examples, out)
    (out / "run.txt").write_text("".join(runs))
    if lang == "ts":
        base = pathlib.Path(
            os.path.relpath(ROOT / "bindings" / "javascript", out)
        ).as_posix()
        (out / "tsconfig.json").write_text(
            f'{{"extends":"{base}/tsconfig.json","compilerOptions":{{"noEmit":true,'
            f'"isolatedDeclarations":false,"rootDir":"{base}/../.."}},'
            f'"include":["*.mts","{base}/node.d.ts"]}}\n'
        )
        (out / "package.json").write_text('{"private":true}\n')
    sys.stdout.write(
        f"{lang}: {len(listed)} declarations, {len(examples)} examples "
        f"({len(runs)} run), {len(found) - len(checked)} ignored\n"
    )


def run(out: pathlib.Path, command: list[str]) -> None:
    """Run each example of `out` with `command`, naming each that fails."""
    failed: list[str] = []
    lines = (out / "run.txt").read_text().splitlines()
    for line in lines:
        arg, location, work = line.split("\t")
        try:
            done = subprocess.run(  # noqa: S603 arguments are this script's
                [*command, arg],
                cwd=work,
                capture_output=True,
                text=True,
                timeout=TIMEOUT,
                check=False,
            )
        except subprocess.TimeoutExpired:
            failed.append(f"{location}: over {TIMEOUT} s")
            continue
        if done.returncode != 0:
            failed.append(
                f"{location}: exit {done.returncode}\n{done.stdout}{done.stderr}"
            )
    if failed:
        sys.exit("\n".join(failed))
    sys.stdout.write(f"{len(lines)} examples ran\n")


def main() -> None:
    """Generate or run, as the arguments say."""
    match sys.argv[1:]:
        case ["generate", lang, out, *sources] if lang in CHECKED:
            generate(lang, pathlib.Path(out), sources)
        case ["run", out, *command] if command:
            run(pathlib.Path(out), command)
        case _:
            sys.exit(__doc__)


if __name__ == "__main__":
    main()
