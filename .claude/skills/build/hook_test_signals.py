"""`unneeded`: signals, limits and time."""

import contextlib
import os
import pathlib
import shutil
import sys
import time
from collections.abc import Iterator

from hook_test_base import Fixture, Run, alive, case, kill, lines, read

# A shell cannot trap a signal ignored at its start (POSIX trap), as CI ignores INT.
DEFAULT = "HUP INT PIPE TERM"

# Exits 0 if process argv[1] sleeps (ps state S, or I: macOS, over 20 s) or is gone, 1
# if not, 2 if that cannot be told. Where ps cannot run (setuid: not under CI's macOS
# sandbox), on macOS by the count of its running threads (proc_taskinfo).
NAPPING = """
import ctypes, errno, subprocess, sys
pid = sys.argv[1]
try:
    ps = subprocess.run(["ps", "-o", "stat=", "-p", pid], capture_output=True)
except OSError:
    if sys.platform != "darwin":
        sys.exit(2)
    library = ctypes.CDLL(None, use_errno=True)
    info = ctypes.create_string_buffer(96)
    if library.proc_pidinfo(int(pid), 4, ctypes.c_uint64(0), info, 96) > 0:
        sys.exit(1 if any(info.raw[88:92]) else 0)
    sys.exit(0 if ctypes.get_errno() == errno.ESRCH else 2)
sys.exit(1 if ps.returncode == 0 and ps.stdout[:1] not in b"SI" else 0)
"""

# TERMs the hook just after it started the first process whose command matches, before
# it has that process's PID, and records in a file that the moment came.
AT = """
import os, pathlib, re, signal, subprocess, time
pid, came = pathlib.Path({pid!r}), pathlib.Path({came!r})
start = subprocess.Popen.__init__
def init(self, args, *more, **how):
    start(self, args, *more, **how)
    line = args if isinstance(args, str) else " ".join(map(os.fsdecode, args))
    if pid.exists() and not came.exists() and re.search({command!r}, line):
        came.touch()
        os.kill(int(pid.read_text()), signal.SIGTERM)
        time.sleep(1)
subprocess.Popen.__init__ = init
"""
TRIAL = "true trial"
# As the lines are picked, as the first trial starts, as the lines to try are known.
MOMENTS = {
    "pick": (
        "# at pick: `git diff` runs through subprocess once unneeded.pid is written",
        r"\bgit\b.* diff\b",
    ),
    "trial": (
        "# at trial: a trial runs through subprocess, CMD in its arguments",
        TRIAL,
    ),
    "copy": (
        "# at copy: `git archive` runs through subprocess, the lines to try counted",
        r"\bgit\b.* archive\b",
    ),
}

ONE = """# one worker: the number of workers comes from os.cpu_count()
import os
os.cpu_count = lambda: 1
"""

# HUPs the hook at both moments, and records in a file each that they came.
CLEAN_UP = """# at clean-up: the trials over, the status settled and signals not yet \
ignored, the run reads each trial's PID file by pathlib's read_bytes, as nothing else \
does; then it removes unneeded.pid by os or pathlib
import functools, os, pathlib, signal
listed, file = map(pathlib.Path, ({listed!r}, {file!r}))
hook = os.getpid()
def hang_up(came):
    came.touch()
    os.kill(hook, signal.SIGHUP)
def before(call, wanted, came):
    @functools.wraps(call)
    def noticed(path, *more, **how):
        if not came.exists() and wanted(path):
            hang_up(came)
        return call(path, *more, **how)
    return noticed
def is_pid(path):
    return os.path.basename(os.fsdecode(path)) == "unneeded.pid"
def is_listed(path):
    return path.name.startswith("p.")
pathlib.Path.read_bytes = before(pathlib.Path.read_bytes, is_listed, listed)
os.unlink = before(os.unlink, is_pid, file)
os.remove = before(os.remove, is_pid, file)
"""

TWO = """# two workers: the number of workers comes from os.cpu_count()
import os
os.cpu_count = lambda: 2
"""

# TERMs a worker as fork(2) returns in it, before Python knows of the new process, as a
# signal to the run just then has it do. By C alone: a Python function would handle it.
AT_FORK = """
import ctypes, functools, signal
libc = ctypes.PyDLL(None)
term = functools.partial(libc["raise"], int(signal.SIGTERM))
in_worker = ctypes.CFUNCTYPE(None)(term)
# glibc has pthread_atfork only as this.
name = "pthread_atfork" if hasattr(libc, "pthread_atfork") else "__register_atfork"
libc[name](None, None, in_worker, None)
"""

# TERMs a worker as the subprocess module takes the lock it waits for a trial under.
# Taking it again would wait forever: exits 99 instead, once it has said so.
IN_WAIT = """
import os, pathlib, signal, subprocess
run, came = os.getpid(), pathlib.Path({came!r})
start = subprocess.Popen.__init__
class Lock:
    def __init__(self, lock):
        self.lock = lock
    def acquire(self, blocking=True):
        if blocking and self.lock.locked():
            os.write(2, b"deadlock\\n")
            os.killpg(self.pid, signal.SIGKILL)
            os._exit(99)
        got = self.lock.acquire(blocking)
        if got and os.getpid() != run and not came.exists():
            came.touch()
            os.kill(os.getpid(), signal.SIGTERM)
        return got
    def __enter__(self):
        return self.acquire()
    def release(self):
        self.lock.release()
    def __exit__(self, *_):
        self.release()
def init(self, *more, **how):
    start(self, *more, **how)
    self._waitpid_lock = Lock(self._waitpid_lock)
    self._waitpid_lock.pid = self.pid
subprocess.Popen.__init__ = init
"""

# Joins process group argv[1], says so in file argv[2] and sleeps.
JOIN = """
import os, pathlib, sys
os.setpgid(0, int(sys.argv[1]))
pathlib.Path(sys.argv[2]).touch()
os.execvp("sleep", ["sleep", "120"])
"""


def lib(t: Fixture, text: str) -> None:
    """Start a branch that adds lib.txt."""
    t.pr_base()
    t.write("lib.txt", text)
    t.commit("lib")


def counts(t: Fixture, text: str, count: int) -> None:
    """Assert that a line of `text` holds the number `count`."""
    t.matches(text, rf"(^|[^0-9]){count}([^0-9]|$)")


def recorded_pid(t: Fixture) -> pathlib.Path:
    """Return the file holding the run's PID."""
    return t.dir / "unneeded.pid"


def signal_run(t: Fixture, name: str) -> str:
    """Return shell code that sends the run signal `name`."""
    return f"kill -s {name} \"$(cat '{recorded_pid(t)}')\""


def ended_early(t: Fixture, done: Run) -> Run:
    """Assert that a signal ended the run and that it cleaned up."""
    t.assertGreater(done.code, 128, done.text)
    t.assertFalse(recorded_pid(t).exists())
    return done


def hold(t: Fixture) -> str:
    """Return shell code that waits for the file `ended`; after 60 s makes `capped`."""
    ended = t.tmp / "ended"
    return (
        f"w=0; until [ -e '{ended}' ] || [ $w -ge 600 ]; do sleep 0.1; w=$((w + 1));"
        f" done; [ -e '{ended}' ] || : >'{t.tmp / 'capped'}'"
    )


def napping(t: Fixture) -> tuple[str, str]:
    """Return the command that tells whether the process named after it sleeps."""
    script = t.tmp / "napping.py"
    if not script.exists():
        t.write(script, NAPPING)
    return sys.executable, str(script)


def asleep(t: Fixture, pid: int) -> None:
    """Wait until `pid` sleeps or is gone."""

    def sleeps() -> bool:
        code = t.call(*napping(t), str(pid)).code
        t.assertIn(code, (0, 1), "the probe fails")
        return code == 0

    t.until(sleeps, f"{pid} sleeps")


@contextlib.contextmanager
def killing(*paths: pathlib.Path) -> Iterator[None]:
    """Kill the processes that the files name at the end."""
    try:
        yield
    finally:
        for path in paths:
            if path.exists() and read(path).strip():
                kill(int(read(path)), "KILL")


def until_gone(t: Fixture, path: pathlib.Path) -> None:
    """Wait until the process that `path` names has ended."""
    pid = int(read(path))
    t.until(lambda: not alive(pid), f"{path.name} ends")


# Once extra is removed, the test command signals the hook and fails after 5 seconds.
@case("unneeded restores the tree when interrupted")
def _(t: Fixture) -> None:
    lib(t, "keep\nextra\n")
    before = t.worktree()
    pid, termed = t.tmp / "pid", t.tmp / "termed"
    for name in DEFAULT.split():
        pid.unlink(missing_ok=True)
        send = signal_run(t, name)
        line = f"echo $$ >'{pid}'; {send}; sleep 5; exit 1"
        line = f"if ! grep -qx extra lib.txt; then {line}; fi"
        ended_early(t, t.hook("unneeded", line, signals=DEFAULT))
        t.assertFalse(alive(int(read(pid))))
        t.equal(t.worktree(), before)
        # The hook's TERM to the test command answers, after a pause the hook waits out,
        # with a second signal.
        termed.unlink(missing_ok=True)
        again = f'sleep 0.5; : >"{termed}"; kill -s {name} $h; exit 1'
        line = f"h=$(cat '{recorded_pid(t)}'); trap '{again}' TERM; kill -s {name} $h"
        line = f"if ! grep -qx extra lib.txt; then {line}; sleep 5 & wait; fi"
        ended_early(t, t.hook("unneeded", line, signals=DEFAULT))
        t.assertTrue(termed.exists())
        t.equal(t.worktree(), before)


def verdicts(t: Fixture) -> list[str]:
    """Run the checks, which must pass; return the results' lines."""
    t.check(0)
    found = [
        line
        for line in lines(read(t.results))
        if line.startswith(("pass ", "fail ", "tree "))
    ]
    t.assertTrue(found)
    return found


# While the test command waits on `go`, the working tree is as before and check records
# what it did before.
@case("unneeded: leaves git status, the working tree and a concurrent check alone")
def _(t: Fixture) -> None:
    lib(t, "keep\nextra\n")
    t.append(t.state, "check: grep -qx extra lib.txt\n")
    want = verdicts(t)
    before = t.worktree()
    started, go = t.tmp / "started", t.tmp / "go"
    wait = f"until [ -e '{go}' ] || [ $w -ge 600 ]; do sleep 0.1; w=$((w + 1)); done"
    line = f"if ! grep -qx extra lib.txt; then : >'{started}'\nw=0; {wait}; fi"
    running = t.start_hook("unneeded", line)
    t.until_file(started)
    t.equal(t.worktree(), before)
    t.equal(verdicts(t), want)
    go.touch()
    running.wait()


# Over the limit, the test command's child that ignores TERM ends too. Alone: under load
# another line's trial could take over a second.
@case("unneeded: a line over the time limit is needed and the run goes on", alone=True)
def _(t: Fixture) -> None:
    lib(t, "a\nslow\nc\n")
    deaf = t.tmp / "deaf"
    child = f"(trap '' TERM; exec sleep 120) & echo $! >'{deaf}'; wait"
    line = f"grep -qx slow lib.txt || {{ {child}; }}"
    with killing(deaf):
        done = t.hook("unneeded", line, env={"UNNEEDED_LIMIT": "1"})
        t.equal(sorted(lines(done.out)), ["lib.txt:1: a", "lib.txt:3: c"])
        t.assertEqual(done.err, "")
        until_gone(t, deaf)


# The hook leads a process group that also holds an unrelated sleep. TERM to its
# recorded PID ends the test command and its children, one ignoring TERM, but not that
# sleep.
@case("unneeded: stopping by recorded PID ends only its commands")
def _(t: Fixture) -> None:
    lib(t, "keep\nextra\n")
    command, child, deaf = (t.tmp / name for name in ("command", "child", "deaf"))
    line = (
        f"sleep 120 & echo $! >'{child}'"
        f"\n(trap '' TERM; exec sleep 120) & echo $! >'{deaf}'"
        f"\necho $$ >'{command}.new'; mv '{command}.new' '{command}'; wait"
    )
    line = f"if ! grep -qx extra lib.txt; then {line}; fi"
    with killing(child, deaf):
        hook = t.start_hook("unneeded", line, group=True)
        joined = t.tmp / "joined"
        other = t.start(sys.executable, "-c", JOIN, str(hook.pid), str(joined))
        t.until_file(joined)
        t.until_file(command)
        kill(int(read(recorded_pid(t))), "TERM")
        for path in (command, child, deaf):
            until_gone(t, path)
        t.assertIsNone(other.process.poll())
        hook.wait()


def each_trial_ends_it(t: Fixture) -> None:
    """Let each trial TERM the hook before a line is judged: all 7 stay untried."""
    lib(t, "l1\nl2\nl3\nl4\nl5\nl6\nl7\n")
    line = f"{signal_run(t, 'TERM')}; {hold(t)}; exit 1"
    line = f'[ "$(grep -c . lib.txt)" -eq 7 ] || {{ {line}; }}'
    done = ended_early(t, t.hook("unneeded", line, signals=DEFAULT))
    (t.tmp / "ended").touch()
    counts(t, done.text, 7)


def ended_at_moments(t: Fixture) -> None:
    """TERM the hook at each of `MOMENTS`; at the last all 3 lines stay untried."""
    t.pr_base()
    t.write("lib.sh", "a && b\nc\nd\n")
    t.commit("lib")
    text = ""
    for moment, (first, command) in MOMENTS.items():
        came = t.tmp / f"came.{moment}"
        rest = AT.format(pid=str(recorded_pid(t)), came=str(came), command=command)
        done = t.hook("unneeded", TRIAL, preamble=first + rest, signals=DEFAULT)
        t.assertTrue(came.exists(), f"{moment} never came: {done.text}")
        text = ended_early(t, done).text
    counts(t, text, 3)


def line_missing_in_copy(t: Fixture) -> None:
    """Leave a line its copy lacks (export-ignore) untried, which fails the run.

    The one worker goes on to keep.
    """
    t.pr_base()
    t.write("lib.txt", "keep\n")
    t.write("gone.txt", "g\n")
    t.commit("lib")
    t.append(".git/info/attributes", "gone.txt export-ignore\n")
    ran = t.tmp / "ran"
    line = f"echo >>'{ran}'; grep -qx keep lib.txt"
    done = t.hook("unneeded", line, preamble=ONE)
    t.assertEqual((done.code, done.out), (1, ""), done.err)
    t.has_lines(ran, 2)
    counts(t, done.err, 1)


def recorded_as_found(t: Fixture) -> None:
    """Judge b by a command that waits until the record holds a's verdict."""
    lib(t, "a\nb\n")
    has = f"grep -q '^needed.lib.txt.a$' '{t.dir / 'unneeded'}'"
    wait = f"until {has} || [ $w -ge 600 ]; do sleep 0.1; w=$((w + 1)); done"
    line = f"grep -qx b lib.txt || {{ w=0; {wait}; ! {has}; }} && grep -qx a lib.txt"
    done = t.hook("unneeded", line)
    t.assertEqual((done.code, done.out), (0, ""), done.err)


def ended_between_operands(t: Fixture) -> None:
    """End it after one operand, stderr closed; a rerun prints that operand once."""
    lib(t, "x && y\n")
    once, ended = t.tmp / "once", t.tmp / "ended"
    ended.unlink()
    line = f"[ ! -e '{once}' ] && : >'{once}' && {signal_run(t, 'TERM')}"
    line = f"grep -q x lib.txt && {line} && {{ {hold(t)}; }}"
    line = f"grep -q y lib.txt || {{ {line}; exit 1; }}"
    ended_early(t, t.hook("unneeded", line, signals=DEFAULT, closed="2"))
    ended.touch()
    done = t.hook("unneeded", line)
    t.equal(lines(done.out), ["lib.txt:1: operand x: x && y"])


def started_with_term_ignored(t: Fixture) -> None:
    """HUP a run whose trial ignores TERM until it ends; the trial records nothing."""
    started, file = t.tmp / "started", recorded_pid(t)
    line = f"grep -qx l1 lib.txt || {{ : >'{started}'; sleep 30; exit 1; }}"
    hook = t.start_hook("unneeded", line, signals="HUP INT PIPE", ignored="TERM")
    t.until_file(started)
    pid = int(read(file))

    def ended() -> bool:
        if not file.exists():
            return True
        kill(pid, "HUP")
        time.sleep(0.2)
        return False

    t.until(ended, "the run ends")
    done = hook.wait()
    t.assertEqual(done.code, 129, done.text)
    t.assertFalse(file.exists())
    record = t.dir / "unneeded"
    t.lacks(read(record) if record.exists() else "", "^needed")
    counts(t, done.err, 1)


def second_signal_kills(t: Fixture) -> None:
    """TERM the run again once it waits on a trial that outlasts the first TERM.

    That kills the trial, and stderr holds only the count.
    """
    started, termed = t.tmp / "started", t.tmp / "termed"
    started.unlink()
    python, script = napping(t)
    trap = (
        f'until "{python}" "{script}" $PPID; do [ $? -eq 1 ]'
        f' || {{ : >"{t.tmp / "capped"}"; break; }}; sleep 0.1; done; : >"{termed}"'
    )
    line = f"(trap '' TERM; exec sleep 30) & : >'{started}'; wait $!; wait $!; exit 1"
    line = f"grep -qx l1 lib.txt || {{ trap '{trap}' TERM; {line}; }}"
    hook = t.start_hook("unneeded", line, signals=DEFAULT)
    t.until_file(started)
    pid = int(read(recorded_pid(t)))
    kill(pid, "TERM")
    t.until_file(termed)
    kill(pid, "TERM")
    done = hook.wait()
    t.assertEqual((done.code, len(lines(done.err))), (143, 1), done.text)


def worker_signalled(t: Fixture) -> None:
    """TERM a worker, then, once it waits on its trial, the run.

    So one TERM to the group may arrive. The trial's TERM handler still ends. Where the
    worker is the run itself, that signal was the run's: a second one would kill.
    """
    names = ("started", "got", "ended", "termed", "worker")
    started, got, ended, termed, worker = (t.tmp / name for name in names)
    for path in (started, ended, termed):
        path.unlink()
    line = f"t() {{ : >'{got}'; {hold(t)}; : >'{termed}'; exit 1; }}; trap t TERM"
    line = f"{line}; echo $PPID >'{worker}'; : >'{started}'; sleep 30 & wait; exit 1"
    line = f"grep -qx l1 lib.txt || {{ {line}; }}"
    hook = t.start_hook("unneeded", line, signals=DEFAULT)
    t.until_file(started)
    run, parent = int(read(recorded_pid(t))), int(read(worker))
    kill(parent, "TERM")
    t.until_file(got)
    asleep(t, parent)
    if parent != run:
        kill(run, "TERM")
    asleep(t, run)
    asleep(t, parent)
    ended.touch()
    hook.wait()
    t.assertTrue(termed.exists())


def hung_up_at_clean_up(t: Fixture) -> None:
    """HUP a finished run as it cleans up: it still does, its status kept."""
    lib(t, "keep\n")
    listed, file = (t.tmp / name for name in ("came.listed", "came.pid"))
    preamble = CLEAN_UP.format(listed=str(listed), file=str(file))
    line = "grep -qx keep lib.txt"
    done = t.hook("unneeded", line, preamble=preamble, signals=DEFAULT)
    t.assertEqual((done.code, done.err), (0, ""), done.out)
    t.equal((listed.exists(), file.exists()), (True, True))
    t.assertFalse(recorded_pid(t).exists())


@case("unneeded: a run ended early does not count and prints the lines left untried")
def _(t: Fixture) -> None:
    each_trial_ends_it(t)
    ended_at_moments(t)
    line_missing_in_copy(t)
    recorded_as_found(t)
    ended_between_operands(t)
    lib(t, "l1\n")
    started_with_term_ignored(t)
    second_signal_kills(t)
    worker_signalled(t)
    hung_up_at_clean_up(t)
    t.assertFalse((t.tmp / "capped").exists())


# A slow cp, still copying once the hook has the signal.
@case("unneeded: a signal as a copy starts leaves none")
def _(t: Fixture) -> None:
    lib(t, "a\nb\n")
    copied, came, temporary = (t.tmp / name for name in ("copied", "came", "temporary"))
    temporary.mkdir()
    real = shutil.which("cp")
    text = f"#!/bin/sh\nsleep 0.5\n'{real}' \"$@\"\n: >'{copied}'\n"
    t.script(t.bin / "cp", text)
    at = AT.format(pid=str(recorded_pid(t)), came=str(came), command="^cp ")
    env = {"TMPDIR": str(temporary)}
    done = t.hook("unneeded", "true", preamble=TWO + at, env=env, signals=DEFAULT)
    t.assertTrue(copied.exists(), done.text)
    t.assertEqual(ended_early(t, done).code, 143)
    t.equal(list(temporary.iterdir()), [])
    counts(t, done.err, 2)


@case("unneeded: a worker signalled as it starts tries no line")
def _(t: Fixture) -> None:
    lib(t, "a\nb\n")
    ran = t.tmp / "ran"
    done = t.hook("unneeded", f"echo >>'{ran}'", preamble=ONE + AT_FORK)
    t.assertEqual((done.code, done.out), (1, ""), done.err)
    counts(t, done.err, 2)
    t.has_lines(ran, 1)


@case("unneeded: a worker signalled as it waits ends")
def _(t: Fixture) -> None:
    lib(t, "a\nb\n")
    came = t.tmp / "came"
    line = "grep -qx a lib.txt || exec sleep 30"
    done = t.hook("unneeded", line, preamble=ONE + IN_WAIT.format(came=str(came)))
    t.assertTrue(came.exists())
    t.lacks(done.err, "deadlock")
    t.assertEqual((done.code, done.out), (1, ""), done.err)
    counts(t, done.err, 2)


# One line at a time takes over 64 s; the limit holds from 4 processors on.
CPUS = 4


@case("unneeded: judges 32 lines of a 2 s command within 30 s", alone=True)
def _(t: Fixture) -> None:
    lib(t, "".join(f"k{i:02}\nx{i:02}\n" for i in range(1, 17)))
    ran = t.tmp / "ran"
    line = f"echo >>'{ran}'; sleep 2; [ \"$(grep -c '^k' lib.txt)\" -eq 16 ]"
    start = time.monotonic()
    done = t.hook("unneeded", line)
    took = time.monotonic() - start
    t.assertEqual(done.code, 1, done.err)
    want = [f"lib.txt:{2 * i}: x{i:02}" for i in range(1, 17)]
    t.equal(sorted(lines(done.out)), sorted(want))
    t.has_lines(ran, 33)
    if (os.cpu_count() or 1) >= CPUS:
        t.assertLessEqual(took, 30)
