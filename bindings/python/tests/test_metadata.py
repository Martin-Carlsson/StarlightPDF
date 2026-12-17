"""Checks the distribution's metadata and its source distribution."""

import importlib.metadata
import importlib.util
import json
import pathlib
import platform
import re
import subprocess
import sys
import tarfile
import tempfile
import tomllib
import unittest
from typing import cast

ROOT = pathlib.Path(__file__).resolve().parents[3]
BINDING = ROOT / "bindings" / "python"
# The website's domain, website/wrangler.jsonc.
HOMEPAGE = "https://starlightpdf.com"


def workspace() -> dict[str, str | list[str]]:
    """Return the root Cargo.toml's `[workspace.package]`."""
    with (ROOT / "Cargo.toml").open("rb") as f:
        manifest = cast(
            "dict[str, dict[str, dict[str, str | list[str]]]]", tomllib.load(f)
        )
    return manifest["workspace"]["package"]


def run(*args: str | pathlib.Path, cwd: pathlib.Path = ROOT) -> str:
    """Return the standard output of `args`."""
    return subprocess.run(  # noqa: S603 arguments are this file's
        args, cwd=cwd, check=True, capture_output=True, text=True
    ).stdout


def sdist(directory: pathlib.Path, backend: pathlib.Path = BINDING) -> pathlib.Path:
    """Build the sdist with the backend in `backend`, as a PEP 517 frontend calls it."""
    script = "import sys, build_backend; print(build_backend.build_sdist(sys.argv[1]))"
    return directory / run(sys.executable, "-c", script, directory, cwd=backend).strip()


def members(archive: pathlib.Path) -> dict[str, bytes]:
    """Return each file of `archive` and its content."""
    with tarfile.open(archive) as tar:
        return {
            info.name: data.read()
            for info in tar.getmembers()
            if (data := tar.extractfile(info)) is not None
        }


def glibc_above_ceiling(needs: str) -> set[str]:
    """Return the glibc versions in `readelf`'s version needs `needs` above 2.34."""
    return {
        f"GLIBC_{version}"
        for version in cast("list[str]", re.findall(r"Name: GLIBC_([\d.]+)", needs))
        if tuple(map(int, version.split("."))) > (2, 34)
    }


class Metadata(unittest.TestCase):
    """The installed distribution's core metadata 2.4."""

    def test_fields(self) -> None:
        """Core metadata 2.4: Summary, Keywords, Project-URL, Classifier."""
        metadata = importlib.metadata.metadata("starlightpdf")
        package = workspace()
        self.assertEqual(metadata["Summary"], package["description"])
        self.assertEqual(metadata["Keywords"], ",".join(package["keywords"]))
        self.assertEqual(metadata["Requires-Python"], ">=3.11")
        urls = [f"Homepage, {HOMEPAGE}", f"Source, {package['repository']}"]
        self.assertEqual(cast("list[str]", metadata.get_all("Project-URL")), urls)
        classifiers = cast("list[str]", metadata.get_all("Classifier"))
        # PEP 561: the stub ships with py.typed.
        self.assertIn("Typing :: Typed", classifiers)
        self.assertIn("Programming Language :: Python :: 3 :: Only", classifiers)
        # PEP 639: the license is License-Expression alone.
        licenses = [c for c in classifiers if c.startswith("License ::")]
        self.assertEqual(licenses, list[str]())

    def test_manylinux_tag(self) -> None:
        """PEP 600: the newest glibc symbol version the library needs names the tag."""
        if platform.system() != "Linux":
            self.skipTest("manylinux tags Linux wheels")
        spec = importlib.util.find_spec("starlightpdf")
        if spec is None or spec.origin is None:
            self.fail("starlightpdf not installed")
        needs = run("readelf", "--version-info", "--wide", spec.origin)
        self.assertEqual(glibc_above_ceiling(needs), set[str]())
        glibc = max(
            int(m)
            for m in cast("list[str]", re.findall(r"Name: GLIBC_2\.(\d+)", needs))
        )
        wheel = importlib.metadata.distribution("starlightpdf").read_text("WHEEL")
        self.assertIn(
            f"\nTag: cp311-abi3-manylinux_2_{glibc}_{platform.machine()}\n", wheel or ""
        )

    def test_glibc_above_ceiling_fails(self) -> None:
        """A needed glibc version above 2.34 is named; versions compare as numbers."""
        needs = "".join(
            f"  0x0010:   Name: {name}  Flags: none  Version: 2\n"
            for name in ("GLIBC_2.2.5", "GLIBC_2.4", "GLIBC_2.35", "GLIBC_2.100")
        )
        self.assertSetEqual(glibc_above_ceiling(needs), {"GLIBC_2.35", "GLIBC_2.100"})

    def test_glibc_at_ceiling_passes(self) -> None:
        """Glibc 2.34 and older pass; other libraries' versions are not glibc's."""
        needs = "".join(
            f"  0x0010:   Name: {name}  Flags: none  Version: 2\n"
            for name in ("GCC_7.0.0", "GLIBC_2.2.5", "GLIBC_2.4", "GLIBC_2.34")
        )
        self.assertEqual(glibc_above_ceiling(needs), set[str]())


class Sdist(unittest.TestCase):
    """The source distribution holds what a wheel build reads."""

    def test_sdist_files(self) -> None:
        """A checkout's sdist leaves out untracked files; an unpacked one's, links."""
        stray = BINDING / "starlightpdf" / "stray.txt"
        with tempfile.TemporaryDirectory() as tmp:
            out = pathlib.Path(tmp)
            stray.write_text("untracked\n")
            try:
                files = members(sdist(out))
            finally:
                stray.unlink()
            names = {name.split("/", 1)[1] for name in files}
            self.assertNotIn("bindings/python/starlightpdf/stray.txt", names)
            self.assertIn("bindings/python/starlightpdf/__init__.pyi", names)
            with tarfile.open(sdist(out)) as tar:
                tar.extractall(out / "x", filter="data")
            [tree] = (out / "x").iterdir()
            (tree / "core" / "src" / "linked.rs").symlink_to(tree / "Cargo.toml")
            (tree / "core" / "src" / "linked").symlink_to(
                tree / "core" / "data", target_is_directory=True
            )
            (out / "again").mkdir()
            backend = tree / "bindings" / "python"
            self.assertEqual(members(sdist(out / "again", backend)), files)

    def test_sdist(self) -> None:
        """PyPA source distribution format; PEP 517 build_sdist."""
        version = importlib.metadata.version("starlightpdf")
        base = f"starlightpdf-{version}"
        with tempfile.TemporaryDirectory() as tmp:
            out = pathlib.Path(tmp)
            archive = sdist(out)
            self.assertEqual(archive.name, f"{base}.tar.gz")
            files = members(archive)
            outside = [p for p in files if not p.startswith(f"{base}/")]
            self.assertEqual(outside, list[str]())
            with tarfile.open(archive) as tar:
                tar.extractall(out / "x", filter="data")
            tree = out / "x" / base
            info = importlib.metadata.PathDistribution(tree).metadata
            wheel = importlib.metadata.metadata("starlightpdf")
            for field in ("Name", "Version", "Summary", "Requires-Python"):
                self.assertEqual(info[field], wheel[field], field)

            # Every source cargo read for the installed wheel.
            metadata = cast(
                "dict[str, str]",
                json.loads(
                    run("cargo", "metadata", "--no-deps", "--format-version", "1")
                ),
            )
            target = pathlib.Path(metadata["target_directory"]).resolve()
            [deps] = (target / "release").glob("*starlightpdf_python.d")
            read = {
                path.relative_to(ROOT).as_posix()
                for line in deps.read_text(encoding="utf-8").splitlines()
                if not line.startswith("#")
                for word in cast("list[str]", re.split(r"(?<!\\) |: ", line))
                if word
                and (
                    path := pathlib.Path(word.replace("\\ ", " ")).resolve()
                ).is_relative_to(ROOT)
                and not path.is_relative_to(target)
            }
            self.assertTrue(read, f"{deps} lists no source")
            self.assertEqual(
                read - {p.removeprefix(f"{base}/") for p in files}, set[str]()
            )

            # The backend the sdist's pyproject.toml names rebuilds the same sdist.
            with (tree / "pyproject.toml").open("rb") as f:
                system = cast("dict[str, dict[str, list[str]]]", tomllib.load(f))
            [backend] = system["build-system"]["backend-path"]
            (out / "again").mkdir()
            self.assertEqual(members(sdist(out / "again", tree / backend)), files)
            # The wheel's notices, from the sdist alone.
            host = run("rustc", "-vV").split("host: ")[1].split()[0]
            notices = out / "notices.txt"
            run(
                sys.executable,
                tree / "ci" / "notices.py",
                "--manifest-path",
                tree / "bindings" / "python" / "Cargo.toml",
                "--package",
                "starlightpdf-python",
                "--target",
                host,
                "--output",
                notices,
            )
            self.assertEqual(
                notices.read_text(encoding="utf-8"),
                importlib.metadata.distribution("starlightpdf").read_text(
                    "licenses/THIRD-PARTY-NOTICES.txt"
                ),
            )
