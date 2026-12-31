# Runs on: linux macos windows
"""Lints, documents, installs and tests the Python binding.

Given STARLIGHTPDF_WHEEL, the path of a wheel CI built, it installs that one instead.
"""

import os
import tempfile
from pathlib import Path

import lib

DENY = {"RUSTDOCFLAGS": "-D warnings"}

lib.run("python3 ci/lints.py")
lib.run("cargo fmt --check -p starlightpdf-python")
lib.run("cargo clippy --all-targets --locked -p starlightpdf-python")
# The public view flags links to private items; the private one checks their docs.
lib.run("cargo doc --no-deps --locked -p starlightpdf-python", env=DENY)
lib.run(
    "cargo doc --no-deps --locked --document-private-items -p starlightpdf-python",
    env=DENY,
)
with tempfile.TemporaryDirectory() as tmp:
    venv = lib.venv(Path(tmp, "venv"))
    wheel = os.environ.get("STARLIGHTPDF_WHEEL") or "./bindings/python"
    lib.run("python3 -m pip install --no-index", wheel, python=venv)
    lib.run(
        "python3 -W error -X dev -bb ci/unit.py -s bindings/python/tests", python=venv
    )
    lib.run(
        "python3 -m pip install --no-index -f target/python --require-hashes "
        "--only-binary :all: -r bindings/python/requirements-dev.txt",
        python=venv,
    )
    # stubtest caches in the working directory.
    lib.run(
        "python3 -m mypy.stubtest --strict-type-check-only starlightpdf",
        python=venv,
        cwd=tmp,
    )
    # The stub as a source so its own errors show.
    lib.run(
        "python3 ci/mypy.py",
        venv,
        "--cache-dir",
        Path(tmp, "mypy"),
        "--warn-incomplete-stub",
        "bindings/python/tests",
        "bindings/python/starlightpdf/__init__.pyi",
        "bindings/python/build_backend.py",
    )
