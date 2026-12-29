"""Comparing the results of the working tree's code and the merge base's: results."""

import filecmp
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

from hook_run import attempt, extract, output, shown, tree
from hook_state import out, read, say, split, stop

DRIVER = "core/examples/results.rs"
CODE = ("core", "Cargo.toml", "Cargo.lock", "rust-toolchain.toml")
FAILURE = 3


def results(files: list[str]) -> None:
    """Print FILES' results, exiting 0, or a diff, exiting 1.

    Exits 2 if one is no file, over 2 if they can't be compared.
    """
    missing = [file for file in files if not Path(file).is_file()]
    for file in missing:
        say(f"build: no file: {file}")
    if missing:
        sys.exit(2)
    tmp = tempfile.mkdtemp()
    try:
        status = compare(files, tmp)
    except SystemExit as error:
        code = error.code if isinstance(error.code, int) else FAILURE
        sys.exit(max(code, FAILURE))
    except OSError as error:
        stop(str(error), FAILURE)
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    sys.exit(status)


def compare(files: list[str], tmp: str) -> int:
    """Print FILES' results or a diff, working in TMP: whether they differ."""
    status, main = attempt("git", "merge-base", "HEAD", "origin/main")
    if status:
        stop("no merge base with origin/main", FAILURE)
    here = tree()
    Path("target/results").mkdir(parents=True, exist_ok=True)
    old = build(main, here, tmp)
    before = Path(tmp, "base")
    run(old, files, before)
    new = build(here, here, tmp)
    after = Path(tmp, "tree")
    if new != old:
        run(new, files, after)
    if new == old or filecmp.cmp(before, after, shallow=False):
        out(read(str(before)))
        return 0
    total = len(split(read(str(before)))) + len(split(read(str(after))))
    status = subprocess.run(  # noqa: S603 arguments are the hook's
        [
            *("diff", "-U", str(total), "--label", f"merge base {main}"),
            *("--label", "working tree", str(before), str(after)),
        ],
        check=False,
    ).returncode
    if status != 1:
        sys.exit(FAILURE)
    return 1


def build(name: str, here: str, tmp: str) -> str:
    """Build the code of the tree NAME unless cached; return the binary's path.

    The driver is that of HERE, the working tree.
    """
    parts = [f"{name}:{part}" for part in CODE]
    hashes = output("git", "rev-parse", *parts, f"{here}:{DRIVER}")
    key = output("git", "hash-object", "--stdin", data=f"{hashes}\n")
    binary = f"{os.environ['PWD']}/target/results/{key}"
    if os.access(binary, os.X_OK):
        return binary
    where = Path(tmp, key)
    where.mkdir()
    extract(name, str(where))
    (where / DRIVER).parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(DRIVER, where / DRIVER)
    # A private target, so no other build's library is linked.
    status = subprocess.run(
        [
            "cargo",
            "build",
            "--quiet",
            "--release",
            "--locked",
            "--example",
            "results",
            "-p",
            "starlightpdf",
        ],
        check=False,
        cwd=where,
        env={**os.environ, "PWD": str(where), "CARGO_TARGET_DIR": f"{where}/target"},
    ).returncode
    if status:
        sys.exit(shown(status))
    new = f"{binary}.{os.getpid()}"
    shutil.copy(where / "target/release/examples/results", new)
    Path(new).replace(binary)
    return binary


def run(binary: str, files: list[str], report: Path) -> None:
    """Write to REPORT each of FILES, BINARY's output and its status if not 0.

    The output is cached per content where the status is 0.
    """
    with report.open("wb") as file:
        for path in files:
            file.write(os.fsencode(f"{path}\n"))
            cache = Path(f"{binary}-{output('git', 'hash-object', path)}")
            if cache.is_file():
                file.write(cache.read_bytes())
                continue
            new = Path(f"{cache}.{os.getpid()}")
            with new.open("wb") as printed:
                done = subprocess.run(  # noqa: S603 the binary build made
                    [binary, path], check=False, stdout=printed
                )
            file.write(new.read_bytes())
            if done.returncode:
                new.unlink()
                file.write(b"exit %d\n" % shown(done.returncode))
            else:
                new.replace(cache)
