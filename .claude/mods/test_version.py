"""Tests of `version.py`, each on a repository of its own."""

import json
import pathlib
import subprocess
import sys
import tempfile
import unittest
from collections.abc import Callable

SCRIPT = pathlib.Path(__file__).resolve().with_name("version.py")


def write(path: pathlib.Path, value: object) -> None:
    """Write `value` as JSON, a member per line."""
    path.write_text(f"{json.dumps(value, indent=2)}\n")


class Repository:
    """Its main has plugin orbit 1.0.0; a work branch is checked out."""

    def __init__(self, root: pathlib.Path) -> None:
        """Make it in `root`."""
        self.root = root
        self.orbit = root / ".claude" / "mods" / "orbit"
        self.git("init", "-q", "-b", "main")
        self.git("config", "user.name", "test")
        self.git("config", "user.email", "test@example.test")
        (root / ".gitignore").write_text("*.log\n")
        (root / "README.md").write_text("readme\n")
        self.marketplace("orbit")
        self.manifest("orbit", "1.0.0")
        (self.orbit / "index.js").write_text("one\n")
        self.commit()
        self.git("checkout", "-q", "-b", "work")

    def run(self, *command: str) -> subprocess.CompletedProcess[str]:
        """Run `command` in the repository."""
        return subprocess.run(  # noqa: S603 arguments are this test's
            command, cwd=self.root, capture_output=True, text=True, check=False
        )

    def git(self, *args: str) -> None:
        """Run git, which must pass."""
        self.run("git", "-c", "commit.gpgsign=false", *args).check_returncode()

    def commit(self) -> None:
        """Commit every file."""
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "change")

    def manifest(self, name: str, version: str) -> None:
        """Write the plugin's manifest."""
        path = self.root / ".claude" / "mods" / name / ".claude-plugin" / "plugin.json"
        path.parent.mkdir(parents=True, exist_ok=True)
        write(path, {"name": name, "version": version})

    def marketplace(self, *names: str) -> None:
        """List those plugins."""
        path = self.root / ".claude-plugin" / "marketplace.json"
        path.parent.mkdir(exist_ok=True)
        plugins = [{"name": name, "source": f"./.claude/mods/{name}"} for name in names]
        write(path, {"name": "test", "plugins": plugins})


Change = Callable[[Repository], None]


def nothing(_: Repository) -> None:
    """Change nothing."""


def changed(repository: Repository) -> None:
    """Commit a changed file."""
    uncommitted(repository)
    repository.commit()


def raised(repository: Repository) -> None:
    """Commit a changed file and a raised version."""
    uncommitted(repository)
    repository.manifest("orbit", "1.1.0")
    repository.commit()


def uncommitted(repository: Repository) -> None:
    """Change a file."""
    (repository.orbit / "index.js").write_text("two\n")


def untracked(repository: Repository) -> None:
    """Add a file."""
    (repository.orbit / "new.js").write_text("new\n")


def ignored(repository: Repository) -> None:
    """Add an ignored file."""
    (repository.orbit / "debug.log").write_text("noise\n")


def another(repository: Repository) -> None:
    """Commit a new plugin."""
    repository.marketplace("orbit", "pane")
    repository.manifest("pane", "0.1.0")
    pane = repository.root / ".claude" / "mods" / "pane"
    (pane / "index.js").write_text("pane\n")
    repository.commit()


def outside(repository: Repository) -> None:
    """Commit a change outside the plugin."""
    (repository.root / "README.md").write_text("changed\n")
    repository.commit()


# Name, change, base and exit status.
CASES: tuple[tuple[str, Change, str, int], ...] = (
    ("unchanged plugin passes", nothing, "main", 0),
    ("changed file with same version fails", changed, "main", 1),
    ("changed file with raised version passes", raised, "main", 0),
    ("uncommitted change with same version fails", uncommitted, "main", 1),
    ("untracked file with same version fails", untracked, "main", 1),
    ("ignored file does not count", ignored, "main", 0),
    ("plugin new since base passes", another, "main", 0),
    ("change outside the plugin passes", outside, "main", 0),
    ("missing base fails", nothing, "nosuchref", 1),
)


def judge(name: str, change: Change, base: str, code: int) -> unittest.TestCase:
    """Return a test, its id `name`, that version.py exits `code` after `change`."""

    def test() -> None:
        with tempfile.TemporaryDirectory() as root:
            repository = Repository(pathlib.Path(root))
            change(repository)
            done = repository.run(sys.executable, str(SCRIPT), base)
        case.assertEqual(done.returncode, code, done.stderr)

    test.__name__ = name
    case = unittest.FunctionTestCase(test)
    return case


def load_tests(
    _loader: unittest.TestLoader,
    _tests: unittest.TestSuite,
    _pattern: str | None,
) -> unittest.TestSuite:
    """Return the cases, as unittest asks for them."""
    return unittest.TestSuite(judge(*case) for case in CASES)
