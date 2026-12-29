"""`unneeded`: which lines and operands it tries, prints and records."""

import pathlib
import shutil

from hook_test_base import Fixture, case, lines, read
from hook_test_check import lint_base

# A mkdir succeeding on an existing directory (uutils can) must not let two workers
# judge one line.
LAX = """# lax mkdir: no worker claims a line by os.mkdir failing on a directory there
import os
make = os.mkdir
def mkdir(path, *more, **how):
    try:
        make(path, *more, **how)
    except FileExistsError:
        if not os.path.isdir(path):
            raise
os.mkdir = mkdir
"""


def prints(t: Fixture, want: list[str], line: str, *paths: str) -> int:
    """Run `unneeded`, which must print exactly `want`; return its code."""
    done = t.hook("unneeded", line, *paths)
    t.equal(sorted(lines(done.out)), sorted(want))
    return done.code


def logged(t: Fixture, line: str = "") -> tuple[pathlib.Path, str]:
    """Return an empty file and a command adding a line to it, then doing `line`."""
    ran = t.tmp / "ran"
    t.write(ran, "")
    return ran, f"echo >>'{ran}'{line and '; '}{line}"


# Committed, uncommitted and untracked lines count.
@case("unneeded prints each line the tests pass without and fails")
def _(t: Fixture) -> None:
    t.pr_base()
    t.write("lib.txt", "keep1\nextra1\n")
    t.commit("lib")
    t.append("lib.txt", "keep2\nextra2\n")
    t.write("new.txt", "extra\n")
    shutil.rmtree(t.dir)
    ran, line = logged(
        t,
        '[ "$CARGO_TARGET_DIR" = "$PWD/target" ] && mkdir -p "$CARGO_TARGET_DIR"'
        " && test -d target && grep -qx keep1 lib.txt && grep -qx keep2 lib.txt",
    )
    done = t.hook("unneeded", line, preamble=LAX)
    t.assertNotEqual(done.code, 0)
    want = ["lib.txt:2: extra1", "lib.txt:4: extra2", "new.txt:1: extra"]
    t.equal(sorted(lines(done.out)), want)
    # Once on the unchanged files and once a line.
    t.has_lines(ran, 6)


@case("unneeded passes when every line is needed")
def _(t: Fixture) -> None:
    t.pr_base()
    t.write("lib.txt", "keep1\nkeep2\n")
    t.commit("lib")
    ran, line = logged(t, "grep -qx keep1 lib.txt && grep -qx keep2 lib.txt")
    t.assertEqual(t.hook("unneeded", line, "x").code, 0)
    done = t.hook("unneeded", line)
    t.assertEqual((done.code, done.out), (0, ""), done.err)
    t.assertEqual(read(ran), "\n\n\n")
    done = t.hook("unneeded", "false")
    t.assertEqual(done.code, 0, done.err)
    t.assertNotEqual(done.text, "")
    # With a line to try, a command failing on the unchanged files fails.
    t.append("lib.txt", "extra\n")
    done = t.hook("unneeded", "false")
    t.assertEqual((done.code, done.out), (1, ""), done.err)
    t.git("update-ref", "-d", "refs/remotes/origin/main")
    t.assertNotEqual(t.hook("unneeded", "true").code, 0)


# Every added line is unneeded; only the code ones outside test files are tried.
@case("unneeded skips blank, comment, test and Markdown lines")
def _(t: Fixture) -> None:
    t.pr_base()
    text = "keep\n\n \t\n#c\n  # c\n\t// c\n /* c\nv=1 # set\n#[x]\n"
    t.write("lib.txt", text)
    for path in ("src/test_x.py", "src/a.test.js", "a b.md", "contests/c.txt"):
        t.write(path, "x\n")
    for path in ("core/tests/a.rs", "tests/b.txt", "README.md"):
        t.append(path, "x\n")
    (t.proj / "link").symlink_to("contests/c.txt")
    t.commit("skip")
    want = ["contests/c.txt:1: x", "lib.txt:8: v=1 # set", "lib.txt:9: #[x]"]
    t.assertNotEqual(prints(t, want, "grep -qx keep lib.txt"), 0)


# An executable file, staged and unstaged edits to one file, and an untracked file.
@case("unneeded restores the tree")
def _(t: Fixture) -> None:
    t.pr_base()
    t.write("lib.txt", "keep\n")
    t.script(t.proj / "run.sh", "a\n")
    t.commit("lib")
    t.append("run.sh", "b\n")
    t.write("staged.txt", "s\n")
    t.git("add", "staged.txt")
    t.append("staged.txt", "t\n")
    t.write("u.txt", "u\n")
    before = t.worktree()
    done = t.hook("unneeded", "grep -qx keep lib.txt")
    t.assertNotEqual(done.code, 0)
    t.assertIn("run.sh:2: b", lines(done.out))
    t.equal(t.worktree(), before)


# A UTF-8 locale meets Latin-1 bytes and a non-ASCII name; every line is still tried,
# through to the last file.
@case("unneeded: non-UTF-8 text file")
def _(t: Fixture) -> None:
    t.pr_base()
    t.write("latin.txt", "caf\udce9 x\n")
    t.write("caf\u00e9.txt", "y\n")
    t.write("z.txt", "last\n")
    t.commit("latin")
    done = t.hook("unneeded", "true", env={"LC_ALL": "en_US.UTF-8"})
    t.assertEqual(done.code, 1)
    want = ["caf\u00e9.txt:1: y", "latin.txt:1: caf\udce9 x", "z.txt:1: last"]
    t.equal(sorted(lines(done.out)), want)


# Only lib.txt's real and diff header text and b.txt's second moved2 are tried. The rest
# is binary, generated, vendored, a licence or moved unchanged within the diff, one
# added line per removed one.
@case(
    "unneeded: skips binary, json, Cargo.lock, supply-chain, LICENSES and moved lines",
)
def _(t: Fixture) -> None:
    t.pr_base()
    t.write("lib.txt", "moved1\nstay\n")
    t.write("a.txt", "moved2\nother\n")
    t.commit("main-lines")
    t.publish()
    t.write("lib.txt", "stay\nreal\nmoved1\n-- a/lib.txt\n")
    t.write("a.txt", "other\n")
    t.write("b.txt", "moved2\nmoved2\n")
    t.write("bin.dat", "bin\0ary\nbin\n")
    t.write("x.json", '{"a": 1}\n')
    t.write("Cargo.lock", 'name = "x"\n')
    t.write("supply-chain/audits.toml", "audit = 1\n")
    t.write("LICENSES/MIT.txt", "MIT text\n")
    t.commit("skip")
    ran, line = logged(t)
    want = ["b.txt:2: moved2", "lib.txt:2: real", "lib.txt:4: -- a/lib.txt"]
    prints(t, want, line)
    t.has_lines(ran, 4)


# A rerun tries b, recorded unneeded, C, changed since, and the added second a; not the
# first a, recorded needed.
@case("unneeded: a rerun tries only lines changed since")
def _(t: Fixture) -> None:
    t.pr_base()
    t.write("lib.txt", "a\nb\nc\n")
    t.commit("lib")
    seen = t.tmp / "seen"
    line = f"paste -s -d , lib.txt >>'{seen}'; grep -qx a lib.txt"
    prints(t, ["lib.txt:2: b", "lib.txt:3: c"], line)
    t.write("lib.txt", "a\nb\nC\na\n")
    t.write(seen, "")
    want = ["lib.txt:2: b", "lib.txt:3: C", "lib.txt:4: a"]
    t.assertEqual(prints(t, want, line), 1)
    t.equal(sorted(lines(read(seen))), sorted(["a,b,C,a", "a,C,a", "a,b,a", "a,b,C"]))
    # Unchanged: the first a, needed, and the second, not, keep their verdicts.
    t.write(seen, "")
    prints(t, want, line)
    t.assertEqual(read(seen), "")


# A Markdown-only diff: no line to try, so the failing command never runs.
@case("unneeded: with no line to try says so, exits 0 and never runs the command")
def _(t: Fixture) -> None:
    t.pr_base()
    t.append("README.md", "more\n")
    t.commit("docs")
    ran, line = logged(t, "false")
    done = t.hook("unneeded", line)
    t.assertEqual(done.code, 0, done.text)
    t.assertNotEqual(done.text, "")
    t.has_lines(ran, 0)


# b.txt is outside a.txt and sub.
@case("unneeded: tries no line outside the paths given")
def _(t: Fixture) -> None:
    t.pr_base()
    t.write("a.txt", "a\n")
    t.write("b.txt", "b\n")
    t.write("sub/c.txt", "c\n")
    t.commit("paths")
    want = ["a.txt:1: a", "sub/c.txt:1: c"]
    t.assertEqual(prints(t, want, "true", "a.txt", "sub"), 1)


@case("unneeded: tries no line in a .pyi file or under core/data/")
def _(t: Fixture) -> None:
    t.pr_base()
    t.write("pkg/x.pyi", "def f() -> int: ...\n")
    t.write("pkg/x.py", "v = 1\n")
    t.write("core/data/w.txt", "w 1\n")
    t.write("core/data/sub/w.txt", "w 2\n")
    t.commit("stubs")
    prints(t, ["pkg/x.py:1: v = 1"], "true")


# keep is needed, extra && more and fn a() are not; then only Markdown and comment lines
# change; then a rename, which counts, and a comment in the renamed one-line file, which
# does not; then a code file renamed to Markdown, which counts.
@case(
    "unneeded: after only Markdown and comment changes judges no line again and"
    " reprints the unneeded ones",
)
def _(t: Fixture) -> None:
    t.pr_base()
    t.write("lib.txt", "keep\nextra && more\n# c1\n")
    t.write("x.rs", "fn a() {}\n// note\n")
    t.commit("lib")
    ran, line = logged(t, "grep -qx keep lib.txt")
    want = ["lib.txt:2: extra && more", "x.rs:1: fn a() {}"]
    first = prints(t, want, line)
    t.append("README.md", "more\n")
    t.write("lib.txt", "keep\nextra && more\n# c2\n  # c3\n")
    t.write("x.rs", "fn a() {}\n// other\n/* c */\n")
    t.write(ran, "")
    t.assertEqual(prints(t, want, line), first)
    t.has_lines(ran, 0)
    t.git("mv", ".claude/mods/typecheck.py", "tests/c.txt")
    t.hook("unneeded", line)
    t.assertNotEqual(read(ran), "")
    t.append("tests/c.txt", "# c\n")
    t.write(ran, "")
    prints(t, want, line)
    t.has_lines(ran, 0)
    t.git("mv", "core/tests/a.rs", "core/tests/a.md")
    t.hook("unneeded", line)
    t.assertNotEqual(read(ran), "")


# An unchanged rerun runs nothing; a changed /// or //! line or a moved code line runs
# the command again.
@case("unneeded: runs the command again after a Rust doc comment changes")
def _(t: Fixture) -> None:
    t.pr_base()
    t.write("x.rs", "//! crate\n/// doc\nfn a() {}\n")
    t.write("core/tests/a.rs", "a\nc\nb\n")
    t.commit("doc")
    ran, line = logged(t)
    t.hook("unneeded", line)
    for docs in ("//! crate\n/// doc2\n", "//! crate2\n/// doc2\n"):
        t.write(ran, "")
        t.hook("unneeded", line)
        t.has_lines(ran, 0)
        t.write("x.rs", f"{docs}fn a() {{}}\n")
        t.hook("unneeded", line)
        t.assertNotEqual(read(ran), "")
    t.write("core/tests/a.rs", "c\na\nb\n")
    t.write(ran, "")
    t.hook("unneeded", line)
    t.assertNotEqual(read(ran), "")


# A changed binary file: extra is tried again, keep, recorded needed, is not. So too
# after a mode change made with a comment edit, and with another command on unchanged
# files.
@case("unneeded: runs the command again after a binary file changes")
def _(t: Fixture) -> None:
    t.pr_base()
    t.write("lib.txt", "keep\nextra\n")
    t.write("bin.dat", "a\0\n")
    t.commit("bin")
    ran, line = logged(t, "grep -qx keep lib.txt")
    t.hook("unneeded", line)
    t.write("bin.dat", "b\0\n")
    t.write(ran, "")
    prints(t, ["lib.txt:2: extra"], line)
    t.has_lines(ran, 2)
    (t.proj / "lib.txt").chmod(0o744)
    t.append("lib.txt", "# c\n")
    for each in (line, f"{line}; :"):
        t.write(ran, "")
        prints(t, ["lib.txt:2: extra"], each)
        t.has_lines(ran, 2)


OLD = '''"""Old module."""


def g():
    """Old.

    End.
    """
    return 1
'''
NEW = '''\
# c
"""Module doc.

More.
"""

X = """value
text
"""


class C:
    """Class doc."""


def f():
    """First line.

    Middle line.
    """
    return X
def h(): ...
"""After a one-line def."""
if X:
    """In an if."""
def k():
    """v""".strip()
'''
PYTHON = '''\
[ "$(grep -cxF '"""' pkg/new.py)" -eq 2 ] || exit 1
for l in 'X = """value' 'class C:' 'def f():' '    return X'; do
  grep -qxF -- "${l}" pkg/new.py || exit 1
done
'''


# Docstrings: module (multi-line, after a comment), class, function (multi-line) and a
# line added inside main's; X, strings after a one-line def or in an if, and one with
# code after it are values; z.py has no docstring.
@case("unneeded: skips Python docstrings and tries triple-quoted values")
def _(t: Fixture) -> None:
    t.pr_base()
    t.write("pkg/old.py", OLD)
    t.commit("old")
    t.publish()
    t.write("pkg/old.py", OLD.replace("    End.", "    Added.\n    End."))
    t.write("pkg/new.py", NEW)
    t.write("pkg/z.py", "Z = 1\n")
    t.commit("doc")
    ran, line = logged(t, PYTHON)
    want = [
        "pkg/new.py:22: def h(): ...",
        'pkg/new.py:23: """After a one-line def."""',
        "pkg/new.py:24: if X:",
        'pkg/new.py:25:     """In an if."""',
        "pkg/new.py:26: def k():",
        'pkg/new.py:27:     """v""".strip()',
        "pkg/new.py:8: text",
        "pkg/z.py:1: Z = 1",
    ]
    prints(t, want, line)
    t.has_lines(ran, 14)


# clippy for demo-pkg fails without #[must_use], with --broken (run first) always;
# anything else, fmt included, fails.
CARGO = """#!/bin/sh
case "$*" in
  *' --broken') exit 1 ;;
  'clippy '*'-p demo-pkg '*) grep -qxF '#[must_use]' demo/src/lib.rs ;;
  *) exit 1 ;;
esac
"""
RUST = """#!/bin/sh
cargo fmt --check
cargo clippy --locked -p demo-pkg --broken
cargo clippy --all-targets --locked -p demo-pkg -- -D warnings
cargo clippy --all-targets --locked -p other
"""


# ruff.sh, a formatter, fails without x=1; shell.sh, missing, always.
@case("unneeded: a line a lint requires is needed")
def _(t: Fixture) -> None:
    t.pr_base()
    package = '[package]\nname = "demo-pkg"\nversion = "0.1.0"\n'
    t.write("demo/Cargo.toml", package)
    t.write("ci/check/rust.sh", RUST)
    t.write("ci/check/ruff.sh", "grep -qx x=1 ci/licenses.sh\n")
    t.commit("crate")
    t.publish()
    t.script(t.bin / "cargo", CARGO)
    text = "#[must_use]\npub fn a() -> u8 { 1 }\npub fn b() -> u8 { 2 }\n"
    t.write("demo/src/lib.rs", text)
    t.write("ci/licenses.sh", "x=1\n")
    t.write("z.rs", "fn z() {}\n")
    t.commit("lib")
    want = [
        "ci/licenses.sh:1: x=1",
        "demo/src/lib.rs:3: pub fn b() -> u8 { 2 }",
        "z.rs:1: fn z() {}",
    ]
    prints(t, want, 'grep -q "fn a" demo/src/lib.rs')
    # A real lint: without export X, shellcheck reports X unused (SC2034).
    lint_base(t)
    t.write("tools/e.sh", "#!/bin/sh\nX=1\nexport X\necho hi\n")
    t.commit("shell")
    prints(t, ["tools/e.sh:4: echo hi"], "grep -qx X=1 tools/e.sh")


# Passes run.sh, m.rs and m.ts as they are or with one line as `allow` gives it; `seen`
# gets each changed line.
JUDGE = """\
o=$(dirname "$0")
echo >>"${o}/runs"
diff "${o}/sh.0" run.sh | sed -n 's/^> //p' >>"${o}/seen"
diff "${o}/rs.0" m.rs | sed -n 's/^> //p' >>"${o}/seen"
diff "${o}/ts.0" m.ts | sed -n 's/^> //p' >>"${o}/seen"
ok() {
  for f in "${o}/$1".*; do
    if cmp -s "${f}" "$2"; then return 0; fi
  done
  return 1
}
ok sh run.sh && ok rs m.rs && ok ts m.ts
"""
SHELL = r"""#!/bin/sh
[ -f a ] && [ -f b ]
cd d || exit 1
grep -Eq 'red|blue' f
case $1 in
  start|stop) echo go ;;
esac
ls | wc -l
cd d || exit 1
printf '%s|%s\n' a b
echo x # a && b
echo "it's" && echo 'x || y'
echo "a\" && b"
echo 'a\' && b
x='a && b
true && true
if [ -f a ] && [ -f b ]; then :; fi
[ -f e ]&&[ -f g ]
  && [ -f h ]
grep -Pq '(?:x|y)z' f
grep -Eq '[a|b]|c' f
sed -E 's/d|e/f/' f
grep -Eq 'g)|h' f
grep -Eq 'i|j\' f
grep -Eq 'k|l
a=1 && b=2
[ -f m ] && [ -f n ]; [ -f p ] || [ -f q ]
awk '{ print $1 | "sort" }' f
grep -Eq 'r\|s|t' f
grep -Eq '[^]|]|v' f
[ -f r ] || [ -f s ] && [ -f t ]
[ $# -gt 0 ] && [ -f a ]
grep -Eq '(a/b|c)' f
[ -f a ] && { b; } || c
"""
RUST_LINES = r"""fn f(a: bool, b: bool, c: u8) -> bool {
    let x = a || b;
    match c {
        1 | 2 => x,
        _ => false,
    }
}
    let g = || a && b;
    if let Some(y) = o && y > 0 {}
        3 if a || b => x,
    let y = (a || b) && c;
    if a && b {
    if f(a) && g(b,
    let s = r#"a" || b"# || c;
    let t = r#"a && b
        '|' | 'x' => x,
    let v = a || b; // c && d
    }) || b
    let w = if a && b { c } else { d };
    let k = v.iter().any(|y| y == a || y == b);
    let z = a == b || c != d;
        Some(1 | 2) => x,
        5 | 6 if a => x,
        7 | 8 => f(x)),
    a | b)
    let w = if a || b { c } else { d } || e;
    let q = a || b && c;
    let r: &'a u8 = if a && b { x } else { y };
(a || b) && c)
    let u = a &&(b || c);
"""
# Not split: a | before => outside Rust.
SCRIPT = "const f = (x: number): A | B => x;\n"
# Each line as each operand left out alone gives it, worked out by hand.
LEFT = r"""[ -f a ]
[ -f b ]
exit 1
cd d
grep -Eq 'blue' f
grep -Eq 'red' f
  stop) echo go ;;
  start) echo go ;;
echo 'x || y'
echo "it's"
b
echo 'a\'
true
if [ -f b ]; then :; fi
if [ -f a ]; then :; fi
[ -f g ]
[ -f e ]
grep -Pq '(?:y)z' f
grep -Pq '(?:x)z' f
grep -Eq 'c' f
grep -Eq '[a|b]' f
sed -E 's/e/f/' f
sed -E 's/d/f/' f
grep -Eq 'j\' f
grep -Eq 'i' f
b=2
a=1
[ -f n ]; [ -f p ] || [ -f q ]
[ -f m ]; [ -f p ] || [ -f q ]
[ -f m ] && [ -f n ]; [ -f q ]
[ -f m ] && [ -f n ]; [ -f p ]
grep -Eq 't' f
grep -Eq 'r\|s' f
grep -Eq 'v' f
grep -Eq '[^]|]' f
[ -f s ] && [ -f t ]
[ -f r ] && [ -f t ]
[ -f r ] || [ -f s ]
[ $# -gt 0 ]
grep -Eq '(c)' f
grep -Eq '(a/b)' f
{ b; } || c
[ -f a ] || c
[ -f a ] && { b; }
    let x = b;
    let x = a;
        2 => x,
        1 => x,
    let g = || b;
    let g = || a;
    if y > 0 {}
    if let Some(y) = o {}
        3 if b => x,
        3 if a => x,
    let y = (b) && c;
    let y = (a) && c;
    let y = c;
    let y = (a || b);
    if b {
    if a {
    let s = c;
    let s = r#"a" || b"#;
        'x' => x,
        '|' => x,
    let v = b; // c && d
    let v = a; // c && d
    let w = if b { c } else { d };
    let w = if a { c } else { d };
    let k = v.iter().any(|y| y == b);
    let k = v.iter().any(|y| y == a);
    let z = c != d;
    let z = a == b;
        Some(2) => x,
        Some(1) => x,
        6 if a => x,
        5 if a => x,
        8 => f(x)),
        7 => f(x)),
    let w = if b { c } else { d } || e;
    let w = if a { c } else { d } || e;
    let r: &'a u8 = if b { x } else { y };
    let r: &'a u8 = if a { x } else { y };
(b) && c)
(a) && c)
c)
(a || b))
    let u = a &&(c);
    let u = a &&(b);
    let u = (b || c);
    let u = a;
"""
# The operands whose absence `allow` lets pass.
FOUND = [
    "m.rs:2: operand b:     let x = a || b;",
    "m.rs:4: operand 2:         1 | 2 => x,",
    "run.sh:16: operand true: true && true",
    "run.sh:2: operand [ -f a ]: [ -f a ] && [ -f b ]",
    "run.sh:4: operand blue: grep -Eq 'red|blue' f",
    "run.sh:6: operand stop:   start|stop) echo go ;;",
    "run.sh:9: operand exit 1: cd d || exit 1",
]


def allow(t: Fixture, name: str, file: str, changes: dict[int, str]) -> None:
    """Let the judge pass `file` as it is now or with one of the lines changed."""
    ops = t.tmp / "ops"
    text = lines(read(t.proj / file))
    for old in ops.glob(f"{name}.*"):
        old.unlink()
    t.write(ops / f"{name}.0", read(t.proj / file))
    for number, line in changes.items():
        new = [*text[: number - 1], line, *text[number:]]
        t.write(ops / f"{name}.{number}", "".join(f"{each}\n" for each in new))


def allow_shell(t: Fixture, second: str) -> None:
    """Let the judge pass run.sh, its line 2 reading `second` among the changes."""
    changes = {
        2: second,
        4: "grep -Eq 'red' f",
        6: "  start) echo go ;;",
        8: "ls",
        9: "cd d",
        16: "true",
    }
    allow(t, "sh", "run.sh", changes)


@case(
    "unneeded: tries each operand left out alone",
    "unneeded: does not try a judged operand again",
)
def _(t: Fixture) -> None:
    t.pr_base()
    t.write("run.sh", SHELL)
    t.write("m.rs", RUST_LINES)
    t.write("m.ts", SCRIPT)
    t.commit("ops")
    ops = t.tmp / "ops"
    t.write(ops / "judge.sh", JUDGE)
    allow_shell(t, "[ -f b ]")
    allow(t, "rs", "m.rs", {2: "    let x = a;", 4: "        1 => x,"})
    allow(t, "ts", "m.ts", {})
    line = f"sh '{ops / 'judge.sh'}'"
    prints(t, FOUND, line)
    t.equal(sorted(set(lines(read(ops / "seen")))), sorted(lines(LEFT)))
    # The same files again, then run.sh's line 2 changed.
    t.write(ops / "runs", "")
    prints(t, FOUND, line)
    t.has_lines(ops / "runs", 0)
    t.write("run.sh", SHELL.replace("[ -f a ] && [ -f b ]", "[ -f a ] && [ -f c ]", 1))
    allow_shell(t, "[ -f c ]")
    t.write(ops / "seen", "")
    prints(t, [each.replace("&& [ -f b ]", "&& [ -f c ]") for each in FOUND], line)
    seen = lines(read(ops / "seen"))
    t.assertIn("[ -f a ]", seen)
    t.assertIn("[ -f c ]", seen)
    # Needed operands of unchanged lines are not tried again.
    for needed in (
        "exit 1",
        "grep -Eq 'blue' f",
        "  stop) echo go ;;",
        "    let x = b;",
        "        2 => x,",
    ):
        t.assertNotIn(needed, seen)
