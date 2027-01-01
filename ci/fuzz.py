"""Runs a fuzz area of ci/fuzz-areas.txt.

Each target runs its seeds, then fuzzes inputs past them.

Usage: fuzz.py AREA. SEED sets libFuzzer's seed, else from the commit.
"""

import base64
import hashlib
import itertools
import os
import re
import shutil
import subprocess
import sys
import tempfile
import tomllib
from pathlib import Path
from typing import cast

import lib

# For cargo-fuzz only, pinned by date, as ci/setup.py installs.
NIGHTLY = "nightly-2026-12-22"
TABLE = "ci/fuzz-areas.txt"
CORPUS = Path("tests/corpus")
ROW = re.compile(r"[^ ]+ [^ :]+(:[1-9][0-9]*/[1-9][0-9]*)?( [^ ]+ [0-9]+)+")
SLOW_MS = 1000
SHOWN_BYTES = 1048576
TAIL = 30


def say(*lines: str) -> None:
    """Print `lines` to stderr, after what stdout holds."""
    sys.stdout.flush()
    sys.stderr.writelines(f"{line}\n" for line in lines)


def check_table(rows: list[list[str]]) -> None:
    """Exit unless the areas run every target, on every seed of a set."""
    # Every target of fuzz/Cargo.toml runs in some area, and every target named exists.
    text = Path("fuzz/Cargo.toml").read_text(encoding="utf-8")
    manifest: dict[str, object] = tomllib.loads(text)
    bins = cast("list[dict[str, str]]", manifest.get("bin", []))
    defined = {target["name"] for target in bins}
    named = {target for row in rows for target in row[2::2]}
    if defined != named:
        say(f"{TABLE}: name each target of fuzz/Cargo.toml, and only those; differing:")
        say(*(f"\t{x}" if x in named else x for x in sorted(defined ^ named)))
        sys.exit(1)
    lines = Path(TABLE).read_text(encoding="utf-8").splitlines()
    lines = [line for line in lines if line.strip() and not line.startswith("#")]
    if not all(map(ROW.fullmatch, lines)):
        sys.exit(
            f"{TABLE}: each row is AREA SEEDS[:K/N] then TARGET MUTATIONS pairs, "
            "one space apart"
        )
    # A seed set's shards for a target, 1/1 unsharded, are K = 1 to N, each once.
    shards: dict[tuple[str, str], list[tuple[int, int]]] = {}
    for _, seeds, *runs in rows:
        for target in runs[::2]:
            key = (seeds.partition(":")[0], target)
            shards.setdefault(key, []).append(shard(seeds))
    for found in shards.values():
        count = len(found)
        if sorted(found) != [(k, count) for k in range(1, count + 1)]:
            sys.exit(
                f"{TABLE}: name shards 1/N to N/N of a seed set and target once each"
            )


def shard(seeds: str) -> tuple[int, int]:
    """Return K and N of a row's SEEDS[:K/N]."""
    k, _, n = (seeds.partition(":")[2] or "1/1").partition("/")
    return int(k), int(n)


def libfuzzer_seed(head: str) -> str:
    """Return libFuzzer's seed, SEED or from the commit.

    Each explores new inputs, and a run reproduces from its commit and seed; 0 picks
    at random.
    """
    given = os.environ.get("SEED")
    if given and not re.fullmatch("[1-9][0-9]{0,8}", given):
        say("SEED: give libFuzzer's seed, 1 to 999999999")
        sys.exit(2)
    return given or str(int(head[:7], 16) or 1)


def in_bytes(path: str) -> bytes:
    """Return the key that sorts paths by byte."""
    return os.fsencode(path)


def chosen(seeds: str) -> list[str]:
    """Return the files under tests/corpus a row's SEEDS names, by size then path."""
    sizes = {
        path.relative_to(CORPUS).as_posix(): path.stat().st_size
        for path in CORPUS.rglob("*")
        if path.is_file() and not path.is_symlink()
    }

    def size_then_path(path: str) -> tuple[int, bytes]:
        return sizes[path], in_bytes(path)

    ordered = sorted(sizes, key=size_then_path)
    k, n = shard(seeds)
    return lib.seeded(seeds, ordered)[k - 1 :: n]


def copy_seeds(seeds: str, to: Path) -> list[str]:
    """Copy the seeds a row's SEEDS names to directory `to`; return the copies."""
    for name in chosen(seeds):
        (to / name).parent.mkdir(parents=True, exist_ok=True)
        shutil.copy(CORPUS / name, to / name)
    files = [str(path) for path in to.rglob("*") if path.is_file()]
    if not files:
        sys.exit(f"{seeds}: no seeds")
    return sorted(files, key=in_bytes)


class Run:
    """One target fuzzing the seeds in one directory."""

    def __init__(self, tmp: Path, target: str, seeds: Path, files: list[str]) -> None:
        """Run `target` on `files`, the copies under `seeds`; `tmp` holds the rest."""
        self.tmp = tmp
        self.target = target
        self.seeds = seeds
        self.files = files
        # What libFuzzer printed, by line.
        self.log: list[str] = []

    def cargo_fuzz(self, *args: str | Path) -> int:
        """Run the target with `args` and return its status, its output in the log."""
        log = self.tmp / "log"
        with log.open("wb") as file:
            code = lib.status(
                f"cargo +{NIGHTLY} fuzz run --no-trace-compares",
                self.target,
                *args,
                # Fat LTO fails to link here: undefined symbol: __sancov_gen_.
                env={"CARGO_PROFILE_RELEASE_LTO": "false"},
                stdin="",
                stdout=file,
                stderr=subprocess.STDOUT,
            )
        text = log.read_bytes().decode("utf-8", "surrogateescape")
        self.log = text.removesuffix("\n").split("\n")
        return code

    def name(self, copy: str) -> str:
        """Return the corpus file that `copy` is of."""
        return f"{CORPUS.as_posix()}/{copy.removeprefix(f'{self.seeds}/')}"

    def why(self) -> str:
        """Return the target's panic message in the log after ": ", if any."""
        for line, after in itertools.pairwise(self.log):
            if " panicked at " in line:
                return f": {after}"
        return ""

    def replay(self) -> None:
        """Run each seed alone; exit if one fails or takes too long.

        That is half the timeout, which would make fuzzing flaky, or 1 s or more.
        """
        options = ["-timeout=5", "-malloc_limit_mb=256"]
        if self.cargo_fuzz(*self.files, "--", *options):
            say(*self.log[-TAIL:])
            ran = [line for line in self.log if line.startswith("Running: ")]
            # The seed last run.
            name = self.name(ran[-1].removeprefix("Running: ") if ran else "")
            if any("libFuzzer: timeout" in line for line in self.log):
                why = "takes over 5 s, half the fuzzing timeout: make it faster"
            else:
                why = f"fails{self.why()}"
            say(f"{self.target}: seed {name} {why}")
            sys.exit(1)
        slow = False
        for line in self.log:
            if not (found := re.fullmatch(r"Executed (.*) in ([0-9]+) ms", line)):
                continue
            name, ms = self.name(found[1]), int(found[2])
            if ms >= SLOW_MS:
                say(
                    f"{self.target}: seed {name} takes {ms} ms, 1 s or more: "
                    "make it faster"
                )
                slow = True
            else:
                sys.stdout.write(f"{self.target}: {name} {ms} ms\n")
        if slow:
            sys.exit(1)

    def fuzz(self, seed: str, mutations: int) -> None:
        """Load every seed once, then fuzz; exit on a failing or slow input."""
        # New inputs go to the first directory.
        found = self.tmp / f"found-{self.target}"
        found.mkdir(exist_ok=True)
        # libFuzzer counts the seeds as runs.
        runs = len(self.files) + mutations
        # Comparisons and reloading are nondeterministic.
        options = (
            f"-seed={seed} -runs={runs} -use_cmp=0 -reload=0 -timeout=10 "
            "-malloc_limit_mb=256 -report_slow_units=5 -print_funcs=0"
        )
        code = self.cargo_fuzz(found, self.seeds, "--", *options.split())
        loaded = any("INITED" in line for line in self.log)
        slow = any(line.startswith("Slowest unit: ") for line in self.log)
        if code or not loaded or slow:
            say(*self.log)
            self.units()
            sys.exit(1)
        for line in self.log:
            if "-runs=" in line or "INITED" in line or line.startswith("Done "):
                sys.stdout.write(f"{line}\n")

    def units(self) -> None:
        """Name each input the run wrote, slow or failing.

        A seed by its path, which libFuzzer names by its SHA-1; any other printed.
        """
        written = "Test unit written to "
        units = [line.rpartition(written)[2] for line in self.log if written in line]
        if not units:
            say(f"{self.target}: failed, writing no input")
            return
        seeds: dict[str, str] = {}
        for file in self.files:
            digest = hashlib.sha1(Path(file).read_bytes(), usedforsecurity=False)
            seeds.setdefault(digest.hexdigest(), file)
        for unit in units:
            name = unit.rpartition("/")[2]
            if name.startswith("slow-unit-"):
                what = "takes over 5 s"
            else:
                what = f"fails: {name.partition('-')[0]}{self.why()}"
            if file := seeds.get(name.rpartition("-")[2], ""):
                say(
                    f"{self.target}: seed {self.name(file)} {what} in the run, "
                    "though not alone: make it faster"
                )
            elif Path(unit).is_file():
                say(f"{self.target}: input {name}, past the seeds, {what}")
                self.show(Path(unit))
            else:
                say(
                    f"{self.target}: input {name}, past the seeds, {what}; "
                    "not found to print"
                )

    def show(self, unit: Path) -> None:
        """Print an input as base64 where up to 1 MiB, to rebuild from the log."""
        if unit.stat().st_size > SHOWN_BYTES:
            say(f"{self.target}: {unit.name} is past 1 MiB to print")
            return
        text = base64.encodebytes(unit.read_bytes()).decode("ascii")
        say(f"{self.target}: {unit.name} as base64:", *text.splitlines())


def main() -> None:
    """Check the table, then run each row of the area."""
    os.chdir(lib.ROOT)
    area = "".join(sys.argv[1:2])
    if not area:
        sys.exit("usage: python3 ci/fuzz.py AREA")
    rows = lib.fuzz_rows()
    check_table(rows)
    runs = [
        (row[1], target, int(mutations))
        for row in rows
        if row[0] == area
        for target, mutations in zip(row[2::2], row[3::2], strict=True)
    ]
    if not runs:
        say(f"{TABLE}: no area {area}")
        sys.exit(2)
    head = lib.output("git rev-parse HEAD").strip()
    seed = libfuzzer_seed(head)
    # Locks the dependencies, as cargo fuzz has no --locked.
    lib.run("cargo fetch --frozen")
    with tempfile.TemporaryDirectory() as tmp:
        copied: dict[str, tuple[Path, list[str]]] = {}
        for seeds, target, mutations in runs:
            if seeds not in copied:
                to = Path(tmp, "seeds", str(len(copied)))
                copied[seeds] = (to, copy_seeds(seeds, to))
            run = Run(Path(tmp), target, *copied[seeds])
            run.replay()
            sys.stdout.write(f"{target}: HEAD {head} SEED={seed}\n")
            run.fuzz(seed, mutations)


main()
