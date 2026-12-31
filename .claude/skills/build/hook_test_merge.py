"""`merge` and its conditions, and the stop hook's wait for it."""

import re
import shutil

from hook_test_base import URL, Fixture, Run, case, lines, read

RUN_URL = "https://example.test/runs/7"
GREEN = f"All checks pass pass {RUN_URL}\n"
DECISIONS = "- **Decisions made by the build:**"
NO_API = "- **API:** none"


def pr_docs(t: Fixture) -> str:
    """Make a ready pull request that changes README.md only; return its head."""
    t.pr_base()
    t.append("README.md", "more\n")
    return t.pr_ready()


def merge_runs(t: Fixture) -> Run:
    """Run `merge` on a fresh gh log."""
    t.gh_log.unlink(missing_ok=True)
    return t.hook("merge")


def calls(t: Fixture) -> list[str]:
    """Return the label and merge calls in the gh log, in order."""
    patterns = {
        "add": "--add-label auto-merged",
        "merge": "^pr merge ",
        "remove": "--remove-label auto-merged",
    }
    return [
        name
        for line in lines(read(t.gh_log) if t.gh_log.exists() else "")
        for name, pattern in patterns.items()
        if re.search(pattern, line)
    ]


def merges(t: Fixture, head: str) -> Run:
    """Assert that `merge` passes, labelling, then squash-merging exactly `head`."""
    done = merge_runs(t)
    t.assertEqual(done.code, 0, done.text)
    t.equal(calls(t), ["add", "merge"])
    log = read(t.gh_log)
    t.matches(log, "^pr merge .*--squash")
    t.matches(log, f"^pr merge .*--match-head-commit {head}")
    return done


def stops(t: Fixture, condition: str) -> Run:
    """Assert that `merge` fails naming `condition`, with no label or merge call."""
    done = merge_runs(t)
    t.assertNotEqual(done.code, 0, done.text)
    t.equal(calls(t), [])
    t.matches(done.text, f"^{condition}: ")
    return done


def line_of(done: Run, condition: str) -> str:
    """Return the output's line on `condition`."""
    found = [line for line in lines(done.text) if line.startswith(f"{condition}: ")]
    return "\n".join(found)


def names(t: Fixture, done: Run, condition: str, *paths: str) -> None:
    """Assert that the line on `condition` has each path as a whole word."""
    line = line_of(done, condition)
    for path in paths:
        t.assertIn(f" {path} ", f" {line} ")


def holds(t: Fixture, done: Run, condition: str, *texts: str) -> None:
    """Assert that the line on `condition` holds each text."""
    line = line_of(done, condition)
    for text in texts:
        t.assertIn(text, line)


def drop(t: Fixture, prefix: str) -> None:
    """Drop the state's lines that start with `prefix`."""
    kept = [line for line in lines(read(t.state)) if not line.startswith(prefix)]
    t.write(t.state, "".join(f"{line}\n" for line in kept))


def verdict_is(t: Fixture, verdict: str) -> None:
    """Record `verdict` in place of any other."""
    drop(t, "verdict:")
    t.append(t.state, f"verdict: {verdict}\n")


def quotes(t: Fixture, *texts: str) -> None:
    """Add each text to the pull request's body as a line."""
    t.append(t.tmp / "gh.body", "".join(f"{text}\r\n" for text in texts))


def body_names(t: Fixture, *paths: str) -> None:
    """Name each path in the pull request's body."""
    quotes(t, *(f"Changes {path} on purpose." for path in paths))


@case("merge merges when every condition holds")
def _(t: Fixture) -> None:
    done = merges(t, pr_docs(t))
    for want in (
        URL,
        "README.md",
        "feature",
        f"{DECISIONS} none",
        RUN_URL,
        t.git("rev-parse", "--short=7", "HEAD"),
        "docs-only-reason",
    ):
        t.assertIn(want, done.text)


@case("merge refuses when a condition fails")
def _(t: Fixture) -> None:
    t.pr_base()
    t.write("CLAUDE.md", "x\n")
    t.pr_ready()
    drop(t, "verdict:")
    t.matches(stops(t, "paths").text, "^verdict: ")


@case("merge comments each failed condition on the pull request")
def _(t: Fixture) -> None:
    t.pr_base()
    t.write("CLAUDE.md", "x\n")
    head = t.pr_ready()
    drop(t, "verdict:")
    merge_runs(t)
    comment = (
        f"{URL} --body `hook.py merge` did not merge {head}:\n\n"
        "    paths: not allowed: CLAUDE.md\n"
        f"    verdict: no safe verdict for {head}\n"
    )
    t.equal(read(t.gh_log).split("pr comment ")[1:], [comment])


@case("merge removes the label when GitHub refuses")
def _(t: Fixture) -> None:
    pr_docs(t)
    t.write(t.tmp / "gh.merge.code", "1\n")
    error = "GraphQL: Head branch was modified. Review and try the merge again.\n"
    t.write(t.tmp / "gh.merge.err", error)
    done = merge_runs(t)
    t.assertNotEqual(done.code, 0, done.text)
    t.equal(calls(t), ["add", "merge", "remove"])
    t.assertIn("Head branch was modified", done.text)


# Paths: the gate, dependency files, tool configs and .claude/ are refused, each named;
# all else merges.
REFUSED = (
    *("CLAUDE.md", "Cargo.lock", "core/Cargo.lock", "LICENSE", ".github/é.yml"),
    *("ci/setup.py", "supply-chain/x", "ci/tools/x/exceptions.toml", "clippy.toml"),
    *("deny.toml", "ruff.toml", "rust-toolchain.toml", "core/clippy.toml"),
    *(".cargo/config.toml", ".claude/skills/build/hook.py", ".claude/settings.json"),
    *(".claude/mods/typecheck.py", ".claude/skills/x/sub/SKILL.md"),
)
JUDGED = ("ci/x", "LICENSES/x", "REUSE.toml", "core/Cargo.toml")
PROTECTED = (
    *("website/package.json", "website/pnpm-lock.yaml", "website/pnpm-workspace.yaml"),
    *("website/wrangler.jsonc", "website/biome.jsonc", "website/CLAUDE.md"),
    *("bindings/javascript/package.json", "bindings/python/requirements-dev.txt"),
    *(".mcp.json", ".gitignore", ".claude-plugin/marketplace.json"),
)


def changes(t: Fixture, *paths: str) -> None:
    """Create or append to each path on the branch."""
    for path in paths:
        t.append(path, "# x\n")


@case(
    "merge paths refuses the gate and names each",
    "merge paths refuses .claude but skills SKILL.md and mods",
    "merge paths holds for other paths",
)
def _(t: Fixture) -> None:
    t.pr_base()
    changes(t, *REFUSED, 'a"b')
    t.pr_ready()
    names(t, stops(t, "paths"), "paths", *REFUSED, r'"a\"b"')
    t.pr_base()
    changes(
        t,
        ".claude/skills/x/SKILL.md",
        ".claude/mods/a/b.js",
        ".architecture-decisions/x.md",
        "fuzz/x.rs",
        "NEW",
    )
    merges(t, t.pr_ready())


@case(
    "merge: paths leaves ci, LICENSES and manifests to the verdict but for a refused"
    " path beside them",
)
def _(t: Fixture) -> None:
    t.pr_base()
    changes(t, *JUDGED)
    done = merges(t, t.pr_ready())
    t.matches(done.text, "^paths: left to the verdict: ")
    names(t, done, "paths", *JUDGED)
    t.pr_base()
    changes(t, *JUDGED, "ci/setup.py")
    t.pr_ready()
    done = stops(t, "paths")
    t.matches(done.text, r"^paths: not allowed: ci/setup\.py *$")


@case("merge: paths fails for each protected config file")
def _(t: Fixture) -> None:
    t.pr_base()
    changes(t, *PROTECTED)
    t.pr_ready()
    names(t, stops(t, "paths"), "paths", *PROTECTED)


# Tests: only a deleted or renamed file fails.
@case(
    "merge tests fails only on a deleted or renamed file",
    "merge tests names a file losing a line",
)
def _(t: Fixture) -> None:
    t.pr_base()
    (t.proj / "tests/e").unlink()
    t.pr_ready()
    stops(t, "tests")
    t.pr_base()
    (t.proj / "tests/b.txt").rename(t.proj / "tests/c.txt")
    t.pr_ready()
    stops(t, "tests")
    t.pr_base()
    t.write("core/tests/a.rs", "a\n")
    t.write("tests/b.txt", "a\nc\n")
    changes(t, "tests/new.txt")
    head = t.pr_ready()
    quotes(t, "Changes core/tests/a.rs and tests/b.txt on purpose.")
    names(t, merges(t, head), "tests", "core/tests/a.rs")


# Tests: a line main has in a test file or conformance row, changed or removed, needs
# its path in the body.
RUST = "core/tests/a.rs"
SCRIPT = "src/a.test.js"
PYTHON = "src/test_x.py"
SHELL = "tests/run.sh"
TABLE = "tests/conformance/c.tsv"


def pr_tests(t: Fixture) -> None:
    """Do as pr_base, main also holding a conformance table and two test files."""
    t.pr_base()
    t.write(TABLE, "case\twant\nr1\t1\n")
    t.write(SCRIPT, "x\ny\n")
    t.write(PYTHON, "x\ny\n")
    t.commit("tests")
    t.publish()


@case(
    "merge: a changed or removed test line or conformance row fails unless the body"
    " names its file",
)
def _(t: Fixture) -> None:
    pr_tests(t)
    t.write(TABLE, "case\twant\nr1\t2\n")
    head = t.pr_ready()
    stops(t, "tests")
    body_names(t, TABLE)
    quotes(t, "r1\t1")
    merges(t, head)
    pr_tests(t)
    t.write(SCRIPT, "x\n")
    t.write(PYTHON, "x\nz\n")
    head = t.pr_ready()
    stops(t, "tests")
    body_names(t, SCRIPT)
    stops(t, "tests")
    body_names(t, PYTHON)
    merges(t, head)
    pr_tests(t)
    t.append(TABLE, "r2\t3\n")
    t.append(SCRIPT, "z\n")
    t.append(RUST, "c\n")
    merges(t, t.pr_ready())


# Tests: an assertion line main has, removed or changed, needs its text quoted in the
# body. Test files holding assertion lines of each kind; "@" marks a space at a line's
# end.
ASSERTS = {
    RUST: r"""fn t() {
    let doc = open();
    assert_page_count(&doc, 2); @
    assert_eq!(
        parse("x"),
        Some(Name("old")),
    );
    assert_eq!(f(), 1);
    assert_eq!(g(), 2);
    assert_eq!(kind::<'static>(), 1);
    assert!(ok(
        1)); assert!(t());
    assert_eq!(
        out, "a)
b",
        3);
    drop(doc);
}
""".replace("@", ""),
    SCRIPT: r"""test("g", () => {
  expect(g()).toBe(3);
  assert.equal(h(), 4);
  expect(v)
    .toBe(5);
  run(() => expect(w).toBe(0));
  assert.equal(
    f(")", ')'),
    3,
  );
  assert.deepEqual(f(x), // it's
    g(y, // y's
      z),
    30);
  assert.ok(a, // it's
    b) // b's
}); assert.equal(x,
  3);
  expect(y)
    .not // it's (
    // y's
    7);
""",
    PYTHON: r"""class T(unittest.TestCase):
    def test_x(self):
        assert x == 5
        self.assertEqual(y, 6)
        assert z == \
            7
        assert y \
            or z  # it's (
            # w's
            9)
""",
    SHELL: r"""good=1
grep -q seven out || good=0
[ -s out ] || failed=1
expect -n "has out" test -s out
expect -n "runs" sh -c '[ -s out ] &&
  grep -q a out &&
  grep -q b out'
sed 's/assert(x)/y/' in >out
wc -l out
rm out
""",
    TABLE: "case\twant\nr1\t8\n #r2\t1\n",
}
# Each line `asserted` removes or changes, stripped.
LOST = (
    "assert_page_count(&doc, 2);",
    "expect(g()).toBe(3);",
    "assert.equal(h(), 4);",
    "assert x == 5",
    "self.assertEqual(y, 6)",
    "grep -q seven out || good=0",
    "[ -s out ] || failed=1",
    'expect -n "has out" test -s out',
    "r1\t8",
    "#r2\t1",
)


def pr_asserts(t: Fixture) -> None:
    """Do as pr_tests, main's test files being ASSERTS."""
    pr_tests(t)
    for path, text in ASSERTS.items():
        t.write(path, text)
    t.commit("asserts")
    t.publish()


def edit(t: Fixture, path: str, *changed: tuple[str, str], gone: str = "(?!)") -> None:
    """Replace each pattern once a line, and drop the lines that match `gone`."""
    kept = []
    for given in lines(read(t.proj / path)):
        line = given
        for pattern, new in changed:
            line = re.sub(pattern, new, line, count=1)
        if not re.search(gone, line):
            kept.append(f"{line}\n")
    t.write(path, "".join(kept))


def asserted(t: Fixture) -> str:
    """Make a pull request that names each file it changes; return its head.

    It removes or changes one assertion line of each kind and a plain line.
    """
    edit(t, RUST, gone="page_count|drop")
    edit(t, SCRIPT, (r"toBe\(3\)", "toBe(4)"), gone=r"h\(\), 4")
    edit(t, PYTHON, ("x == 5", "x != 5"), gone="assertEqual")
    edit(t, SHELL, gone="seven|failed=1|has out|rm out")
    t.write(TABLE, "case\twant\nr1\t9\n")
    head = t.pr_ready()
    body_names(t, *ASSERTS)
    return head


@case("merge tests fails on an unquoted assertion line, quoting it and its file")
def _(t: Fixture) -> None:
    pr_asserts(t)
    asserted(t)
    filler = "making the body longer than ARG_MAX."
    quotes(t, *(f"Filler line {number}, {filler}" for number in range(30000)))
    holds(t, stops(t, "tests"), "tests", *ASSERTS, *LOST)


@case("merge tests counts every line of an assertion spanning several lines")
def _(t: Fixture) -> None:
    pr_asserts(t)
    edit(t, RUST, ('"old"', '"new"'))
    edit(
        t,
        SCRIPT,
        (r"toBe\(5\)", "toBe(6)"),
        ("^    3,", "    4,"),
        (r"30\);", "31);"),
        (r"^  3\);", "  4);"),
        (r"^    7\);", "    8);"),
    )
    edit(t, PYTHON, ("^ {12}7", f"{'':12}8"), (r"^ {12}9\)", f"{'':12}0)"))
    edit(t, RUST, (r"^ {8}3\);", f"{'':8}4);"))
    edit(t, SHELL, ("q b out", "q c out"))
    head = t.pr_ready()
    files = (RUST, SCRIPT, PYTHON, SHELL)
    body_names(t, *files)
    quotes(t, "Fixes #263, more")
    done = stops(t, "tests")
    spanning = (
        'Some(Name("old")),',
        ".toBe(5);",
        "3,",
        "7",
        "3);",
        "grep -q b out'",
        "30);",
    )
    holds(t, done, "tests", *files, *spanning)
    placed = (f"{SCRIPT}: 3);", f"{SCRIPT}: 7);", f"{PYTHON}: 9)")
    holds(t, done, "tests", *placed)
    quotes(t, *spanning, "7);", "9)")
    merges(t, head)


@case("merge tests needs no quote for an assertion line added again unchanged")
def _(t: Fixture) -> None:
    pr_asserts(t)
    indented = (r"^    assert_eq!\(f", "        assert_eq!(f")
    edit(t, RUST, indented, gone=r"g\(\), 2")
    t.pr_ready()
    body_names(t, RUST)
    done = stops(t, "tests")
    holds(t, done, "tests", RUST, "assert_eq!(g(), 2);")
    t.assertNotIn("assert_eq!(f(), 1);", line_of(done, "tests"))


@case("merge tests passes and lists the assertions once each is quoted")
def _(t: Fixture) -> None:
    pr_asserts(t)
    head = asserted(t)
    quotes(t, *LOST)
    holds(t, merges(t, head), "tests", *ASSERTS, *LOST)


# API and dependencies: no dependency label, the body's exact Dependencies none line,
# and an API line its labels agree with.


def api(t: Fixture, body: str, labels: str, line: str) -> None:
    """Give the pull request `labels` beside feature, and `body` with that API line."""
    text = "".join(f"{label}\n" for label in ("feature", *labels.split()))
    t.write(t.tmp / "gh.labels", text)
    t.write(t.tmp / "gh.body", swapped(t, body, "- **API:**", f"{line}\r\n"))


def swapped(t: Fixture, body: str, key: str, new: str) -> str:
    """Return `body` with `new` for its one line starting with `key`."""
    found = body.splitlines(keepends=True)
    t.assertEqual(len([line for line in found if line.startswith(key)]), 1, body)
    return "".join(new if line.startswith(key) else line for line in found)


@case("merge condition api and dependencies")
def _(t: Fixture) -> None:
    pr_docs(t)
    condition = "api and dependencies"
    body = read(t.tmp / "gh.body")
    for labels, line in (
        ("api-additive", NO_API),
        ("", "- **API:** additive: adds f"),
        ("api-breaking", "- **API:** breaking: renames f"),
        ("api-additive api-breaking", "- **API:** breaking, results only: f"),
        ("api-additive", "- **API:** breaking, results only: f"),
        ("adds-dependency", NO_API),
    ):
        api(t, body, labels, line)
        stops(t, condition)
    api(t, body, "", NO_API)
    quotes(t, "- **API:** additive: adds f")
    stops(t, condition)
    key = "- **Dependencies:** none"
    t.write(t.tmp / "gh.body", swapped(t, body, key, f"{key} yet\r\n"))
    stops(t, condition)


@case("merge: an additive or results-only breaking API change its label names passes")
def _(t: Fixture) -> None:
    head = pr_docs(t)
    body = read(t.tmp / "gh.body")
    api(t, body, "api-additive", "- **API:** additive: adds f")
    merges(t, head)
    api(t, body, "api-breaking", "- **API:** breaking, results only: f returns 2")
    merges(t, head)


# Decisions: exactly one Decisions line in the body.
@case("merge leaves a decision made by the build to the verdict")
def _(t: Fixture) -> None:
    head = pr_docs(t)
    path = t.tmp / "gh.body"
    body = read(path)
    t.write(path, swapped(t, body, DECISIONS, ""))
    stops(t, "decisions")
    t.write(path, f"{body}{DECISIONS} kept X\n")
    stops(t, "decisions")
    kept = f"{DECISIONS} kept the old result in a strict twin\r\n"
    t.write(path, swapped(t, body, f"{DECISIONS} none", kept))
    merges(t, head)


# CI: the gate check passed on the head commit.
@case("merge condition ci")
def _(t: Fixture) -> None:
    pr_docs(t)
    for checks in (
        f"All checks pass pending {RUN_URL}",
        f"{GREEN}All checks pass fail {RUN_URL}",
        f"All checks pass cancel {RUN_URL}",
        "mods pass https://example.test/runs/8",
        "",
    ):
        t.write(t.tmp / "gh.checks", checks)
        stops(t, "ci")


def main_moves(t: Fixture, path: str) -> None:
    """Change `path` on origin's main to the working tree's copy, or create it."""
    other = t.tmp / "other"
    shutil.rmtree(other, ignore_errors=True)
    t.git("clone", "-q", "-b", "main", str(t.tmp / "pr.git"), str(other), cwd=t.tmp)
    own = t.proj / path
    t.write(other / path, read(own) if own.exists() else "main\n")
    t.git("add", "-A", cwd=other)
    t.git("commit", "-qm", "more", cwd=other)
    t.git("push", "-q", "origin", "main", cwd=other)


def behind(t: Fixture) -> None:
    """Let main also change README.md; `merge` fetches it and fails up to date."""
    main_moves(t, "README.md")
    stops(t, "up to date")


SHARED = "dé x/a b.md"


@case("merge: up to date fails naming each file main also changed")
def _(t: Fixture) -> None:
    t.pr_base()
    t.write(SHARED, "x\n")
    t.pr_ready()
    main_moves(t, SHARED)
    t.assertIn(SHARED, stops(t, "up to date").text)


@case(
    "merge: up to date holds when main changed none of the pull request's files",
)
def _(t: Fixture) -> None:
    head = pr_docs(t)
    main_moves(t, SHARED)
    merges(t, head)


# Head: the last check run passed on exactly the head commit's files.
@case("merge condition head")
def _(t: Fixture) -> None:
    pr_docs(t)
    t.append(t.state, "check: false\n")
    t.hook("check")
    stops(t, "head")
    # Checked with a file the head lacks, then the file removed.
    pr_docs(t)
    t.write("core/extra.rs", "x\n")
    t.hook("check")
    (t.proj / "core/extra.rs").unlink()
    stops(t, "head")
    # Uncommitted.
    pr_docs(t)
    t.append("README.md", "dirty\n")
    stops(t, "head")
    # Unpushed: checked and committed locally, the pull request still on the old head.
    pr_docs(t)
    t.append("README.md", "local\n")
    t.commit("local")
    t.hook("check")
    stops(t, "head")
    # Foreign: someone else pushed to the branch.
    pr_docs(t)
    other = t.tmp / "other"
    t.git("clone", "-q", "-b", "81-x", str(t.tmp / "pr.git"), str(other), cwd=t.tmp)
    t.append(other / "README.md", "foreign\n")
    t.git("commit", "-qam", "foreign", cwd=other)
    t.git("push", "-q", "origin", "81-x", cwd=other)
    foreign = t.git("rev-parse", "HEAD", cwd=other)
    t.write(t.tmp / "gh.head", f"{foreign}\n")
    t.append(t.state, f"verdict: safe {foreign} foreign-reason\n")
    stops(t, "head")


# Verdict: safe, for the head commit.
@case("merge condition verdict")
def _(t: Fixture) -> None:
    head = pr_docs(t)
    drop(t, "verdict:")
    stops(t, "verdict")
    t.append(t.state, f"verdict: unsafe {head} doubt\n")
    stops(t, "verdict")
    verdict_is(t, f"safe {t.git('rev-parse', 'origin/main')} other-commit")
    stops(t, "verdict")


@case("merge: an unresolved review thread fails threads, resolved passes")
def _(t: Fixture) -> None:
    head = pr_docs(t)
    t.write(t.tmp / "gh.threads", "true\nfalse\n")
    stops(t, "threads")
    t.write(t.tmp / "gh.threads", "true\ntrue\n")
    t.matches(merges(t, head).text, "^threads: ")


# Stop: once CI is green and the comment recorded, the merge command must have run on
# the current head.


def unmerged(t: Fixture) -> None:
    """Assert that `merge` fails."""
    done = merge_runs(t)
    t.assertNotEqual(done.code, 0, done.text)


def waits(t: Fixture) -> None:
    """Assert that the stop asks for `merge` until it ran on the current head."""
    pr_docs(t)
    t.git("remote", "set-url", "origin", str(t.tmp / "none.git"))
    merge_runs(t)
    t.stop(2, r"hook\.py merge")
    head = pr_docs(t)
    verdict_is(t, f"unsafe {head} doubt")
    t.stop(2, r"hook\.py merge")
    unmerged(t)
    t.append("README.md", "again\n")
    t.commit("again")
    t.git("push", "-q", "origin", "81-x")
    t.hook("check")
    t.reviewed()
    t.write(t.tmp / "gh.head", f"{t.git('rev-parse', 'HEAD')}\n")
    t.stop(2, r"hook\.py merge")
    unmerged(t)
    t.stop(0)


@case(
    "stop waits for merge on head",
    "finished build allows stop",
    "tool: finished build allows",
    "new build after a finished one refuses",
)
def _(t: Fixture) -> None:
    waits(t)
    merges(t, pr_docs(t))
    t.write(t.refusals, "0\n")
    t.stop(0)
    t.assertFalse(t.clock.exists())
    t.assertFalse(t.refusals.exists())
    # A finished build stays on disk for the pane, and no longer holds anything back.
    t.assertEqual(read(t.dir / "done"), read(t.state))
    t.assertIn("pass true", lines(read(t.results)))
    t.write("file", "change\n")
    t.stop(0)
    t.write(t.clock, "0\n")
    t.says(0, "", "tool")
    # A new build's state differs from the finished one, so it is enforced again.
    t.clock.unlink(missing_ok=True)
    t.write(t.state, "status: working\ncheck: true\n")
    t.stop(2, r"hook\.py check")


def passes(t: Fixture, *args: str) -> None:
    """Assert that the hook exits 0."""
    done = t.hook(*args)
    t.assertEqual(done.code, 0, done.text)


# Stop: a head behind main sends the build back to merge main, for a build's first three
# heads. Heads an earlier build left behind do not count; once up to date, the stop
# passes unmerged.
@case("stop asks to merge main when the branch is behind")
def _(t: Fixture) -> None:
    head = pr_docs(t)
    t.write(t.dir / "behind", "a\nb\nc\n")
    t.append(t.state, "issue: 81 t\n")
    passes(t, "start", "81")
    passes(t, "check", "all")
    t.reviewed()
    verdict_is(t, f"unsafe {head} doubt")
    behind(t)
    t.stop(2, "origin/main")
    # CI failing too: merging main comes first.
    t.write(t.tmp / "gh.checks", f"All checks pass fail {RUN_URL}\n")
    t.write(t.tmp / "gh.out", "fail\n")
    t.write(t.tmp / "gh.code", "1\n")
    stops(t, "ci")
    t.stop(2, "origin/main")
    for name in ("gh.out", "gh.code"):
        (t.tmp / name).unlink()
    t.write(t.tmp / "gh.checks", GREEN)
    t.git("merge", "-q", "-m", "main", "origin/main")
    t.git("push", "-q", "origin", "81-x")
    t.hook("check")
    head = t.git("rev-parse", "HEAD")
    t.write(t.tmp / "gh.head", f"{head}\n")
    t.append(t.state, f"verdict: unsafe {head} doubt\n")
    unmerged(t)
    t.stop(0)


@case("stop gives way on the fourth head behind main")
def _(t: Fixture) -> None:
    t.pr_base()
    for code, pattern in (*[(2, "origin/main")] * 3, (0, "")):
        t.git("merge", "-q", "-m", "main", "origin/main")
        t.append("README.md", f"{code}\n")
        t.pr_ready()
        behind(t)
        merge_runs(t)
        t.stop(code, pattern)


# Code scanning: an alert alone does not hold the stop back; the comment and the merge
# command follow, and merge refuses.
@case("a build ends unmerged when only a code scanning alert fails CI")
def _(t: Fixture) -> None:
    pr_docs(t)
    t.append(t.tmp / "gh.checks", "CodeQL fail https://example.test/runs/9\n")
    drop(t, "comment:")
    alert = (
        "pass\tContinuous integration\tAll checks pass\n"
        "skipping\tContinuous integration\tReport a failed nightly\n"
        "fail\t\tCodeQL\n"
    )
    t.gh_says(f"{alert}fail\tCodeQL\tAnalyze (rust)\n", 1, "")
    t.stop(2, "CI failing")
    t.gh_says(alert, 1, "")
    t.stop(2, "comment:")
    t.append(t.state, f"comment: {URL}#c\n")
    t.stop(2, r"hook\.py merge")
    stops(t, "ci")
    t.stop(0)
