"""PEP 517 backend: a PEP 427 wheel of the abi3 extension and its PEP 561 stub."""

import base64
import hashlib
import io
import json
import os
import re
import struct
import subprocess
import sys
import sysconfig
import tarfile
import tempfile
import tomllib
import zipfile
from pathlib import Path
from typing import NotRequired, TypedDict, cast

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
LIBRARY = {"darwin": ".dylib", "win32": ".dll"}.get(sys.platform, ".so")
EXTENSION = "__init__.pyd" if sys.platform == "win32" else "__init__.abi3.so"
NOTICES = "THIRD-PARTY-NOTICES.txt"
# What the wheel build reads, from ROOT; cargo loads every workspace member.
SOURCES = (
    "Cargo.toml",
    "Cargo.lock",
    "rust-toolchain.toml",
    "LICENSE",
    "LICENSES",
    "ci/notices.py",
    "core/Cargo.toml",
    "core/THIRD-PARTY-NOTICES.txt",
    "core/data",
    "core/src",
    "bindings/python/Cargo.toml",
    "bindings/python/build_backend.py",
    "bindings/python/pyproject.toml",
    "bindings/python/src",
    "bindings/python/starlightpdf",
    "bindings/javascript/Cargo.toml",
    "bindings/javascript/src",
    "fuzz/Cargo.toml",
    "fuzz/fuzz_targets",
    "benchmark/Cargo.toml",
    "benchmark/src",
    "tests/memory/Cargo.toml",
    "tests/memory/src",
)
# PEP 513's libraries a Rust library links, and glibc's loader.
SYSTEM = re.compile(
    r"lib(?:c\.so\.6|m\.so\.6|dl\.so\.2|rt\.so\.1|pthread\.so\.0|util\.so\.1"
    r"|resolv\.so\.2|gcc_s\.so\.1)|ld(?:-linux[-\w]*|64)\.so\.\d"
)
# PEP 513: libgcc_s symbol versions up to GCC_4.2.0, so every manylinux tag.
GCC = (4, 2, 0)
ELFCLASS64 = 2
ELFDATA2LSB = 1
SHT_DYNAMIC = 6
SHT_GNU_VERNEED = 0x6FFFFFFE
DT_NEEDED = 1


class _Message(TypedDict):
    """A line of cargo's JSON messages; a compiler-artifact one has all keys."""

    reason: str
    target: NotRequired[dict[str, list[str]]]
    filenames: NotRequired[list[str]]


def _library() -> Path:
    env = {
        **os.environ,
        "PYO3_PYTHON": sys.executable,
        "PYO3_BUILD_EXTENSION_MODULE": "1",
    }
    link: list[str] = []
    if sys.platform == "darwin":
        link = ["-C", "link-arg=-undefined", "-C", "link-arg=dynamic_lookup"]
    run = subprocess.run(  # noqa: S603 arguments are literals
        [
            "cargo",
            "rustc",
            "--locked",
            "--release",
            "--lib",
            "--message-format=json-render-diagnostics",
            "--",
            *link,
        ],
        cwd=HERE,
        env=env,
        stdout=subprocess.PIPE,
        encoding="utf-8",
        check=True,
    )
    for line in run.stdout.splitlines():
        message = cast("_Message", json.loads(line))
        if (
            message["reason"] == "compiler-artifact"
            and "cdylib" in message["target"]["crate_types"]
        ):
            return Path(next(f for f in message["filenames"] if f.endswith(LIBRARY)))
    msg = "cargo built no cdylib"
    raise RuntimeError(msg)


def _dependencies(elf: bytes) -> tuple[list[str], list[tuple[str, str]]]:
    """Return an ELF file's DT_NEEDED libraries and its version needs: file, version.

    System V gABI, "Dynamic Section"; LSB, "Symbol Versioning".
    """
    wide = elf[4] == ELFCLASS64
    order, word = "<" if elf[5] == ELFDATA2LSB else ">", "Q" if wide else "I"

    def unpack(layout: str, at: int) -> tuple[int, ...]:
        return cast("tuple[int, ...]", struct.unpack_from(order + layout, elf, at))

    (start,) = unpack(word, 0x28 if wide else 0x20)  # e_shoff
    size, count = unpack("HH", 0x3A if wide else 0x2E)  # e_shentsize, e_shnum
    # sh_name, sh_type, sh_flags, sh_addr, sh_offset, sh_size, sh_link, sh_info, ...
    layout = "II" + 4 * word + "II" + 2 * word
    sections = [unpack(layout, start + i * size) for i in range(count)]

    def string(table: int, at: int) -> str:
        begin = sections[table][4] + at
        return elf[begin : elf.index(b"\0", begin)].decode()

    needed = [
        string(link, value)
        for _, kind, _, _, offset, length, link, _, _, _ in sections
        if kind == SHT_DYNAMIC
        for at in range(offset, offset + length, struct.calcsize(2 * word))
        for tag, value in [unpack(2 * word, at)]
        if tag == DT_NEEDED
    ]
    versions: list[tuple[str, str]] = []
    for section in (s for s in sections if s[1] == SHT_GNU_VERNEED):
        entry, link = section[4], section[6]
        for _ in range(section[7]):  # sh_info: the entries
            _, entries, file, aux, following = unpack("HHIII", entry)
            for _ in range(entries):
                _, _, _, name, aux_following = unpack("IHHII", entry + aux)
                versions.append((string(link, file), string(link, name)))
                aux += aux_following
            entry += following
    return needed, versions


def _numbers(prefix: str, version: str) -> tuple[int, ...] | None:
    """Return the numbers of `version`, as GLIBC_2.17 or GCC_4.2.0, or None."""
    numbers = version.removeprefix(prefix).split(".")
    if version.startswith(prefix) and all(n.isdecimal() for n in numbers):
        return tuple(int(n) for n in numbers)
    return None


def _glibc(elf: bytes) -> tuple[int, ...] | None:
    """Return the glibc a library needs, or None if it is not manylinux (PEP 600)."""
    if not elf.startswith(b"\x7fELF"):
        return None
    needed, versions = _dependencies(elf)
    if not all(SYSTEM.fullmatch(name) for name in needed):
        return None
    glibc: list[tuple[int, ...]] = []
    for file, version in versions:
        numbers = _numbers("GLIBC_", version)
        gcc = _numbers("GCC_", version) if file == "libgcc_s.so.1" else None
        if numbers is not None:
            glibc.append((*numbers, 0)[:2])
        elif gcc is None or gcc > GCC:
            return None
    return max(glibc, default=None)


def _tag(library: Path) -> str:
    """Return the PEP 425 tag; on Linux, PEP 600's manylinux if the library meets it."""
    platform = sysconfig.get_platform()
    glibc = _glibc(library.read_bytes()) if platform.startswith("linux-") else None
    if glibc is not None:
        platform = f"manylinux_{glibc[0]}_{glibc[1]}_{platform.removeprefix('linux-')}"
    return "cp311-abi3-" + re.sub(r"[-.]", "_", platform)


def _notices() -> bytes:
    rustc = subprocess.run(
        ["rustc", "-vV"], stdout=subprocess.PIPE, encoding="utf-8", check=True
    ).stdout
    host = rustc.split("host: ")[1].split()[0]
    with tempfile.TemporaryDirectory() as tmp:
        out = Path(tmp) / NOTICES
        subprocess.run(  # noqa: S603 arguments are this file's
            [
                sys.executable,
                ROOT / "ci/notices.py",
                "--manifest-path",
                HERE / "Cargo.toml",
                "--package",
                "starlightpdf-python",
                "--target",
                host,
                "--output",
                out,
            ],
            check=True,
        )
        return out.read_bytes()


def _digest(data: bytes) -> str:
    return base64.urlsafe_b64encode(hashlib.sha256(data).digest()).rstrip(b"=").decode()


def _table(path: Path, *keys: str) -> dict[str, object]:
    with path.open("rb") as f:
        table: dict[str, object] = tomllib.load(f)
    for key in keys:
        table = cast("dict[str, object]", table[key])
    return table


def _version() -> str:
    return str(_table(ROOT / "Cargo.toml", "workspace", "package")["version"])


def _metadata() -> str:
    """Return the core metadata 2.4 both distributions share."""
    project = _table(HERE / "pyproject.toml", "project")
    package = _table(ROOT / "Cargo.toml", "workspace", "package")
    crate = _table(HERE / "Cargo.toml", "package")
    lines = [
        "Metadata-Version: 2.4",
        "Name: starlightpdf",
        f"Version: {package['version']}",
        f"Summary: {package['description']}",
        f"Keywords: {','.join(cast('list[str]', package['keywords']))}",
        f"Project-URL: Homepage, {package['homepage']}",
        f"Project-URL: Source, {package['repository']}",
        *(f"Classifier: {c}" for c in cast("list[str]", project["classifiers"])),
        f"Requires-Python: {project['requires-python']}",
        f"License-Expression: {crate['license']}",
        "License-File: LICENSE",
    ]
    return "".join(f"{line}\n" for line in lines)


def build_wheel(
    wheel_directory: str,
    config_settings: dict[str, str | list[str]] | None = None,
    metadata_directory: str | None = None,
) -> str:
    """Build the wheel into `wheel_directory`; return its name."""
    del config_settings, metadata_directory  # PEP 517 names them; unused
    version = _version()
    info = f"starlightpdf-{version}.dist-info"
    library = _library()
    tag = _tag(library)
    files = {
        f"starlightpdf/{EXTENSION}": library.read_bytes(),
        "starlightpdf/__init__.pyi": (HERE / "starlightpdf/__init__.pyi").read_bytes(),
        "starlightpdf/py.typed": (HERE / "starlightpdf/py.typed").read_bytes(),
        f"{info}/WHEEL": (
            f"Wheel-Version: 1.0\nRoot-Is-Purelib: false\nTag: {tag}\n"
        ).encode(),
        f"{info}/METADATA": f"{_metadata()}License-File: {NOTICES}\n".encode(),
        f"{info}/licenses/LICENSE": (ROOT / "LICENSE").read_bytes(),
        f"{info}/licenses/{NOTICES}": _notices(),
    }
    record = "".join(
        f"{path},sha256={_digest(data)},{len(data)}\n" for path, data in files.items()
    )
    files[f"{info}/RECORD"] = (record + f"{info}/RECORD,,\n").encode()
    name = f"starlightpdf-{version}-{tag}.whl"
    with zipfile.ZipFile(
        Path(wheel_directory) / name, "w", zipfile.ZIP_DEFLATED
    ) as wheel:
        for path, data in files.items():
            wheel.writestr(path, data)
    return name


def _sources() -> list[str]:
    """Return the files of SOURCES, from ROOT, through no link.

    In a git checkout, those it tracks; else, as in an unpacked sdist, all.
    """
    try:
        git = subprocess.run(  # noqa: S603 arguments are literals
            ["git", "-C", ROOT, "rev-parse", "--show-toplevel"],
            capture_output=True,
            text=True,
            check=False,
        )
        checkout = git.returncode == 0 and Path(git.stdout.strip()).resolve() == ROOT
    except FileNotFoundError:
        checkout = False
    if checkout:
        listed = subprocess.run(  # noqa: S603 arguments are literals
            ["git", "-C", ROOT, "ls-files", "-z", "--", *SOURCES],
            capture_output=True,
            check=True,
        ).stdout.decode()
        found = [path for path in listed.split("\0") if path]
    else:
        found = []
        for source in SOURCES:
            if (ROOT / source).is_file():
                found.append(source)
            for top, dirs, names in os.walk(ROOT / source):
                dirs[:] = [d for d in dirs if d != "__pycache__"]
                found.extend(
                    (Path(top) / n).relative_to(ROOT).as_posix() for n in names
                )
    return sorted(path for path in found if _plain(path))


def _plain(path: str) -> bool:
    """Whether `path`, from ROOT, is a file reached through no link."""
    parts = Path(path).parts
    linked = any(
        ROOT.joinpath(*parts[:i]).is_symlink() for i in range(1, len(parts) + 1)
    )
    return not linked and (ROOT / path).is_file()


def build_sdist(
    sdist_directory: str,
    config_settings: dict[str, str | list[str]] | None = None,
) -> str:
    """Build the sdist of SOURCES into `sdist_directory`; return its name."""
    del config_settings  # PEP 517 names it; unused
    base = f"starlightpdf-{_version()}"
    pyproject = (HERE / "pyproject.toml").read_text(encoding="utf-8")
    # At the sdist's root, the backend is here.
    backend = 'backend-path = ["."]'
    if backend not in pyproject:
        msg = f"pyproject.toml lacks {backend}"
        raise RuntimeError(msg)
    here = HERE.relative_to(ROOT).as_posix()
    files = {
        # The notices are made with the wheel.
        "PKG-INFO": f"{_metadata()}Dynamic: License-File\n".encode(),
        "pyproject.toml": pyproject.replace(
            backend, f'backend-path = ["{here}"]'
        ).encode(),
    }
    for path in _sources():
        files[path] = (ROOT / path).read_bytes()
    name = f"{base}.tar.gz"
    with tarfile.open(
        Path(sdist_directory) / name, "w:gz", format=tarfile.PAX_FORMAT
    ) as sdist:
        for path, data in files.items():
            member = tarfile.TarInfo(f"{base}/{path}")
            member.size, member.mode = len(data), 0o644
            sdist.addfile(member, io.BytesIO(data))
    return name
