"""Runs ci.yml's area step with a `git` stub, then its job conditions, per trigger.

Also the scripts its deploy runs: ci/check/website.py with stubs, ci/newest.py; and
the areas that test the package it shares, with stubs.

No network: the conditions are evaluated here, in the expression forms ci.yml uses.
"""

import itertools
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys
import tempfile
import textwrap
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
CI = ROOT / ".github" / "workflows" / "ci.yml"
MAIN = "refs/heads/main"
PULL = "refs/pull/1/merge"
PARENT = "1" * 40
STEP = 6  # Indent of a step.
WEBSITE = "website/src/app.html"
OTHER = "fuzz/fuzz_targets/x.rs"
FILES = f"core/src/lib.rs {WEBSITE} {OTHER}"
GIT = """#!/bin/sh
while [ "$1" = -c ]; do shift 2; done
case $1 in
  rev-parse) echo "${PARENT}" ;;
  diff) printf '%s\\n' ${CHANGED} ;;
  ls-files) printf '%s\\n' ${FILES} ;;
  *) exit 1 ;;
esac
"""
PARTS = ("1/3", "2/3", "3/3")
JOBS = ",".join(
    f'{{"area":"website","os":"ubuntu-26.04","part":"{part}"}}' for part in PARTS
)
# The website's test files, and one of each kind that no part names.
TESTS = sorted(
    {path.name for path in (ROOT / "website/tests").glob("*.test.mts")}
    | {"new.test.mts", "tool-new.test.mts"}
)
# Logs a test run's files.
NODE = """#!/bin/sh
[ "$1" = --test ] || exit 0
for a; do case ${a} in *.test.mts) echo "${a}" >>"${RAN}" ;; esac; done
"""
# Logs the cargo profile settings the website's module would be built with.
MODULE = """import os
from pathlib import Path
names = sorted(name for name in os.environ if name.startswith("CARGO_PROFILE_"))
with Path("profile").open("a") as log:
    log.write(" ".join(f"{name}={os.environ[name]}" for name in names) + "\\n")
"""
# Cargo's defaults for a release build (The Cargo Book, Profiles).
DEFAULTS = "CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16 CARGO_PROFILE_RELEASE_LTO=false"
ENDS = ("failure", "cancelled")  # How a job fails; past its time, cancelled.
# Run the command after their options, as the real ones do.
UNSHARE = """#!/bin/sh
while :; do case $1 in -*) shift ;; *) exec "$@" ;; esac; done
"""
SANDBOX = """#!/bin/sh
shift 2
exec "$@"
"""
# Its cancelled jobs are ${CANCELLED}, each noted ${NOTES}, a failed call if empty.
# Logs a created issue.
REPORT = """#!/bin/sh
case "$1 $*" in
  *annotations*) [ -n "${NOTES}" ] && echo "${NOTES}" ;;
  api*) printf '%s\\n' ${CANCELLED} ;;
  *" issue create"*) echo created >>"${RAN}" ;;
esac
"""
STARS = "Read the repository's star count"
# Fails its first ${FAILS} calls, then prints ${REPLY}; counts calls in file ${CALLS}.
GH = """#!/bin/sh
n=$(($(cat "${CALLS}") + 1))
echo "${n}" >"${CALLS}"
[ "$*" = "api repos/o/r --jq .stargazers_count" ] || exit 2
[ "${n}" -gt "${FAILS}" ] || exit 1
printf '%s\\n' "${REPLY}"
"""
# As sitecustomize.py: sleeps under a second, as subprocess polls; records any longer
# pause in file ${PAUSES}.
SLEEP = """\
import os
import time

sleep = time.sleep


def pause(seconds):
    if seconds < 1:
        sleep(seconds)
        return
    with open(os.environ["PAUSES"], "a") as file:
        file.write(f"{seconds}\\n")


time.sleep = pause
"""
# As ci/check.py: records its arguments.
CHECK = """\
import pathlib
import sys

pathlib.Path("ran").write_text(" ".join(sys.argv[1:]))
"""
ALL = ("linux", "macos", "windows")
# Each area that tests the shared package, and its systems.
BROWSERS = {
    "javascript": ALL,
    "javascript-join": ALL,
    "javascript-main-thread": ALL,
    "javascript-main-thread-firefox": ("linux",),
    "javascript-main-thread-safari": ("macos",),
    "javascript-node": ALL,
    "javascript-split": ALL,
    "javascript-worker": ALL,
    "javascript-worker-firefox": ("linux",),
    "javascript-worker-safari": ("macos",),
}
JOIN = "ci/check/javascript-join.py"
PYTHON = "bindings/python/tests/test_pages.py"  # Selects area python.
SAFARI = "ci/check/javascript-worker-safari.py"  # Selects no browser area.
TARBALL = "starlightpdf-0.1.0.tgz"
TYPES = "package/wasm/types.d.ts"  # Built beside the tarball, which leaves it out.
# What builds the package and tests it: each logs what it does to file ${RAN}.
PACKAGERS = {
    "cargo": """#!/bin/sh
if [ "$1" = metadata ]; then
  echo '{"packages":[{"name":"starlightpdf-javascript","version":"0.1.0",'
  echo '"description":"","keywords":[],"homepage":"","license":"","repository":""}]}'
  exit
fi
case $1 in fmt | clippy | doc) exit ;; esac
echo compiled >>"${RAN}"
mkdir -p target/wasm32-unknown-unknown/release
touch target/wasm32-unknown-unknown/release/starlightpdf_javascript.wasm
""",
    "wasm-bindgen": """#!/bin/sh
mkdir -p "$4"
echo new >"$4/types.d.ts"
""",
    "npx": f"""#!/bin/sh
case "$*" in
  *"tsc -p target/javascript") touch target/javascript/package/index.d.ts ;;
  *"tsc -p bindings/javascript/tests") cat target/javascript/{TYPES} >>"$RAN" ;;
esac
""",
    "npm": f"""#!/bin/sh
echo new >../{TARBALL}
""",
    "node": """#!/bin/sh
[ "$1" != --test ] || cat target/javascript/*.tgz >>"${RAN}"
[ -z "${STARLIGHTPDF_DIGESTS}" ] || echo saved >"${STARLIGHTPDF_DIGESTS}"
""",
}
WORD = re.compile(
    r"\s*(contains\(needs\.\*\.result, '\w+'\)"
    r"|\|\||&&|==|!=|!|\(|\)|'[^']*'|[\w.-]+\(\)|[\w.-]+)"
)
STATUS = re.compile(r"\b(?:always|cancelled|success|failure)\(\)")


def lines() -> list[tuple[str, str]]:
    """Return each line of ci.yml with its job's id, or "" outside jobs."""
    owned: list[tuple[str, str]] = []
    job, in_jobs = "", False
    for line in CI.read_text().splitlines():
        if line[:1] not in {"", " ", "#"}:
            job, in_jobs = "", line == "jobs:"
        elif in_jobs and (header := re.fullmatch(r"  ([\w-]+):", line)):
            job = header[1]
        owned.append((job, line))
    return owned


def keys(job: str, indent: int = 4, after: str = "") -> dict[str, str]:
    """Return the keys at `indent` of `job`, or of its block `after` at 4 spaces."""
    found: dict[str, str] = {}
    inside = not after
    for owner, line in lines():
        if owner != job or line.lstrip().startswith("#"):
            continue
        if after and line.startswith("    ") and line[4] != " ":
            inside = line == f"    {after}:"
        elif inside and (key := re.fullmatch(rf" {{{indent}}}([\w-]+): ?(.*)", line)):
            found[key[1]] = key[2]
    return found


def step(job: str, name: str) -> list[str]:
    """Return the lines of `job`'s step named `name`, without its `- name:` line."""
    owned = [line for owner, line in lines() if owner == job]
    at = owned.index(f"      - name: {name}")
    end = next(
        (
            i
            for i, line in enumerate(owned[at + 1 :], at + 1)
            if line.strip() and len(line) - len(line.lstrip()) <= STEP
        ),
        len(owned),
    )
    return owned[at + 1 : end]


def script(job: str, name: str) -> str:
    """Return the `run: |` script of `job`'s step named `name`."""
    body = step(job, name)
    at = body.index("        run: |")
    return textwrap.dedent("".join(f"{line}\n" for line in body[at + 1 :]))


def areas(event: str, changed: str, before: str = PARENT) -> dict[str, str]:
    """Return the outputs of the area step for `event`, `changed` since HEAD^."""
    with tempfile.TemporaryDirectory() as tmp:
        base = pathlib.Path(tmp)
        (base / "git").write_text(GIT)
        (base / "git").chmod(0o755)
        (base / "step.py").write_text(
            script("changes", "List the areas of the changed files and their systems")
        )
        output = base / "output"
        output.touch()
        env = {
            "PATH": f"{base}{os.pathsep}{os.environ['PATH']}",
            "GITHUB_EVENT_NAME": event,
            "BEFORE": before,
            "PARENT": PARENT,
            "CHANGED": changed,
            "FILES": FILES,
            "RUNNER_TEMP": tmp,
            "GITHUB_OUTPUT": str(output),
        }
        done = subprocess.run(  # noqa: S603 arguments are this test's
            [sys.executable, str(base / "step.py")],
            cwd=ROOT,
            env=env,
            capture_output=True,
            text=True,
            check=False,
        )
        if done.returncode:
            raise AssertionError(done.stderr)
        pairs = (line.split("=", 1) for line in output.read_text().splitlines())
        return {key: value for key, value in pairs if value}


def declared(found: dict[str, str]) -> dict[str, str]:
    """Return the `changes` job's outputs when its area step's are `found`."""
    context = {f"steps.areas.outputs.{key}": value for key, value in found.items()}
    return {
        key: str(Expression(unwrap(value), context, {}).value())
        for key, value in keys("changes", 6, "outputs").items()
    }


def entries(job: str, outputs: dict[str, str]) -> dict[str, tuple[str, ...]]:
    """Return each area of `job`'s matrix and its systems, given `changes`' outputs."""
    name = re.fullmatch(
        r"\s*fromJSON\(needs\.changes\.outputs\.([\w-]+)\)\s*",
        unwrap(keys(job, 6, "strategy")["matrix"]),
    )
    if not name:
        msg = f"{job}: no matrix from an output of changes"
        raise AssertionError(msg)
    matrix: dict[str, list[dict[str, str]]] = json.loads(outputs[name[1]])
    found: dict[str, tuple[str, ...]] = {}
    for entry in matrix["include"]:
        system = entry["os"].split("-")[0].replace("ubuntu", "linux")
        found[entry["area"]] = (*found.get(entry["area"], ()), system)
    return found


def gate(results: dict[str, str], outputs: dict[str, str]) -> int:
    """Return the status of the `ci` job's first script.

    Its needs have `results`; `outputs` are those of `changes`.
    """
    context = {f"needs.{job}.result": results[job] for job in needed("ci")}
    context |= {f"needs.changes.outputs.{key}": outputs[key] for key in outputs}
    env = {
        key: str(Expression(unwrap(value), context, {}).value())
        for key, value in keys("ci", 6, "env").items()
    }
    text = script("ci", "Fail unless every check passed or was skipped")
    with tempfile.TemporaryDirectory() as tmp:
        return execute(text, pathlib.Path(tmp), **env)


def packaged(area: str, *, shared: bool) -> str:
    """Return what `area` compiles and the packages it tests, sorted, a space between.

    An earlier run left the package `old`; CI names the package `shared`, if any.
    """
    with tempfile.TemporaryDirectory() as tmp:
        root = pathlib.Path(tmp)
        shutil.copytree(ROOT / "ci", root / "ci")
        for name in ("lints", "notices"):
            (root / f"ci/{name}.py").write_text("")
        for path in ("LICENSE", "bindings/javascript/package.json"):
            (root / path).parent.mkdir(parents=True, exist_ok=True)
            shutil.copy(ROOT / path, root / path)
        for name, text in PACKAGERS.items():
            stub(root / "bin" / name, text)
        for path, text in (
            (f"target/javascript/{TARBALL}", "old\n"),
            (f"target/javascript/{TYPES}", "old\n"),
            (TARBALL, "shared\n"),
            (TYPES, "shared\n"),
        ):
            (root / path).parent.mkdir(parents=True, exist_ok=True)
            (root / path).write_text(text)
        log = root / "ran"
        env = {
            "PATH": f"{root / 'bin'}{os.pathsep}{os.environ['PATH']}",
            "RAN": str(log),
        }
        if shared:
            env["STARLIGHTPDF_PACKAGE"] = str(root / TARBALL)
        subprocess.run(  # noqa: S603 arguments are this test's
            [sys.executable, "ci/check.py", area], cwd=root, env=env, check=True
        )
        return " ".join(sorted(set(log.read_text().split())))


def website_check(*part: str) -> tuple[str, list[str]]:
    """Run ci/check/website.py for `part`, its tools stubs.

    Return its module's cargo profile settings and the test files it runs.
    """
    with tempfile.TemporaryDirectory() as tmp:
        root = pathlib.Path(tmp)
        tools = root / "website/node_modules/.bin"
        for path in (
            "ci/check",
            "target/website/package",
            "website/build",
            "website/tests",
        ):
            (root / path).mkdir(parents=True)
        tools.mkdir(parents=True)
        for path in (
            "ci/lib.py",
            "ci/check.py",
            "ci/fuzz-areas.txt",
            "ci/check/website.py",
        ):
            shutil.copy(ROOT / path, root / path)
        (root / "ci/wasm-package.py").write_text(MODULE)
        (root / "ci/notices.py").touch()
        (root / "target/website/package/LICENSE").touch()
        for name in TESTS:
            (root / "website/tests" / name).touch()
        for name in ("biome", "npx", "svelte-check", "svelte-kit", "tsc", "vite"):
            (tools / name).write_text("#!/bin/sh\n")
        (tools / "wasm-bindgen").write_text("#!/bin/sh\n")
        (tools / "node").write_text(NODE)
        for tool in tools.iterdir():
            tool.chmod(0o755)
        log = root / "ran"
        log.touch()
        subprocess.run(  # noqa: S603 arguments are this test's
            [sys.executable, "ci/check.py", "website", *part],
            cwd=root,
            env={"PATH": f"{tools}{os.pathsep}{os.environ['PATH']}", "RAN": str(log)},
            check=True,
        )
        return (root / "profile").read_text(), log.read_text().split()


def tested(*part: str) -> list[str]:
    """Return the test files ci/check/website.py runs for `part`."""
    return website_check(*part)[1]


def git(root: pathlib.Path, *args: str) -> None:
    """Run git in `root` as a user of its own."""
    user = ("-c", "user.name=a", "-c", "user.email=a@example.invalid")
    subprocess.run(  # noqa: S603 arguments are this test's
        ["git", *user, "-c", "commit.gpgsign=false", *args], cwd=root, check=True
    )


def is_newest(root: pathlib.Path) -> str:
    """Return what ci/newest.py prints in `root`, whose main is the one fetched."""
    return subprocess.run(
        [sys.executable, "ci/newest.py"],
        cwd=root,
        env={**os.environ, "URL": root.as_uri(), "FETCH_LIMIT": "30"},
        capture_output=True,
        text=True,
        check=True,
    ).stdout.strip()


def execute(text: str, root: pathlib.Path, cwd: str = ".", **env: str) -> int:
    """Run step script `text` in `cwd` of `root`, whose stubs are first on PATH.

    Return its status.
    """
    (root / "step.py").write_text(text)
    return subprocess.run(  # noqa: S603 arguments are this test's
        [sys.executable, str(root / "step.py")],
        cwd=root / cwd,
        env={"PATH": f"{root}{os.pathsep}{os.environ['PATH']}", **env},
        capture_output=True,
        check=False,
    ).returncode


def stub(path: pathlib.Path, text: str) -> None:
    """Write executable `path`."""
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text)
    path.chmod(0o755)


def checked(system: str, area: str, part: str) -> str:
    """Return what the check job on `system` gives ci/check.py for `area` and `part`."""
    context = {
        "github.event_name": "push",
        "matrix.area": area,
        "matrix.os": system,
        "matrix.part": part,
    }
    env = {
        key: str(Expression(unwrap(value), context, {}).value())
        for key, value in keys("check", 6, "env").items()
    }
    with tempfile.TemporaryDirectory() as tmp:
        root = pathlib.Path(tmp)
        stub(root / "ci/check.py", CHECK)
        for name in ("ip", "sudo"):
            stub(root / name, "#!/bin/sh\n")
        stub(root / "unshare", UNSHARE)
        stub(root / "sandbox-exec", SANDBOX)
        name = "Run the checks without network, on Linux and macOS"
        execute(script("check", name), root, RUNNER_OS=system, OS=system, **env)
        return (root / "ran").read_text()


def built() -> str:
    """Return what the deploy job's build gives ci/check.py."""
    with tempfile.TemporaryDirectory() as tmp:
        root = pathlib.Path(tmp)
        stub(root / "ci/check.py", CHECK)
        execute(script("deploy", "Build the website"), root, PUBLIC_STARS="1234")
        return (root / "ran").read_text()


def deployed(answer: str) -> bool:
    """Return whether the deploy's steps after its build run wrangler.

    ci/newest.py prints `answer`, or fails without one.
    """
    names = [
        line.removeprefix("      - name: ")
        for job, line in lines()
        if job == "deploy" and line.startswith("      - name: ")
    ]
    context: dict[str, str] = {}
    with tempfile.TemporaryDirectory() as tmp:
        root = pathlib.Path(tmp)
        newest = f'print("{answer}")\n' if answer else "raise SystemExit(1)\n"
        stub(root / "ci/newest.py", newest)
        wrangler = root / "website/node_modules/.bin/wrangler"
        stub(wrangler, '#!/bin/sh\necho "$1" >>"${RAN}"\n')
        ran, output = root / "ran", root / "output"
        for name in names[names.index("Build the website") + 1 :]:
            own = dict(
                line.strip().split(": ", 1)
                for line in step("deploy", name)
                if re.match(r" {8}[\w-]+: ", line)
            )
            if not Expression(own.get("if", "'true'"), context, {}).value():
                continue
            output.write_text("")
            if execute(
                script("deploy", name),
                root,
                own.get("working-directory", "."),
                RAN=str(ran),
                GITHUB_OUTPUT=str(output),
            ):
                break
            for line in output.read_text().splitlines():
                key, value = line.split("=", 1)
                context[f"steps.{own['id']}.outputs.{key}"] = value
        return ran.exists()


def reported(cancelled: str, notes: str) -> bool:
    """Return whether the issue job opens an issue; see REPORT."""
    with tempfile.TemporaryDirectory() as tmp:
        root = pathlib.Path(tmp)
        stub(root / "gh", REPORT)
        name = (
            "Open an issue unless one of its kind is open or someone cancelled the run"
        )
        status = execute(
            script("issue", name),
            root,
            CANCELLED=cancelled,
            NOTES=notes,
            RAN=str(root / "ran"),
            DATE="2026-01-01",
            URL="https://example.invalid/o/r",
            GITHUB_EVENT_NAME="push",
            GITHUB_REPOSITORY="o/r",
            GITHUB_RUN_ID="7",
            GITHUB_SHA=PARENT,
        )
        if status:
            msg = f"the step exits {status}"
            raise AssertionError(msg)
        return (root / "ran").exists()


def star_step(reply: str, fails: int = 0) -> tuple[int, str, int, str]:
    """Run the deploy job's star count step against a `gh` stub.

    Return its exit code, outputs, calls of `gh` and pauses, a space between.
    """
    with tempfile.TemporaryDirectory() as tmp:
        base = pathlib.Path(tmp)
        (base / "gh").write_text(GH)
        (base / "gh").chmod(0o755)
        (base / "site").mkdir()
        (base / "site/sitecustomize.py").write_text(SLEEP)
        (base / "calls").write_text("0")
        (base / "pauses").touch()
        (base / "step.py").write_text(script("deploy", STARS))
        output = base / "output"
        output.touch()
        env = {
            "PATH": f"{base}{os.pathsep}{os.environ['PATH']}",
            "PYTHONPATH": str(base / "site"),
            "CALLS": str(base / "calls"),
            "PAUSES": str(base / "pauses"),
            "FAILS": str(fails),
            "REPLY": reply,
            "FETCH_LIMIT": "30",
            "GITHUB_REPOSITORY": "o/r",
            "RUNNER_TEMP": tmp,
            "GITHUB_OUTPUT": str(output),
        }
        done = subprocess.run(  # noqa: S603 arguments are this test's
            [sys.executable, str(base / "step.py")],
            cwd=ROOT,
            env=env,
            capture_output=True,
            text=True,
            check=False,
        )
        return (
            done.returncode,
            output.read_text(),
            int((base / "calls").read_text()),
            " ".join((base / "pauses").read_text().split()),
        )


class Expression:
    """A GitHub Actions expression of literals, contexts, statuses, ! == != && ||."""

    def __init__(
        self, text: str, context: dict[str, str], status: dict[str, bool]
    ) -> None:
        """Read `text` with `context` values and `status` function results."""
        self.words: list[str] = []
        at = 0
        while text[at:].strip():
            word = WORD.match(text, at)
            if not word:
                msg = f"cannot read {text[at:]!r}"
                raise AssertionError(msg)
            self.words.append(word[1])
            at = word.end()
        self.context, self.status = context, status

    def value(self) -> object:
        """Return the expression's value."""
        value = self.either()
        if self.words:
            msg = f"left over: {self.words}"
            raise AssertionError(msg)
        return value

    def take(self, word: str) -> bool:
        """Consume `word` if next."""
        if self.words[:1] == [word]:
            del self.words[0]
            return True
        return False

    def either(self) -> object:
        """`||`, which returns its first truthy operand."""
        value = self.both()
        while self.take("||"):
            other = self.both()
            value = value or other
        return value

    def both(self) -> object:
        """`&&`, which returns its first falsy operand."""
        value = self.compare()
        while self.take("&&"):
            other = self.compare()
            value = value and other
        return value

    def compare(self) -> object:
        """`==` and `!=`."""
        left = self.unary()
        for op in ("==", "!="):
            if self.take(op):
                return (left == self.unary()) == (op == "==")
        return left

    def unary(self) -> object:
        """`!`, a group, a literal, a status function or a context."""
        word = self.words.pop(0)
        if word == "!":
            return not self.unary()
        if word == "(":
            value = self.either()
            if not self.take(")"):
                msg = "no )"
                raise AssertionError(msg)
            return value
        if word.startswith("'"):
            return word[1:-1]
        if word.endswith("()"):
            return self.status[word[:-2]]
        if word.startswith("contains("):
            return word.split("'")[1] in self.context["needs.*.result"].split()
        if re.fullmatch(r"(?:needs|steps)\.[\w-]+\.outputs\.[\w-]+", word):
            self.context.setdefault(word, "")
        return self.context[word]


def unwrap(text: str) -> str:
    """Return expression `text` without its `${{ }}`."""
    return re.sub(r"^\$\{\{(.*)\}\}$", r"\1", text.strip())


def jobs() -> list[str]:
    """Return ci.yml's job ids in order."""
    found: list[str] = []
    for job, _ in lines():
        if job and job not in found:
            found.append(job)
    return found


def needed(job: str) -> list[str]:
    """Return the jobs `job` needs."""
    names = keys(job).get("needs", "").strip("[]").split(",")
    return [name.strip() for name in names if name.strip()]


def simulate(
    event: str,
    ref: str,
    outputs: dict[str, dict[str, str]],
    failing: str = "",
    how: str = "failure",
) -> dict[str, str]:
    """Return each job's result: skipped, `how` for job `failing`, else success."""
    context = {"github.event_name": event, "github.ref": ref}
    ancestors: dict[str, set[str]] = {}
    results: dict[str, str] = {}
    for job in jobs():
        own = keys(job)
        needs = needed(job)
        ancestors[job] = set(needs).union(*(ancestors[n] for n in needs))
        above = [results[a] for a in ancestors[job]]
        status = {
            "always": True,
            "cancelled": False,
            "success": all(r == "success" for r in above),
            "failure": "failure" in above,
        }
        context["needs.*.result"] = " ".join(results[n] for n in needs)
        text = unwrap(own.get("if", "success()"))
        if not STATUS.search(text):
            text = f"success() && ({text})"
        ran = bool(Expression(text, context, status).value())
        results[job] = (how if job == failing else "success") if ran else "skipped"
        context[f"needs.{job}.result"] = results[job]
        for key, value in outputs.get(job, {}).items() if ran else ():
            context[f"needs.{job}.outputs.{key}"] = value
    return results


def ran(results: dict[str, str]) -> str:
    """Return the jobs that ran, sorted, a space between."""
    return " ".join(
        sorted(job for job, result in results.items() if result != "skipped")
    )


class Deploy(unittest.TestCase):
    """A push to main deploys the website it changes; the nightly tags and deploys."""

    def test_push_deploys_without_tagging(self) -> None:
        """A push of website changes, or of commits, checks every part, then deploys."""
        cases = {
            "website": (WEBSITE, PARENT, True),
            "other": (OTHER, PARENT, False),
            "several commits": (OTHER, "2" * 40, True),
        }
        for case, (changed, before, deploys) in cases.items():
            with self.subTest(case):
                out = areas("push", changed, before)
                self.assertEqual(out.get("website", ""), "true" if deploys else "")
                want = f'{{"include":[{JOBS}]}}' if deploys else ""
                self.assertEqual(out.get("matrix", ""), want)
                results = simulate("push", MAIN, {"changes": out})
                want = "changes check deploy" if deploys else "changes"
                self.assertEqual(ran(results), want)
        out = areas("push", WEBSITE)
        for failing, how in itertools.product(("changes", "check", "deploy"), ENDS):
            with self.subTest(failing=failing, how=how):
                results = simulate("push", MAIN, {"changes": out}, failing, how)
                self.assertEqual(results["tag"], "skipped")
                self.assertEqual(results["issue"], "success")
                if failing != "deploy":
                    self.assertEqual(results["deploy"], "skipped")

    def test_no_deploy_without_the_parts(self) -> None:
        """Skipped, failed or timed out parts stop the deploy, whatever else ran."""
        tagged = {"tagged": "true"}
        for event, changes in (
            ("push", areas("push", WEBSITE)),
            ("schedule", areas("schedule", "")),
        ):
            cases = {
                "failed": (changes, "check", "failure"),
                "timed out": (changes, "check", "cancelled"),
                "skipped": ({**changes, "matrix": ""}, "", ""),
            }
            for case, (out, failing, how) in cases.items():
                with self.subTest(event=event, case=case):
                    outputs = {"changes": out, "tag": tagged}
                    results = simulate(event, MAIN, outputs, failing, how)
                    self.assertEqual(results["deploy"], "skipped")

    def test_pull_request_never_deploys(self) -> None:
        """Whatever the jobs output or fail, a pull request neither tags nor deploys."""
        out = areas("pull_request", WEBSITE)
        self.assertNotIn("website", out)
        self.assertIn('"area":"website"', out["matrix"])
        for matrix, website, tagged, failing in itertools.product(
            ("", out["matrix"]), ("", "true"), ("", "true"), ("", *jobs())
        ):
            outputs = {
                "changes": {"matrix": matrix, "website": website},
                "tag": {"tagged": tagged},
            }
            with self.subTest(
                matrix=matrix, website=website, tagged=tagged, failing=failing
            ):
                results = simulate(
                    "pull_request", "refs/pull/1/merge", outputs, failing
                )
                for job in ("tag", "deploy", "issue"):
                    self.assertEqual(results[job], "skipped")

    def test_website_checked_in_every_part(self) -> None:
        """The matrix holds every part of the website's check, each once."""
        matrix = areas("pull_request", WEBSITE)["matrix"]
        self.assertIn(JOBS, matrix)
        self.assertEqual(matrix.count('"part"'), len(PARTS))

    def test_area_step_passes_the_event(self) -> None:
        """An area only for the nightly and runs by hand is in their matrix alone."""
        for event, runs in {
            "schedule": True,
            "workflow_dispatch": True,
            "pull_request": False,
        }.items():
            with self.subTest(event=event):
                browsers = areas(event, "core/src/lib.rs")["browsers"]
                self.assertEqual('"area":"javascript-worker-safari"' in browsers, runs)

    def test_nightly(self) -> None:
        """Nightly: checks every area, tags, then deploys; a failure opens an issue."""
        out = areas("schedule", "")
        self.assertNotIn("website", out)
        self.assertIn('"area":"core"', out["matrix"])
        tagged = {"changes": out, "tag": {"tagged": "true"}}
        results = simulate("schedule", MAIN, tagged)
        self.assertEqual(
            ran(results), "browser changes check ci deploy package python tag wheel"
        )
        results = simulate("schedule", MAIN, {"changes": out})
        self.assertEqual(
            ran(results), "browser changes check ci package python tag wheel"
        )
        after = {
            "check": "browser changes check ci issue package python wheel",
            "package": "changes check ci issue package python wheel",
            "browser": "browser changes check ci issue package python wheel",
            "wheel": "browser changes check ci issue package wheel",
            "python": "browser changes check ci issue package python wheel",
            "tag": "browser changes check ci issue package python tag wheel",
            "deploy": "browser changes check ci deploy issue package python tag wheel",
        }
        for (failing, want), how in itertools.product(after.items(), ENDS):
            with self.subTest(failing=failing, how=how):
                # A tag job that fails has not said it tagged.
                outputs = {"changes": out} if failing == "tag" else tagged
                results = simulate("schedule", MAIN, outputs, failing, how)
                self.assertEqual(ran(results), want)

    def test_one_browser_area_gets_the_shared_package(self) -> None:
        """One browser area without `javascript` still has its package built."""
        out = declared(areas("pull_request", JOIN))
        results = simulate("pull_request", PULL, {"changes": out})
        self.assertEqual(ran(results), "browser changes check ci package")
        join = {"javascript-join": ALL}
        self.assertEqual(entries("browser", out), join)
        others = entries("check", out)
        self.assertNotIn("javascript-join", others)
        self.assertNotIn("javascript", others)

    def test_no_browser_area_skips_the_shared_package(self) -> None:
        """Without a browser area, neither the package's job nor the browsers' runs."""
        out = declared(areas("pull_request", SAFARI))
        results = simulate("pull_request", PULL, {"changes": out})
        for job in ("package", "browser"):
            self.assertEqual(results.get(job, "no such job"), "skipped", job)

    def test_python_area_gets_the_wheel(self) -> None:
        """The python area alone waits for wheels, one of each of its systems."""
        out = declared(areas("pull_request", PYTHON))
        results = simulate("pull_request", PULL, {"changes": out})
        self.assertEqual(ran(results), "changes check ci python wheel")
        python = {"python": ALL}
        for job in ("wheel", "python"):
            self.assertEqual(entries(job, out), python)
        self.assertNotIn("python", entries("check", out))

    def test_only_browser_areas_wait_for_the_package(self) -> None:
        """Every area that tests the package is in the browser job, and no other."""
        out = declared(areas("workflow_dispatch", ""))
        self.assertIn("browser", jobs())
        self.assertEqual(entries("browser", out), BROWSERS)
        others = entries("check", out)
        self.assertFalse(BROWSERS.keys() & others.keys())


class Scripts(unittest.TestCase):
    """What ci.yml's steps and the scripts they run do."""

    def test_part_reaches_the_check(self) -> None:
        """Each system's check gets the job's area and, if it has one, its part."""
        for system in ("Linux", "macOS", "Windows"):
            for area, part in (("website", "1/3"), ("core", "")):
                with self.subTest(system=system, area=area):
                    self.assertEqual(
                        checked(system, area, part), f"{area} {part}".strip()
                    )

    def test_only_the_newest_website_is_deployed(self) -> None:
        """A newer website on main, or no answer, keeps wrangler from running."""
        for answer, deploys in (("true", True), ("false", False), ("", False)):
            with self.subTest(answer=answer):
                self.assertIs(deployed(answer), deploys)

    def test_issue_unless_someone_cancelled(self) -> None:
        """A failure, a timeout or an unread reason opens an issue; a person, none.

        The messages are GitHub's, of a job past its time and of one cancelled.
        """
        timeout = "The job has exceeded the maximum execution time of 10m0s"
        cases = {
            "failure": ("", "", True),
            "timeout": ("5", f"{timeout}\nThe operation was canceled.", True),
            "unread": ("5", "", True),
            "person": ("4 5", "The run was canceled by @o.", False),
        }
        for case, (cancelled, notes, opens) in cases.items():
            with self.subTest(case):
                self.assertIs(reported(cancelled, notes), opens)

    def test_a_failed_package_build_fails_all_checks_pass(self) -> None:
        """So does a wheel's, and a build skipped though an area needs it."""
        self.assertEqual(
            " ".join(sorted(needed("ci"))),
            "browser changes check package python wheel",
        )
        out = declared(areas("pull_request", f"{JOIN} {PYTHON}"))
        none = declared(areas("pull_request", SAFARI))
        for failing, how in itertools.product(needed("ci"), ENDS):
            with self.subTest(failing=failing, how=how):
                results = simulate("pull_request", PULL, {"changes": out}, failing, how)
                self.assertEqual(results["ci"], "success", "it does not run")
                # A `changes` that fails outputs nothing.
                outputs = declared({}) if failing == "changes" else out
                self.assertNotEqual(gate(results, outputs), 0)
        passed = dict.fromkeys(jobs(), "success")
        package = {"package": "skipped", "browser": "skipped"}
        wheel = {"wheel": "skipped", "python": "skipped"}
        self.assertNotEqual(gate({**passed, **package}, out), 0)
        self.assertNotEqual(gate({**passed, **wheel}, out), 0)
        self.assertEqual(gate(passed, out), 0)
        self.assertEqual(gate({**passed, **package, **wheel}, none), 0)

    def test_only_ci_names_a_package(self) -> None:
        """Each area builds the package it tests, unless given CI's."""
        for area in BROWSERS:
            with self.subTest(area):
                self.assertEqual(packaged(area, shared=False), "compiled new")
                self.assertEqual(packaged(area, shared=True), "shared")

    def test_every_file_runs_in_one_part(self) -> None:
        """The parts together run each test file once, as no argument does."""
        every = [f"website/tests/{name}" for name in TESTS]
        for ran_files in (tested(), [file for part in PARTS for file in tested(part)]):
            self.assertEqual(" ".join(sorted(ran_files)), " ".join(every))

    def test_deployed_build_is_tested(self) -> None:
        """The build to deploy runs every test file but the tool's and the server's."""
        every = [
            f"website/tests/{name}"
            for name in TESTS
            if not name.startswith(("dev.", "tool-"))
        ]
        self.assertEqual(" ".join(sorted(tested("deploy"))), " ".join(every))

    def test_only_the_deployed_module_has_the_release_settings(self) -> None:
        """Every part but deploy builds the module with cargo's default settings."""
        for part in ((), *((part,) for part in PARTS), ("deploy",)):
            with self.subTest(part):
                expected = "" if part == ("deploy",) else DEFAULTS
                self.assertEqual(website_check(*part)[0], f"{expected}\n")

    def test_newest(self) -> None:
        """A commit is the newest until main's website differs from its own."""
        for changed, newest in ((OTHER, "true"), (WEBSITE, "false")):
            with self.subTest(changed), tempfile.TemporaryDirectory() as tmp:
                root = pathlib.Path(tmp)
                shutil.copytree(ROOT / "ci", root / "ci")
                (root / "website/tests").mkdir(parents=True)
                (root / "website/tests/a.mts").touch()
                git(root, "init", "-q", "-b", "main")
                git(root, "add", ".")
                git(root, "commit", "-q", "-m", "a")
                git(root, "checkout", "-q", "--detach")
                self.assertEqual(is_newest(root), "true")
                git(root, "checkout", "-q", "main")
                (root / changed).parent.mkdir(parents=True, exist_ok=True)
                (root / changed).touch()
                git(root, "add", ".")
                git(root, "commit", "-q", "-m", "b")
                git(root, "checkout", "-q", "--detach", "HEAD^")
                self.assertEqual(is_newest(root), newest)


class Stars(unittest.TestCase):
    """The deploy job passes the repository's star count to the website's build."""

    def test_count_reaches_the_build(self) -> None:
        """A count, read on the third try after growing pauses, is PUBLIC_STARS."""
        self.assertEqual(star_step("1234", fails=2), (0, "stars=1234\n", 3, "10 20"))
        self.assertIn("        id: stars", step("deploy", STARS))
        self.assertIn(
            "          PUBLIC_STARS: ${{ steps.stars.outputs.stars }}",
            step("deploy", "Build the website"),
        )
        self.assertEqual(built(), "website deploy")

    def test_no_count_fails(self) -> None:
        """Four failed calls, or a reply not a non-negative integer, fail the step."""
        self.assertEqual(star_step("1", fails=4), (1, "", 4, "10 20 30"))
        for reply in ("null", "-1", "1.5"):
            with self.subTest(reply=reply):
                self.assertEqual(star_step(reply), (1, "", 1, ""))

    def test_only_the_deploy_reads_it(self) -> None:
        """Only the deploy job, which a pull request never runs, calls the API."""
        readers = {job for job, line in lines() if "stargazers_count" in line}
        self.assertEqual(" ".join(sorted(readers)), "deploy")


if __name__ == "__main__":
    unittest.main()
