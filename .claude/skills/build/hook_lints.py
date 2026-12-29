"""The lints of changed files, as their areas run them."""

import ast
import re
from pathlib import Path

from hook_run import output
from hook_state import lines, read, split, unique

RUFF = "target/bin/ruff"
CONFIG = "--no-cache --config ruff.toml"
# The files an area type-checks as one group, and mypy's arguments there.
MYPY = {
    r"^(ci/[^/]*\.py|tests/ci/.*\.pyi?)$": "ci/*.py tests/ci",
    r"^ci/check/[^/]*\.py$": "ci/check/*.py",
    r"^tests/corpus-generators/.*\.pyi?$": "tests/corpus-generators",
    r"^bindings/python/(tests/.*\.pyi?|starlightpdf/__init__\.pyi"
    r"|build_backend\.py)$": (
        "--warn-incomplete-stub bindings/python/tests "
        "bindings/python/starlightpdf/__init__.pyi bindings/python/build_backend.py"
    ),
}


def lints(files: list[str], *, formatters: bool) -> list[str]:
    """Return the lints of FILES.

    With FORMATTERS also the formatters.
    """
    python = matching(r"\.pyi?$", files)
    found = [f"{RUFF} check {CONFIG} {python}"] if python else []
    if python and formatters:
        found.append(f"{RUFF} format {CONFIG} --check {python}")
    pretty = matching(r"^(bindings/javascript|\.claude/mods)/", files)
    if formatters and pretty:
        npx = "npx --offline -y prettier@3.10.3 --check --ignore-unknown"
        found.append(f"{npx} {pretty}")
    found += [
        f"python3 ci/mypy.py - {paths}"
        for group, paths in MYPY.items()
        if matching(group, files)
    ]
    if matching(r"^\.claude/.*\.pyi?$", files):
        found.append(f"python3 ci/mypy.py - {hooks()}")
    return found + rust(files, formatters=formatters)


def matching(pattern: str, files: list[str]) -> str:
    """Return the FILES PATTERN matches, quoted for sh."""
    return quoted([file for file in files if re.search(pattern, file)])


def quoted(files: list[str]) -> str:
    """FILES quoted for sh."""
    return " ".join("'" + file.replace("'", "'\\''") + "'" for file in files)


def hooks() -> str:
    """Return the Python files under .claude/, quoted for sh."""
    listed = output(
        *("git", "ls-files", "-co", "--exclude-standard"),
        *(".claude/*.py", ".claude/*.pyi"),
    )
    return quoted([file for file in split(listed) if Path(file).is_file()])


def rust(files: list[str], *, formatters: bool) -> list[str]:
    """Return the commands of ci/check/ linting the crates of FILES' .rs files.

    Those running cargo clippy, with FORMATTERS cargo fmt too.
    """
    tools = "(fmt --check|clippy)" if formatters else "clippy"
    scripts = [
        command
        for path in sorted(Path("ci/check").glob("*.py"))
        for command in commands(str(path))
    ]
    found: list[str] = []
    for file in files:
        if file.endswith(".rs") and (name := crate(file)):
            cargo = re.compile(f"cargo {tools}( .*)? -p {re.escape(name)}( .*)?")
            found += filter(cargo.fullmatch, scripts)
    return unique(found)


def commands(path: str) -> list[str]:
    """Return each command the script PATH gives lib.run as its sole argument."""
    try:
        script = ast.parse(read(path))
    except (SyntaxError, ValueError):
        # Its ruff lint says why.
        return []
    return [
        value
        for node in ast.walk(script)
        if isinstance(node, ast.Call)
        and ast.unparse(node.func) == "lib.run"
        and len(node.args) == 1
        and not node.keywords
        and isinstance(node.args[0], ast.Constant)
        and isinstance(value := node.args[0].value, str)
    ]


def crate(file: str) -> str:
    """Return the [package] name of the nearest Cargo.toml upward of FILE."""
    parents = Path(file).parents
    nearest = next((at for at in parents if (at / "Cargo.toml").is_file()), parents[-1])
    package = False
    for line in lines(str(nearest / "Cargo.toml")):
        if line.startswith("["):
            package = line == "[package]"
        elif package and (name := re.match('name *= *"([^"]*)', line)):
            return name[1]
    return ""
