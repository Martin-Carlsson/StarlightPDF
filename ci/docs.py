"""Checks the code of the documentation pages, website/src/docs.

Usage: docs.py generate LANG OUT [--pages DIR] [DECLARATIONS...]
       docs.py run OUT COMMAND...

generate reads every fence in LANG (rust, ts or python) of the pages, or of the
Markdown files under DIR. One under "## API reference" that starts with a
declaration must equal, up to comments, attributes and spacing, one in a
DECLARATIONS file or under a DECLARATIONS directory: a method one of the type
its heading names, other items one at module level. Every other one is an
example, written to OUT as a program: after the page's first example in LANG
unless it is that one, a Rust `fn main` program or marked `alone`. Each runs in
OUT/work/NAME with the corpus files it names. run runs each example not marked
`no_run`: COMMAND and its argument, in its work directory; it fails on a
nonzero exit.

After the language, a fence's info string may hold `no_run` (compiled or type
checked only) and `alone`. A checked fence not at column 0, as in a list or a
blockquote, which this script would not read, or one that turns a check off
fails.
"""

import ast
import copy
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
MARKERS = frozenset({"alone", "no_run"})
CHECKED = ("rust", "ts", "python")
API = "## API reference"
# The first code line of a declaration.
DECLARES = {
    "rust": re.compile(r"pub |#\["),
    "ts": re.compile(
        r"(?:private |protected )?(?:static |function |interface |type |[a-z]\w*\()"
    ),
    "python": re.compile(r"def |class |@"),
}
# What turns a lint, type or format check off for code.
SUPPRESSES = re.compile(
    r"#!?\[(?:cfg_attr\([^\]]*)?\b(?:allow|expect|warn|rustfmt::skip)\b"
    r"|\bnoqa\b|\btype:\s*ignore|#\s*(?:mypy|pyright):|#\s*isort:\s*(?:skip|off)"
    r"|\bfmt:\s*(?:off|skip)|\bno_type_check\b|@ts-(?:expect-error|ignore|nocheck)"
    r"|\b(?:eslint-disable|tslint:disable|prettier-ignore|biome-ignore|deno-lint-ignore)"
)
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
    "font.ttf": "fonts/world.ttf",
    "input.pdf": "page-count/nested-tree.pdf",
    "japanese.pdf": "render/predefined-cmap.pdf",
    "logo.png": "images/c6-b8.png",
    "photo.jpg": "images/baseline-rgb.jpg",
    "photos.pdf": "optimize/images-resolution.pdf",
    "scan.tif": "images/frames.tif",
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
{mods}
use core::error::Error;
use std::env;

/// Each example's name and run, a table so `main` stays short however many there are.
const EXAMPLES: &[(&str, Example)] = &[
{arms}];

/// Runs an example.
type Example = fn() -> Result<(), Box<dyn Error>>;

/// An example's outcome.
trait Outcome {{
    /// The outcome as one error type.
    ///
    /// # Errors
    ///
    /// The example's.
    fn result(self) -> Result<(), Box<dyn Error>>;
}}

impl Outcome for () {{
    fn result(self) -> Result<(), Box<dyn Error>> {{
        Ok(())
    }}
}}

impl<E: Into<Box<dyn Error>>> Outcome for Result<(), E> {{
    fn result(self) -> Result<(), Box<dyn Error>> {{
        self.map_err(Into::into)
    }}
}}

/// Runs the example the first argument names.
///
/// # Errors
///
/// The example's, or one when no example has that name.
fn main() -> Result<(), Box<dyn Error>> {{
    let name = env::args().nth(1).unwrap_or_default();
    match EXAMPLES.iter().find(|&&(known, _)| known == name) {{
        Some(&(_, run)) => run(),
        None => Err(format!("no example {{name}}").into()),
    }}
}}
"""
# A workspace of its own with the repository's package fields and lints, so its
# lockfile stays out of the repository's.
CARGO = """[package]
name = "docs-examples"
version.workspace = true
edition.workspace = true
rust-version.workspace = true
license.workspace = true
description.workspace = true
repository.workspace = true
homepage.workspace = true
keywords.workspace = true
categories.workspace = true
publish = false

[[bin]]
name = "docs-examples"
path = "main.rs"

[dependencies]
starlightpdf = {{ path = "{core}" }}

[lints]
workspace = true

[workspace]
"""
# Said of each generated function that returns a result.
ERRORS = "///\n/// # Errors\n///\n/// Any of the example's calls.\n"
RUST_USE = re.compile(r"^use [^;]*;[ \t]*\n?", re.MULTILINE)
RUST_EXTERN = re.compile(r"^extern crate \w+;[ \t]*\n?", re.MULTILINE)
PYTHON_IMPORT = re.compile(
    r"^(?:import [^\n]*|from \S+ import (?:\([^)]*\)|[^\n]*))\n?", re.MULTILINE
)
TIMEOUT = 120
# ruff's line length.
WIDTH = 88


@dataclass(frozen=True)
class Fence:
    """A fenced block of a page."""

    root: str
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
        return f"{self.root}/{self.page}:{self.line}"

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
        if any(SUPPRESSES.search(line) for line in code):
            errors.append(f"{fence.location}: suppresses a check")
        return [dataclasses.replace(fence, code="".join(f"{c}\n" for c in code))]
    if fence.markers:
        errors.append(f"{fence.location}: only {sorted(MARKERS)}, after {CHECKED}")
    return []


def fences(page: pathlib.Path, pages: pathlib.Path, errors: list[str]) -> list[Fence]:
    """Return the fences of `page`, adding to `errors` any it cannot check."""
    name = page.relative_to(pages).as_posix()
    root = os.path.relpath(pages, ROOT) if pages.is_relative_to(ROOT) else str(pages)
    found: list[Fence] = []
    section = heading = ""
    opened: Fence | None = None
    code: list[str] = []
    for number, line in enumerate(page.read_text(encoding="utf-8").splitlines(), 1):
        # Behind indentation, a list marker or a blockquote, which this does not read.
        nested = re.match(r"(?:[ \t>*+-]|\d+[.)])+(?:```|~~~)\s*(\w*)", line)
        if opened is None and nested and nested.group(1) in CHECKED:
            errors.append(
                f"{root}/{name}:{number}: a {nested.group(1)} fence not at column 0"
            )
        if opened is None and re.match(r"```|~~~", line):
            lang, *words = line[3:].split() or [""]
            opened = Fence(
                root, name, number, lang, frozenset(words), "", section, heading
            )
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


# A declaration: the type that owns it, None at module level, and its text.
Declared = tuple[str | None, str]
# Rust comments, strings and characters, which may hold brackets.
RUST_SKIPPED = re.compile(
    r"""r(#*)".*?"\1|b?"(?:\\.|[^"\\])*"|b?'(?:\\.|[^'\\])'|//[^\n]*|/\*.*?\*/""",
    re.DOTALL,
)
RUST_ATTRIBUTE = re.compile(r"#!?\[[^\[\]]*(?:\[[^\[\]]*\][^\[\]]*)*\]")
# Attributes and the space around them.
RUST_ATTRIBUTES = re.compile(rf"(?:\s*{RUST_ATTRIBUTE.pattern})*\s*")
RUST_FN = re.compile(r"pub (?:const )?(?:unsafe )?fn\b")
TS_COMMENT = re.compile(r"/\*.*?\*/|//[^\n]*", re.DOTALL)
TS_BLOCK = re.compile(
    r"(?:export )?(?:declare )?(?:abstract )?(?:class|interface|enum)\b"
)


def normalize(text: str) -> str:
    """Return `text` with spacing only between two word characters."""
    text = re.sub(r"\s+", " ", text)
    text = re.sub(r" ?([^\w\s]) ?", r"\1", text)
    return re.sub(r"[,;]([)\]}>])", r"\1", text).strip()


def closing(text: str, start: int) -> int:
    """Return the index of the bracket that closes the one at `start`."""
    depth = 0
    for index in range(start, len(text)):
        if text[index] in "([{":
            depth += 1
        elif text[index] in ")]}":
            depth -= 1
            if depth == 0:
                return index
    return len(text)


def owner(fence: Fence) -> str | None:
    """Return the type the fence's heading names, if any."""
    name = fence.heading.partition(".")[0]
    return name if name[:1].isupper() else None


def rust_blank(match: re.Match[str]) -> str:
    """Return a comment as a space, a string or character as an empty string."""
    return " " if match.group().startswith("/") else '""'


def rust_item_end(text: str, start: int) -> int:
    """Return the index after the item at `start`: its `;` or its closing brace."""
    depth = 0
    for index in range(start, len(text)):
        depth += (text[index] in "([") - (text[index] in ")]")
        if depth == 0 and text[index] == ";":
            return index + 1
        if depth == 0 and text[index] == "{":
            return closing(text, index) + 1
    return len(text)


def rust_declared(text: str, *, public: bool) -> set[Declared]:
    """Return the public items of Rust `text` and the methods of its inherent impls.

    Module-level items count only in a `public` module, methods in any.
    """
    text = RUST_SKIPPED.sub(rust_blank, text)
    # Test code, whatever its kind and further attributes.
    while test := re.search(r"#\[cfg\(test\)\]", text):
        after = RUST_ATTRIBUTES.match(text, test.end())
        end = rust_item_end(text, after.end() if after else test.end())
        text = text[: test.start()] + text[end:]
    text = RUST_ATTRIBUTE.sub("", text)
    found: set[Declared] = set()
    # Each open block's owner, if an impl's, and whether its items are public.
    blocks: list[tuple[str | None, bool]] = []
    start = index = depth = 0
    while index < len(text):
        depth += (text[index] in "([") - (text[index] in ")]")
        if text[index] not in "{;}" or (depth and text[index] == ";"):
            index += 1
            continue
        if text[index] == "}":
            blocks = blocks[:-1]
            start = index = index + 1
            continue
        header, end = text[start:index].strip(), index
        within, open_ = blocks[-1] if blocks else (None, public)
        if text[index] == "{":
            impl = re.fullmatch(r"impl(?:<.*?>)?\s+(\w+)(?:<.*>)?", header, re.DOTALL)
            module = re.fullmatch(r"(?:pub(?:\([^)]*\))? )?mod \w+", header)
            if impl or module:
                owner = cast("str", impl.group(1)) if impl else within
                # A module's items are public only under `pub` alone.
                shown = impl is not None or header.startswith("pub mod ")
                blocks.append((owner, open_ and shown))
                start = index = index + 1
                continue
            end = closing(text, index)
        if RUST_FN.match(header) and (within is not None or open_):
            signature = header
            if within is not None:
                signature = re.sub(r"\bSelf\b", within, signature)
            found.add((within, normalize(signature)))
        elif (
            within is None
            and open_
            and re.match(r"pub (?:struct|enum|trait|type) ", header)
        ):
            found.add((None, normalize(text[start : end + 1]).removesuffix(";")))
        # Any other item's body declares nothing.
        start = index = end + 1
    return found


def rust_listed(fence: Fence) -> list[Declared]:
    """Return the declarations a Rust fence lists."""
    code = re.sub(r"^[ \t]*//[^\n]*\n", "", fence.code, flags=re.MULTILINE)
    code = RUST_ATTRIBUTE.sub("", re.sub(r"//[^\n]*", "", code))
    parts = (normalize(part).removesuffix(";") for part in re.split(r"\n\s*\n", code))
    return [(owner(fence) if RUST_FN.match(p) else None, p) for p in parts if p]


def ts_statements(text: str) -> list[str]:
    """Return the statements of TypeScript `text`, at its top level."""
    found, depth, start = [], 0, 0
    for index, char in enumerate(text):
        depth += (char in "([{") - (char in ")]}")
        block = char == "}" and TS_BLOCK.match(text[start:index].strip())
        if depth == 0 and (char == ";" or block):
            found.append(text[start : index + 1].strip())
            start = index + 1
    return [statement for statement in found if statement]


def ts_declared(text: str) -> set[Declared]:
    """Return the declarations of TypeScript `text` and the members of its classes."""
    found: set[Declared] = set()
    for statement in ts_statements(TS_COMMENT.sub("", text)):
        if not statement.startswith("export "):
            continue
        bare = re.sub(r"^export (?:declare )?", "", statement)
        known = re.match(r"(?:abstract )?class (\w+)[^{]*\{", bare)
        if known is None:
            found.add((None, normalize(bare).removesuffix(";")))
            continue
        name = cast("str", known.group(1))
        members = ts_statements(bare[known.end() : -1])
        found |= {
            (name, normalize(member).removesuffix(";"))
            for member in members
            if not member.startswith(("private ", "protected "))
        }
    return found


def ts_listed(fence: Fence) -> list[Declared]:
    """Return the declarations a TypeScript fence lists."""
    parts = re.split(r"\n\s*\n", TS_COMMENT.sub("", fence.code))
    normal = (normalize(part).removesuffix(";") for part in parts)
    top = re.compile(r"(?:class|enum|function|interface|type) ")
    return [(None if top.match(p) else owner(fence), p) for p in normal if p]


def python_signature(node: ast.stmt, aliases: set[str]) -> str:
    """Return the text of a stub statement, a def without its body."""
    node = copy.deepcopy(node)
    for name in ast.walk(node):
        if isinstance(name, ast.Name) and name.id in aliases:
            name.id = name.id.removeprefix("_")
    if not isinstance(node, ast.FunctionDef):
        return ast.unparse(node)
    node.body = [ast.Expr(ast.Constant(...))]
    # A stub writes `...` for a mutable default.
    empty = (ast.List, ast.Tuple, ast.Dict)
    node.args.defaults = [
        ast.Constant(...) if isinstance(d, empty) and not ast.unparse(d)[1:-1] else d
        for d in node.args.defaults
    ]
    node.args.kw_defaults = [
        ast.Constant(...) if isinstance(d, empty) and not ast.unparse(d)[1:-1] else d
        for d in node.args.kw_defaults
    ]
    return ast.unparse(node)


def python_module(module: ast.Module, within: str | None) -> list[Declared]:
    """Return the declarations of `module`, its defs as `within`'s."""
    aliases = {
        s.target.id
        for s in module.body
        if isinstance(s, ast.AnnAssign)
        and isinstance(s.target, ast.Name)
        and s.target.id.startswith("_")
        and ast.unparse(s.annotation) == "TypeAlias"
    }
    found: list[Declared] = []
    for statement in module.body:
        if not isinstance(statement, ast.ClassDef):
            found.append((within, python_signature(statement, aliases)))
            continue
        bare = copy.deepcopy(statement)
        bare.body = [ast.Expr(ast.Constant(...))]
        found.append((None, ast.unparse(bare)))
        found += [
            (statement.name, python_signature(s, aliases))
            for s in statement.body
            if not (isinstance(s, ast.Expr) and ast.unparse(s) == "...")
        ]
    return found


def python_listed(fence: Fence) -> list[Declared]:
    """Return the declarations a Python fence lists, each def given a body."""
    lines, depth, opened = [], 0, False
    code = re.sub(r"[ \t]+#[^\n'\"]*$", "", fence.code, flags=re.MULTILINE)
    for line in code.splitlines():
        opened = opened or re.match(r"\s*def ", line) is not None
        depth += sum(line.count(c) for c in "([") - sum(line.count(c) for c in ")]")
        ends = opened and depth == 0
        opened = opened and not ends
        bodiless = ends and not re.search(r":(\s*\.\.\.)?\s*$", line)
        lines.append(f"{line}: ..." if bodiless else line)
    # A class line with no members listed after it.
    for index, line in enumerate(lines):
        after = next((n for n in lines[index + 1 :] if n.strip()), "")
        indent = len(line) - len(line.lstrip())
        alone = len(after) - len(after.lstrip()) <= indent
        if re.match(r"\s*class ", line) and alone:
            lines[index] = line.rstrip().rstrip(":") + ": ..."
    return python_module(ast.parse("\n".join(lines)), owner(fence))


def declared(lang: str, text: str, *, public: bool) -> set[Declared]:
    """Return the declarations of a source file in `lang`, in a `public` module."""
    if lang == "rust":
        return rust_declared(text, public=public)
    if lang == "ts":
        return ts_declared(text)
    return set(python_module(ast.parse(text), None))


def check_declarations(
    lang: str, found: list[Fence], sources: list[str], errors: list[str]
) -> None:
    """Add to `errors` each declaration of `found` that no source holds as listed."""
    paths = [pathlib.Path(s) for s in sources]
    files = [f for p in paths for f in (sorted(p.rglob("*.*")) if p.is_dir() else [p])]
    texts = {f: f.read_text(encoding="utf-8") for f in files}
    # Rust test modules in files of their own, and private ones.
    tests = re.compile(rf"#\[cfg\(test\)\]{RUST_ATTRIBUTES.pattern}mod (\w+);")
    private = re.compile(r"^[ \t]*(?:pub\([^)]*\)[ \t]+)?mod (\w+);", re.MULTILINE)
    hidden: list[pathlib.Path] = []
    for file, text in list(texts.items()):
        folder = file.parent / (
            "" if file.stem in {"lib", "main", "mod"} else file.stem
        )
        for name in findall(tests, text) if lang == "rust" else []:
            for test in (folder / f"{name}.rs", folder / name / "mod.rs"):
                texts.pop(test, None)
        if lang == "rust":
            hidden += [folder / name for name in findall(private, text)]
    known = set[Declared]().union(
        *(
            declared(
                lang,
                text,
                public=not any(
                    file == h.with_suffix(".rs") or file.is_relative_to(h)
                    for h in hidden
                ),
            )
            for file, text in texts.items()
        )
    )
    if lang == "rust":
        # Methods of public types only.
        types = {
            cast("str", match.group(1))
            for within, text in known
            if within is None
            and (match := re.match(r"pub (?:struct|enum|trait|type) (\w+)", text))
        }
        known = {(within, text) for within, text in known if within in {None, *types}}
    listed = {"rust": rust_listed, "ts": ts_listed, "python": python_listed}[lang]
    for fence in found:
        try:
            parts = listed(fence)
        except SyntaxError as error:
            errors.append(f"{fence.location}: not Python: {error.msg}")
            continue
        for within, text in parts:
            if (within, text) not in known:
                errors.append(f"{fence.location}: {within or 'module'} lacks: {text}")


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


def rust_uses(statements: list[str]) -> str:
    """Return Rust `use` statements with each path imported once."""
    paths: dict[str, list[str]] = {}
    for statement in statements:
        path = re.sub(r"\s+", " ", statement).strip().removeprefix("use ")
        prefix, _, items = path.removesuffix(";").partition("::{")
        if not items:
            prefix, _, last = path.removesuffix(";").rpartition("::")
            items = last + "}"
        known = paths.setdefault(prefix, [])
        for item in items.removesuffix("}").split(","):
            if item.strip() and item.strip() not in known:
                known.append(item.strip())
    lines: list[str] = []
    for prefix, named in sorted(paths.items()):
        # `self` first, as rustfmt orders.
        ordered = ["self"] * ("self" in named) + sorted(set(named) - {"self"})
        joined = ordered[0] if len(ordered) == 1 else "{" + ", ".join(ordered) + "}"
        lines.append(f"use {prefix}::{joined};\n")
    return "".join(lines)


def findall(pattern: re.Pattern[str], text: str) -> list[str]:
    """Return the whole matches of `pattern`, which has no groups, in `text`."""
    return cast("list[str]", pattern.findall(text))


def bound(code: str) -> set[str]:
    """Return the names Rust `code` binds with `let` at the start of a line."""
    pattern = re.compile(r"^\s*let (?:mut )?(\w+)", re.MULTILINE)
    return set(findall(pattern, code))


def python_imports(statements: list[str]) -> str:
    """Return Python import `statements` merged and sorted as isort sorts them."""
    plain: set[str] = set()
    named: dict[str, set[str]] = {}
    for statement in statements:
        text = re.sub(r"[()\s]+", " ", statement).strip().rstrip(",")
        if text.startswith("import "):
            plain |= {name.strip() for name in text[len("import ") :].split(",")}
            continue
        module, _, names = text.removeprefix("from ").partition(" import ")
        known = named.setdefault(module, set())
        known |= {name.strip() for name in names.split(",") if name.strip()}

    def kind(name: str) -> tuple[int, str]:
        """Order constants, then classes, then the rest."""
        bare = name.partition(" ")[0]
        rank = 0 if bare.isupper() and len(bare) > 1 else 1 if bare[:1].isupper() else 2
        return (rank, bare.lower())

    sections: list[str] = []
    for stdlib in (True, False):

        def ours(module: str, *, stdlib: bool = stdlib) -> bool:
            """Return whether `module` belongs in this section."""
            top = module.partition(".")[0]
            return (top in sys.stdlib_module_names) == stdlib

        lines = [f"import {m}\n" for m in sorted(plain, key=str.lower) if ours(m)]
        for module in sorted((m for m in named if ours(m)), key=str.lower):
            names = ", ".join(sorted(named[module], key=kind))
            line = f"from {module} import {names}\n"
            if len(line) > WIDTH + 1:
                items = "".join(f"    {n},\n" for n in sorted(named[module], key=kind))
                line = f"from {module} import (\n{items})\n"
            lines.append(line)
        if lines:
            sections.append("".join(lines))
    return "\n".join(sections)


def source(fence: Fence, lead: Fence | None) -> str:
    """Return the program of example `fence`, continuing `lead` if any."""
    if fence.lang == "ts":
        own, body = imports(fence.code)
        if lead is None:
            return merge(own) + body + "export {};\n"
        theirs, before = imports(lead.code)
        return f"{merge(theirs + own)}{before}{{\n{body}}}\nexport {{}};\n"
    codes = [lead.code, fence.code] if lead is not None else [fence.code]
    if fence.lang == "python":
        found = [s for code in codes for s in findall(PYTHON_IMPORT, code)]
        rest = "\n".join(PYTHON_IMPORT.sub("", code).strip("\n") for code in codes)
        # As many blank lines after the imports as isort leaves.
        gap = "\n\n" if re.match(r"(?:async def|def|class|@)\b", rest) else "\n"
        doc = f'"""The example at {fence.location}."""\n\n'
        return (
            f"{doc}{python_imports(found)}{gap}{rest}\n" if found else f"{doc}{rest}\n"
        )
    uses = [s for code in codes for s in findall(RUST_USE, code)]
    crates = {s.strip() + "\n" for code in codes for s in findall(RUST_EXTERN, code)}
    bare = [RUST_EXTERN.sub("", RUST_USE.sub("", code)) for code in codes]
    parts = [code.strip("\n") + "\n" for code in bare]
    item = r"^(?:pub |#\[)?(?:const|enum|fn|impl|static|struct|trait|type)\b"
    if lead is not None and re.search(item, parts[-1], re.MULTILINE):
        # A block of its own, so its items come before its statements.
        parts[-1] = "{\n" + parts[-1] + "}\n"
    rest = "".join(parts)
    head = f"//! The example at {fence.location}.\n\n"
    if crates:
        head += "".join(sorted(crates)) + "\n"
    if program(fence):
        doc = "/// Runs the example.\n"
        signature = re.search(r"^fn main\([^)]*\)([^{]*)\{", rest, re.MULTILINE)
        if signature is not None and "->" in signature.group(1):
            doc += ERRORS
        rest = re.sub(
            r"^fn main\(", f"{doc}pub(super) fn main(", rest, flags=re.MULTILINE
        )
        return f"{head}{rust_uses(uses)}\n{rest}"
    body = "".join(f"    {line}\n" if line else "\n" for line in rest.splitlines())
    if "?" not in rest:
        run = f"/// Runs the example.\npub(super) fn main() {{\n{body}}}\n"
    else:
        uses.append("use core::error::Error;")
        run = (
            f"/// Runs the example.\n{ERRORS}"
            f"pub(super) fn main() -> Result<(), Box<dyn Error>> {{\n{body}"
            "    Ok(())\n}\n"
        )
    return f"{head}{rust_uses(uses)}\n{run}"


def fenced(fence: Fence) -> str:
    """Return the code of `fence` as a file its language's formatter reads."""
    if fence.lang != "rust" or program(fence):
        return fence.code
    body = "".join(
        f"    {line}\n" if line else "\n" for line in fence.code.splitlines()
    )
    return f"fn example() {{\n{body}}}\n"


def lead_of(fence: Fence, first: Fence) -> Fence | None:
    """Return the example `fence` continues, if any."""
    if first is fence or "alone" in fence.markers or program(first):
        return None
    # Rust lints shadowing a name.
    if program(fence) or (
        fence.lang == "rust" and bound(first.code) & bound(fence.code)
    ):
        return None
    return first


def write(lang: str, examples: list[Fence], out: pathlib.Path) -> list[str]:
    """Write `examples` to `out` and each fence to `out`/fences; return the runs."""
    leads: dict[str, Fence] = {}
    mods: list[str] = []
    arms: list[str] = []
    runs: list[str] = []
    suffix = {"rust": "rs", "ts": "mts", "python": "py"}[lang]
    (out / "fences").mkdir()
    for fence in examples:
        lead = lead_of(fence, leads.setdefault(fence.page, fence))
        code = source(fence, lead)
        (out / "fences" / f"{fence.name}.{suffix}").write_text(fenced(fence))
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
        file = out / f"{fence.name}.{suffix}"
        arg = fence.name if lang == "rust" else str(file.resolve())
        if lang == "rust":
            mods.append(fence.name)
            arms.append(f'    ("{fence.name}", || {fence.name}::main().result()),\n')
        file.write_text(f"// {fence.location}\n{code}" if lang == "ts" else code)
        if runs_it:
            runs.append(f"{arg}\t{fence.location}\t{work.resolve()}\n")
    if lang == "rust":
        declared = "".join(f"mod {name};\n" for name in sorted(mods))
        main = RUST.format(mods=f"\n{declared}" if mods else "", arms="".join(arms))
        (out / "main.rs").write_text(main)
        core = pathlib.Path(os.path.relpath(ROOT / "core", out)).as_posix()
        manifest = (ROOT / "Cargo.toml").read_text()
        tables = cast("list[str]", re.split(r"^(?=\[)", manifest, flags=re.MULTILINE))
        shared = [
            table
            for table in tables
            if table.startswith(("[workspace.package]", "[workspace.lints."))
        ]
        manifest = CARGO.format(core=core) + "\n" + "".join(shared)
        (out / "Cargo.toml").write_text(manifest)
        # The workspace's versions and clippy settings.
        shutil.copyfile(ROOT / "Cargo.lock", out / "Cargo.lock")
        shutil.copyfile(ROOT / "clippy.toml", out / "clippy.toml")
    return runs


def generate(
    lang: str, out: pathlib.Path, sources: list[str], pages: pathlib.Path
) -> None:
    """Check the declarations in `lang` and write its examples to `out`."""
    errors: list[str] = []
    found = [
        fence
        for page in sorted(pages.rglob("*.md"))
        for fence in fences(page, pages, errors)
        if fence.lang == lang
    ]
    listed = [fence for fence in found if fence.declares()]
    examples = [fence for fence in found if not fence.declares()]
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
        f"({len(runs)} run)\n"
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
        case ["generate", lang, out, "--pages", pages, *sources] if lang in CHECKED:
            generate(lang, pathlib.Path(out), sources, pathlib.Path(pages).resolve())
        case ["generate", lang, out, *sources] if lang in CHECKED:
            generate(lang, pathlib.Path(out), sources, DOCS)
        case ["run", out, *command] if command:
            run(pathlib.Path(out), command)
        case _:
            sys.exit(__doc__)


if __name__ == "__main__":
    main()
