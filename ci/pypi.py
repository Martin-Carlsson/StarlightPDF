"""Usage: pypi.py VERSION WHEEL..., in a GitHub Actions job with `id-token: write`."""

import email.parser
import hashlib
import json
import os
import pathlib
import re
import subprocess
import sys
import tempfile
import zipfile
from http import HTTPStatus
from typing import cast

NAME = "starlightpdf"
MINT = "https://pypi.org/_/oidc/mint-token"
UPLOAD = "https://upload.pypi.org/legacy/"
# {distribution}-{version}(-{build})?-{python}-{abi}-{platform}.whl
WHEEL = re.compile(r"([\w.]+)-([\w.]+)(?:-[\w.]+)?-([\w.]+)-[\w.]+-([\w.]+)\.whl")


def curl(url: str, *options: str, **secrets: str) -> tuple[int, bytes]:
    """Return `url`'s status and body, sent `options` and stdin `secrets`, or fail."""
    quoted = {
        k: v.replace("\\", "\\\\").replace('"', '\\"') for k, v in secrets.items()
    }
    config = "".join(f'{name} = "{text}"\n' for name, text in quoted.items())
    with tempfile.TemporaryDirectory() as tmp:
        body = pathlib.Path(tmp, "body")
        done = subprocess.run(  # noqa: S603 arguments are this script's
            [
                *("curl", "--silent", "--show-error", "--output", str(body)),
                *("--write-out", "%{http_code}", *options),
                *(["--config", "-"] if config else []),
                url,
            ],
            input=config or None,
            capture_output=True,
            text=True,
            check=False,
        )
        if done.returncode:
            sys.exit(f"{url}: {done.stderr}")
        return int(done.stdout), body.read_bytes() if body.exists() else b""


def ok(url: str, *options: str, **secrets: str) -> bytes:
    """Return the body of `url`'s 200 answer, or fail."""
    code, body = curl(url, *options, **secrets)
    if code != HTTPStatus.OK:
        sys.exit(f"{url}: HTTP {code}: {body.decode(errors='replace')}")
    return body


def value(body: bytes, key: str) -> str:
    """Return the string under `key` in JSON `body`, or fail."""
    try:
        data: dict[str, object] = json.loads(body)
        found = data[key]
    except (ValueError, KeyError, TypeError):
        found = None
    if not isinstance(found, str):
        sys.exit(f"no {key} in the answer")
    return found


def fields(path: pathlib.Path, version: str) -> dict[str, str] | str:
    """Return the upload fields of wheel `path`, or why PyPI or pip would refuse it."""
    found = WHEEL.fullmatch(path.name)
    if not found:
        return "is not a wheel name"
    name, stated, python, platform = cast("tuple[str, str, str, str]", found.groups())
    if (name, stated) != (NAME, version):
        return f"is not {NAME} {version}"
    if any(tag.startswith("linux_") for tag in platform.split(".")):
        return "has a linux_* platform tag, which PyPI refuses"
    try:
        with path.open("rb") as file:
            digest = hashlib.file_digest(file, "sha256").hexdigest()
        with zipfile.ZipFile(path) as archive:
            text = archive.read(f"{name}-{stated}.dist-info/METADATA").decode()
    except (OSError, KeyError, zipfile.BadZipFile, UnicodeDecodeError) as error:
        return str(error)
    meta = email.parser.HeaderParser().parsestr(text)
    if (meta.get("Name"), meta.get("Version")) != (NAME, version):
        return f"METADATA states {meta.get('Name')} {meta.get('Version')}"
    return {
        ":action": "file_upload",
        "protocol_version": "1",
        "filetype": "bdist_wheel",
        "pyversion": python,
        "sha256_digest": digest,
        "metadata_version": meta.get("Metadata-Version", ""),
        "name": NAME,
        "version": version,
    }


def held(version: str) -> dict[str, str]:
    """Return the sha256 of each file PyPI holds for `version`, by name, or fail."""
    url = f"https://pypi.org/pypi/{NAME}/{version}/json"
    code, body = curl(url)
    if code == HTTPStatus.NOT_FOUND:
        return {}
    if code != HTTPStatus.OK:
        sys.exit(f"{url}: HTTP {code}")
    try:
        data: dict[str, object] = json.loads(body)
        files = cast("list[dict[str, object]]", data["urls"])
        return {
            cast("str", file["filename"]): cast(
                "str", cast("dict[str, object]", file["digests"])["sha256"]
            )
            for file in files
        }
    except (ValueError, KeyError, TypeError):
        sys.exit(f"{url}: unexpected answer")


def upload(left: list[tuple[str, dict[str, str]]]) -> None:
    """Upload each wheel path with its fields by trusted publishing, or fail."""
    request = os.environ.get("ACTIONS_ID_TOKEN_REQUEST_URL")
    bearer = os.environ.get("ACTIONS_ID_TOKEN_REQUEST_TOKEN")
    if not (request and bearer):
        sys.exit("no identity token: the job needs permission id-token: write")
    auth = f"Authorization: bearer {bearer}"
    identity = value(ok(f"{request}&audience=pypi", header=auth), "value")
    body: dict[str, str] = {"token": identity}
    token = value(ok(MINT, data=json.dumps(body)), "token")
    for path, form in left:
        strings = [
            arg
            for field, text in form.items()
            for arg in ("--form-string", f"{field}={text}")
        ]
        ok(UPLOAD, *strings, "--form", f"content=@{path}", user=f"__token__:{token}")
        sys.stdout.write(f"{path}: uploaded\n")


def main() -> None:
    """Upload the wheels PyPI does not hold, or fail before any upload."""
    version, *paths = sys.argv[1:] or [""]
    if not paths:
        sys.exit("usage: pypi.py VERSION WHEEL...")
    forms = {path: fields(pathlib.Path(path), version) for path in paths}
    errors = [
        f"{path}: {form}" for path, form in forms.items() if isinstance(form, str)
    ]
    if errors:
        sys.exit("\n".join(errors))
    holds = held(version)
    left: list[tuple[str, dict[str, str]]] = []
    for path, form in forms.items():
        if isinstance(form, str):
            continue
        digest = holds.get(pathlib.Path(path).name)
        if digest is None:
            left.append((path, form))
        elif digest == form["sha256_digest"]:
            sys.stdout.write(f"{path}: PyPI holds it\n")
        else:
            errors.append(f"{path}: PyPI holds this name with another sha256")
    if errors:
        sys.exit("\n".join(errors))
    if left:
        upload(left)


main()
