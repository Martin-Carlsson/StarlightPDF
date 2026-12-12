"""PEP 517 backend: a PEP 427 wheel of the abi3 extension and its PEP 561 stub."""

import base64
import hashlib
import json
import os
import re
import subprocess
import sys
import sysconfig
import tempfile
import tomllib
import zipfile
from pathlib import Path
from typing import NotRequired, TypedDict, cast

HERE = Path(__file__).resolve().parent
LIBRARY = {"darwin": ".dylib", "win32": ".dll"}.get(sys.platform, ".so")
EXTENSION = "__init__.pyd" if sys.platform == "win32" else "__init__.abi3.so"
TAG = "cp311-abi3-" + re.sub(r"[-.]", "_", sysconfig.get_platform())
NOTICES = "THIRD-PARTY-NOTICES.txt"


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
                HERE.parents[1] / "ci/notices.py",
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


def build_wheel(
    wheel_directory: str,
    config_settings: dict[str, str | list[str]] | None = None,
    metadata_directory: str | None = None,
) -> str:
    """Build the wheel into `wheel_directory`; return its name."""
    del config_settings, metadata_directory  # PEP 517 names them; unused
    with (HERE / "pyproject.toml").open("rb") as f:
        project: dict[str, dict[str, object]] = tomllib.load(f)
    requires = project["project"]["requires-python"]
    with (HERE.parents[1] / "Cargo.toml").open("rb") as f:
        cargo: dict[str, dict[str, dict[str, object]]] = tomllib.load(f)
    package = cargo["workspace"]["package"]
    version = package["version"]
    info = f"starlightpdf-{version}.dist-info"
    files = {
        f"starlightpdf/{EXTENSION}": _library().read_bytes(),
        "starlightpdf/__init__.pyi": (HERE / "starlightpdf/__init__.pyi").read_bytes(),
        "starlightpdf/py.typed": (HERE / "starlightpdf/py.typed").read_bytes(),
        f"{info}/WHEEL": (
            f"Wheel-Version: 1.0\nRoot-Is-Purelib: false\nTag: {TAG}\n"
        ).encode(),
        f"{info}/METADATA": (
            f"Metadata-Version: 2.4\nName: starlightpdf\nVersion: {version}\n"
            f"Requires-Python: {requires}\n"
            f"License-Expression: {package['license']}\nLicense-File: LICENSE\n"
            f"License-File: {NOTICES}\n"
        ).encode(),
        f"{info}/licenses/LICENSE": (HERE.parents[1] / "LICENSE").read_bytes(),
        f"{info}/licenses/{NOTICES}": _notices(),
    }
    record = "".join(
        f"{path},sha256={_digest(data)},{len(data)}\n" for path, data in files.items()
    )
    files[f"{info}/RECORD"] = (record + f"{info}/RECORD,,\n").encode()
    name = f"starlightpdf-{version}-{TAG}.whl"
    with zipfile.ZipFile(
        Path(wheel_directory) / name, "w", zipfile.ZIP_DEFLATED
    ) as wheel:
        for path, data in files.items():
            wheel.writestr(path, data)
    return name
