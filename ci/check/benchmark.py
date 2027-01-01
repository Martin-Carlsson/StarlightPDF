# Runs on: linux
"""Times each benchmark case; on a pull request, fails one above 1.5 times its base.

Usage: python3 ci/check.py benchmark [1/2|2/2]: all, or a CI part.
"""

import shutil
import subprocess
import sys
import tempfile
import time
from concurrent.futures import Future, ThreadPoolExecutor
from pathlib import Path

import lib

BUILD = "cargo build --release --locked -p benchmark --bin"
# Each tree's own.
TARGET = {"CARGO_TARGET_DIR": "target"}
# In seconds from here; the CI job has 600.
LIMIT = 450
END = time.monotonic() + LIMIT
PARTS = ("1/2", "2/2")
CASES = (
    "save",
    "pages",
    "content",
    "text",
    "fills",
    "shapes",
    "strokes",
    "text-render",
    "image-stored",
    "image-flate",
    "image-paeth",
    "inflate",
)


def measure(
    runs: list[tuple[Path, str]], inputs: Path, rounds: int
) -> tuple[dict[tuple[Path, str], int], set[tuple[Path, str]]]:
    """Return each tree's fastest nanoseconds for each case and the runs cut off.

    0: it fails. Cut off in the first round: the time it had. In a later one: ends all.
    """
    times: dict[tuple[Path, str], int] = {}
    cut: set[tuple[Path, str]] = set()
    longest = 0.0
    for number in range(rounds):
        began = time.monotonic()
        if number and began + longest > END:
            break
        for place, (tree, case) in enumerate(runs):
            left = max(END - time.monotonic(), 0)
            if not number:
                # An equal share, so that a slow case leaves the others time.
                left /= len(runs) - place
            program = str(tree / "target/release" / case)
            try:
                taken = int(lib.output(program, inputs / f"{case}.pdf", timeout=left))
            except subprocess.TimeoutExpired:
                if number:
                    return times, cut
                cut.add((tree, case))
                taken = int(left * 1e9)
            except (SystemExit, ValueError):
                taken = 0
            times[tree, case] = min(taken, times.get((tree, case), taken))
        runs = [run for run in runs if run not in cut]
        longest = max(longest, time.monotonic() - began)
    return times, cut


part = "".join(sys.argv[1:])
if part not in {"", *PARTS}:
    sys.stderr.write("usage: python3 ci/check.py benchmark [1/2|2/2]\n")
    sys.exit(2)
cases = CASES[PARTS.index(part) :: len(PARTS)] if part else CASES
with tempfile.TemporaryDirectory() as tmp, ThreadPoolExecutor(1) as pool:
    # Outside the working tree: cargo reads .cargo/config.toml of each parent.
    base = lib.base_tree(Path(tmp))
    builds: dict[str, Future[int]] = {}
    if base:
        shutil.rmtree(base / "benchmark", ignore_errors=True)
        shutil.copytree("benchmark", base / "benchmark")
        # While this tree builds.
        for case in cases:
            command = f"{BUILD} {case}"
            builds[case] = pool.submit(lib.status, command, cwd=base, env=TARGET)
    files = Path(tmp, "inputs")
    files.mkdir()
    try:
        for name in ("inputs", *cases):
            lib.run(f"{BUILD} {name}", env=TARGET)
        old = [case for case, build in builds.items() if not build.result()]
    except BaseException:
        pool.shutdown(cancel_futures=True)
        raise
    lib.run("target/release/inputs", files)
    order = [
        (tree, case)
        for case in cases
        for tree in ([base, Path()] if base and case in old else [Path()])
    ]
    times, cut = measure(order, files, 5 if base else 1)
failed = []
for case in cases:
    after = times[Path(), case]
    over = (Path(), case) in cut
    before = times.get((base, case), 0) if base and (base, case) not in cut else 0
    line = f"{after / 1e6:.3f} ms" if after else "does not run"
    if over:
        line += " when cut off"
    if after and before:
        ratio = f"{after / before:.2f}"
        line = f"base {before / 1e6:.3f} ms, pull request {line}, ratio {ratio}"
    elif after and base:
        line += ", new"
    line = f"{case}: {line}"
    sys.stdout.write(f"{line}\n")
    if over or not after or (before and after * 2 > before * 3):
        failed.append(line)
if failed:
    sys.exit("\n".join(["Above 1.5, cut off or not run:", *failed]))
