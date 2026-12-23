"""Runs ci.yml's area step with a `git` stub, then its job conditions, per trigger.

No network: the conditions are evaluated here, in the expression forms ci.yml uses.
"""

import itertools
import os
import pathlib
import re
import subprocess
import tempfile
import textwrap
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
CI = ROOT / ".github" / "workflows" / "ci.yml"
MAIN = "refs/heads/main"
PARENT = "1" * 40
RUN_ID = "7"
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
STARS = "Read the repository's star count"
# Fails its first ${FAILS} calls, then prints ${REPLY}; counts calls in file ${CALLS}.
GH = """#!/bin/sh
n=$(($(cat "${CALLS}") + 1))
echo "${n}" >"${CALLS}"
[ "$*" = "api repos/o/r --jq .stargazers_count" ] || exit 2
[ "${n}" -gt "${FAILS}" ] || exit 1
printf '%s\\n' "${REPLY}"
"""
# Sleeps a second as the step polls; records any longer pause in file ${PAUSES}.
SLEEP = """#!/bin/sh
case $1 in
  1) exec /bin/sleep 1 ;;
  *) echo "$1" >>"${PAUSES}" ;;
esac
"""
WORD = re.compile(r"\s*(\|\||&&|==|!=|!|\(|\)|'[^']*'|[\w.-]+\(\)|[\w.-]+)")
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
        (base / "step.sh").write_text(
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
            "STEP": str(base / "step.sh"),
        }
        done = subprocess.run(
            ["sh", "-c", 'exec bash --noprofile --norc -e -o pipefail "${STEP}"'],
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


def star_step(reply: str, fails: int = 0) -> tuple[int, str, int, str]:
    """Run the deploy job's star count step against a `gh` stub.

    Return its exit code, outputs, calls of `gh` and pauses, a space between.
    """
    with tempfile.TemporaryDirectory() as tmp:
        base = pathlib.Path(tmp)
        (base / "gh").write_text(GH)
        (base / "gh").chmod(0o755)
        (base / "sleep").write_text(SLEEP)
        (base / "sleep").chmod(0o755)
        (base / "calls").write_text("0")
        (base / "pauses").touch()
        (base / "step.sh").write_text(script("deploy", STARS))
        output = base / "output"
        output.touch()
        env = {
            "PATH": f"{base}{os.pathsep}{os.environ['PATH']}",
            "CALLS": str(base / "calls"),
            "PAUSES": str(base / "pauses"),
            "FAILS": str(fails),
            "REPLY": reply,
            "FETCH_LIMIT": "30",
            "GITHUB_REPOSITORY": "o/r",
            "RUNNER_TEMP": tmp,
            "GITHUB_OUTPUT": str(output),
            "STEP": str(base / "step.sh"),
        }
        done = subprocess.run(
            ["sh", "-c", 'exec bash --noprofile --norc -e -o pipefail "${STEP}"'],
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
        if re.fullmatch(r"needs\.[\w-]+\.outputs\.[\w-]+", word):
            return self.context.get(word, "")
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


def simulate(
    event: str,
    ref: str,
    outputs: dict[str, dict[str, str]],
    failing: str = "",
    groups: dict[str, str] | None = None,
) -> dict[str, str]:
    """Return each job's result: skipped, failure for job `failing`, else success.

    Fills `groups` with each concurrency group; one is shared only by a job that runs.
    """
    context = {"github.event_name": event, "github.ref": ref, "github.run_id": RUN_ID}
    ancestors: dict[str, set[str]] = {}
    results: dict[str, str] = {}
    for job in jobs():
        own = keys(job)
        needs = [
            n.strip() for n in own.get("needs", "").strip("[]").split(",") if n.strip()
        ]
        ancestors[job] = set(needs).union(*(ancestors[n] for n in needs))
        above = [results[a] for a in ancestors[job]]
        status = {
            "always": True,
            "cancelled": False,
            "success": all(r == "success" for r in above),
            "failure": "failure" in above,
        }
        text = unwrap(own.get("if", "success()"))
        if not STATUS.search(text):
            text = f"success() && ({text})"
        ran = bool(Expression(text, context, status).value())
        results[job] = (
            ("failure" if job == failing else "success") if ran else "skipped"
        )
        if group := keys(job, 6, "concurrency").get("group"):
            name = str(Expression(unwrap(group), context, status).value())
            if (name == RUN_ID) == ran:
                msg = f"job {job}, run {ran}, takes concurrency group {name}"
                raise AssertionError(msg)
            if groups is not None:
                groups[job] = name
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
        """A push of website changes, or of commits, deploys; no check or tag."""
        cases = {
            "website": (WEBSITE, PARENT, True),
            "other": (OTHER, PARENT, False),
            "several commits": (OTHER, "2" * 40, True),
        }
        for case, (changed, before, deploys) in cases.items():
            with self.subTest(case):
                out = areas("push", changed, before)
                self.assertEqual(out.get("website", ""), "true" if deploys else "")
                self.assertEqual(out.get("matrix", ""), "")
                results = simulate("push", MAIN, {"changes": out})
                want = "changes deploy" if deploys else "changes"
                self.assertEqual(ran(results), want)
        out = areas("push", WEBSITE)
        for failing in ("changes", "deploy"):
            with self.subTest(failing=failing):
                results = simulate("push", MAIN, {"changes": out}, failing)
                self.assertEqual(results["tag"], "skipped")
                self.assertEqual(results["issue"], "success")

    def test_deploys_one_at_a_time(self) -> None:
        """Workflow syntax, `jobs.<job_id>.concurrency`: one group, no run cancelled."""
        self.assertEqual(
            keys("deploy", 6, "concurrency")["cancel-in-progress"], "false"
        )
        push: dict[str, str] = {}
        nightly: dict[str, str] = {}
        simulate("push", MAIN, {"changes": areas("push", WEBSITE)}, groups=push)
        tagged = {"changes": areas("schedule", ""), "tag": {"tagged": "true"}}
        simulate("schedule", MAIN, tagged, groups=nightly)
        self.assertEqual(push["deploy"], nightly["deploy"])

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

    def test_area_step_passes_the_event(self) -> None:
        """An area only for the nightly and runs by hand is in their matrix alone."""
        for event, runs in {
            "schedule": True,
            "workflow_dispatch": True,
            "pull_request": False,
        }.items():
            with self.subTest(event=event):
                matrix = areas(event, "core/src/lib.rs")["matrix"]
                self.assertEqual('"area":"javascript-worker-safari"' in matrix, runs)

    def test_nightly(self) -> None:
        """Nightly: checks every area, tags, then deploys; a failure opens an issue."""
        out = areas("schedule", "")
        self.assertNotIn("website", out)
        self.assertIn('"area":"core"', out["matrix"])
        tagged = {"changes": out, "tag": {"tagged": "true"}}
        results = simulate("schedule", MAIN, tagged)
        self.assertEqual(ran(results), "changes check ci deploy tag")
        results = simulate("schedule", MAIN, {"changes": out})
        self.assertEqual(ran(results), "changes check ci tag")
        results = simulate("schedule", MAIN, tagged, "check")
        self.assertEqual(ran(results), "changes check ci issue")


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
