"""Runs `ci/pypi.py` on wheels made here, with a `curl` stub.

The stub answers for GitHub and PyPI from files and records each call; no network.
Protocol: https://docs.pypi.org/trusted-publishers/using-a-publisher/ (token
exchange), https://docs.pypi.org/api/upload/, https://docs.pypi.org/api/json/.
"""

import dataclasses
import hashlib
import io
import json
import os
import pathlib
import subprocess
import sys
import tempfile
import unittest
import zipfile

ROOT = pathlib.Path(__file__).resolve().parents[2]
VERSION = "1.2.0"
REQUEST_URL = "https://actions.invalid/token?api-version=2.0"
BEARER = "request-token"
IDENTITY = "identity-token"
MINTED = 'pypi-api\\"token'  # curl config escapes both
# Its escape-free part also catches an escaped leak (JSON, repr).
SECRETS = (BEARER, IDENTITY, MINTED, MINTED.partition("\\")[0])
MINT = "https://pypi.org/_/oidc/mint-token"
UPLOAD = "https://upload.pypi.org/legacy/"
PLATFORMS = ("manylinux_2_28_x86_64", "macosx_11_0_arm64", "win_amd64")
MUSL = "musllinux_1_2_x86_64"
# Answers by URL from `<answer>.code` and `<answer>.body`; each call's
# arguments, NUL-terminated, go to `calls/<n>`, its stdin to `stdin/<n>`.
STUB = """#!/bin/sh
set -eu
dir=$(dirname "$0")
n=$(ls "${dir}/calls" | wc -l)
printf '%s\\0' "$@" >"${dir}/calls/$((n + 1))"
cat >"${dir}/stdin/$((n + 1))"
out= prev= url=
for arg; do
  case ${prev} in --output | -o) out=${arg} ;; esac
  prev=${arg} url=${arg}
done
case ${url} in
  "${ACTIONS_ID_TOKEN_REQUEST_URL}&audience=pypi") answer=token ;;
  https://pypi.org/_/oidc/mint-token) answer=mint ;;
  https://pypi.org/pypi/starlightpdf/1.2.0/json) answer=held ;;
  https://upload.pypi.org/legacy/) answer=upload ;;
  *) answer=missing ;;
esac
cat "${dir}/${answer}.body" >"${out}"
cat "${dir}/${answer}.code"
"""
VALUED = {"--output", "-o", "--write-out", "--header", "--data", "--user"}
VALUED |= {"--form-string", "--form", "--config", "-K"}
# curl(1), `-K, --config`: escapes inside double quotes; short names it takes.
ESCAPES = {"\\": "\\", '"': '"', "t": "\t", "n": "\n", "r": "\r", "v": "\v"}
SHORT = {"-H": "header", "-d": "data", "-u": "user"}
Wheel = tuple[str, bytes]


def unquote(text: str) -> str:
    """Return the config value `text` starts with, unquoted and unescaped."""
    if not text.startswith('"'):
        return next(iter(text.split()), "")
    out: list[str] = []
    rest = iter(text[1:])
    for char in rest:
        if char == '"':
            break
        if char == "\\":
            escaped = next(rest, "")
            out.append(ESCAPES.get(escaped, escaped))
        else:
            out.append(char)
    return "".join(out)


def config(text: str) -> list[tuple[str, str]]:
    """Return the long names and values of curl config `text`, in order.

    curl(1), `-K, --config`: one option per line, `#` starts a comment; a name
    without dashes may be separated from its value by `=` or `:`, else whitespace.
    """
    options: list[tuple[str, str]] = []
    for line in text.split("\n"):
        stripped = line.strip(" \t\r")
        if not stripped or stripped.startswith("#"):
            continue
        stops = " \t" if stripped.startswith("-") else " \t=:"
        end = next((i for i, c in enumerate(stripped) if c in stops), len(stripped))
        name = stripped[:end]
        value = unquote(stripped[end:].lstrip(stops))
        options.append((SHORT.get(name, name.lstrip("-")), value))
    return options


def wheel(
    platform: str,
    name: str = "starlightpdf",
    version: str = VERSION,
    metadata: tuple[str, str] | None = None,
) -> Wheel:
    """Return a wheel's file name and bytes; METADATA names `metadata` if given."""
    meta_name, meta_version = metadata or (name, version)
    info = f"{name}-{version}.dist-info"
    tags = "".join(f"Tag: cp311-abi3-{tag}\n" for tag in platform.split("."))
    files = {
        f"{info}/METADATA": (
            f"Metadata-Version: 2.4\nName: {meta_name}\nVersion: {meta_version}\n"
        ),
        f"{info}/WHEEL": f"Wheel-Version: 1.0\nRoot-Is-Purelib: false\n{tags}",
    }
    buffer = io.BytesIO()
    with zipfile.ZipFile(buffer, "w") as archive:
        for member, text in files.items():
            archive.writestr(zipfile.ZipInfo(member, (2026, 12, 1, 0, 0, 0)), text)
    return f"{name}-{version}-cp311-abi3-{platform}.whl", buffer.getvalue()


GOOD = [wheel(platform) for platform in PLATFORMS]


@dataclasses.dataclass
class Call:
    """One `curl` call: its arguments, URL, options, form files and stdin config."""

    args: list[str]
    url: str
    options: list[tuple[str, str]]
    files: dict[str, Wheel]
    config: list[tuple[str, str]]

    def values(self, option: str) -> list[str]:
        """Return the values given to `option`, in order."""
        return [value for name, value in self.options if name == option]

    def settings(self, option: str) -> list[str]:
        """Return the values the stdin config gives long option `option`, in order."""
        return [value for name, value in self.config if name == option]


def parse(args: list[str], stdin: str, cwd: pathlib.Path) -> Call:
    """Return the call `curl` got with `args` and `stdin`, reading files it sends."""
    rest = iter(args[:-1])
    options = [(arg, next(rest, "") if arg in VALUED else "") for arg in rest]
    files: dict[str, Wheel] = {}
    for form in [value for name, value in options if name == "--form"]:
        field, _, value = form.partition("=@")
        path = cwd / value.split(";")[0]
        files[field] = (path.name, path.read_bytes())
    read = ("--config", "-") in options or ("-K", "-") in options
    return Call(args, args[-1], options, files, config(stdin) if read else [])


@dataclasses.dataclass
class Result:
    """The script's exit status, output and `curl` calls."""

    status: int
    output: str
    calls: list[Call]

    def uploads(self) -> list[Call]:
        """Return the upload requests."""
        return [call for call in self.calls if call.url == UPLOAD]

    def uploaded(self) -> list[str]:
        """Return the names of the files uploaded."""
        return [name for call in self.uploads() for name, _ in call.files.values()]


def answer(base: pathlib.Path, name: str, code: int, body: object) -> None:
    """Make the stub answer `name` requests with `code` and JSON `body`."""
    (base / f"{name}.code").write_text(str(code))
    (base / f"{name}.body").write_text(json.dumps(body))


def run(
    wheels: list[Wheel], held: list[Wheel] | None = None, status: int = 200
) -> Result:
    """Run ci/pypi.py on `wheels`, PyPI answering `status` with `held` (None: 404)."""
    with tempfile.TemporaryDirectory() as tmp:
        base = pathlib.Path(tmp)
        stub = base / "bin"
        (stub / "calls").mkdir(parents=True)
        (stub / "stdin").mkdir()
        (stub / "curl").write_text(STUB)
        (stub / "curl").chmod(0o755)
        answer(stub, "token", 200, {"count": 1, "value": IDENTITY})
        answer(stub, "mint", 200, {"success": True, "token": MINTED})
        answer(stub, "upload", 200, "OK")
        answer(stub, "missing", 404, {"message": "Not Found"})
        if held is None:
            answer(stub, "held", 404, {"message": "Not Found"})
        else:
            urls = [
                {
                    "filename": name,
                    "packagetype": "bdist_wheel",
                    "digests": {
                        "sha256": hashlib.sha256(data).hexdigest(),
                        "blake2b_256": hashlib.blake2b(
                            data, digest_size=32
                        ).hexdigest(),
                    },
                }
                for name, data in held
            ]
            info = {"name": "starlightpdf", "version": VERSION}
            answer(stub, "held", status, {"info": info, "urls": urls})
        for name, data in wheels:
            (base / name).write_bytes(data)
        done = subprocess.run(  # noqa: S603 arguments are this test's
            ["sh", "-c", 'exec "${PY}" -I "${SCRIPT}" "${VERSION}" "$@"', "sh"]
            + [name for name, _ in wheels],
            cwd=base,
            env={
                **os.environ,
                "PY": sys.executable,
                "SCRIPT": str(ROOT / "ci" / "pypi.py"),
                "VERSION": VERSION,
                "ACTIONS_ID_TOKEN_REQUEST_URL": REQUEST_URL,
                "ACTIONS_ID_TOKEN_REQUEST_TOKEN": BEARER,
                "PATH": f"{stub}{os.pathsep}{os.environ['PATH']}",
            },
            stdin=subprocess.DEVNULL,
            capture_output=True,
            text=True,
            check=False,
        )
        count = len(list((stub / "calls").iterdir()))
        calls = [
            parse(
                (stub / "calls" / str(n)).read_bytes().decode().split("\0")[:-1],
                (stub / "stdin" / str(n)).read_bytes().decode(),
                base,
            )
            for n in range(1, count + 1)
        ]
        return Result(done.returncode, done.stdout + done.stderr, calls)


class PyPI(unittest.TestCase):
    """Valid wheels reach PyPI once each; anything else uploads nothing."""

    def assert_uploaded(self, result: Result, wheels: list[Wheel]) -> None:
        """Assert the run passed and uploaded each of `wheels` once, and no other.

        Upload API: one file per request, these fields.
        """
        self.assertEqual(result.status, 0, result.output)
        uploads = result.uploads()
        sent = sorted(call.files.get("content", ("", b"")) for call in uploads)
        expected: list[Wheel] = sorted(wheels)
        self.assertEqual(sent, expected)
        for call in uploads:
            name, data = call.files["content"]
            with self.subTest(name):
                pairs = [v.partition("=") for v in call.values("--form-string")]
                fields = {field: value for field, _, value in pairs}
                self.assertEqual(len(fields), len(pairs), "a field sent twice")
                want = {
                    ":action": "file_upload",
                    "protocol_version": "1",
                    "filetype": "bdist_wheel",
                    "pyversion": "cp311",
                    "sha256_digest": hashlib.sha256(data).hexdigest(),
                    "metadata_version": "2.4",
                    "name": "starlightpdf",
                    "version": VERSION,
                }
                self.assertLessEqual(want.items(), fields.items())

    def test_uploads(self) -> None:
        """Trusted publishing, token exchange: one identity token, one mint, uploads.

        Audience `pypi`; no token is printed.
        """
        result = run(GOOD)
        self.assert_uploaded(result, GOOD)
        tokens = [c for c in result.calls if c.url == f"{REQUEST_URL}&audience=pypi"]
        self.assertEqual(len(tokens), 1)
        mints = [call for call in result.calls if call.url == MINT]
        self.assertEqual(len(mints), 1)
        for token in SECRETS:
            self.assertNotIn(token, result.output)

    def test_no_credential_in_arguments(self) -> None:
        """No token is in a `curl` argument, which other processes can read."""
        result = run(GOOD)
        self.assertEqual(result.status, 0, result.output)
        for call in result.calls:
            for arg in call.args:
                for token in SECRETS:
                    self.assertNotIn(token, arg, call.url)

    def test_credentials_reach_their_urls(self) -> None:
        """Trusted publishing, token exchange: each token reaches its URL.

        Read from the config `curl` takes on stdin (curl(1), `-K, --config`):
        the request token as bearer header, the identity token in the mint's JSON
        body, the minted token as each upload's basic auth `__token__`.
        """
        result = run(GOOD)
        self.assertEqual(result.status, 0, result.output)
        tokens = [c for c in result.calls if c.url == f"{REQUEST_URL}&audience=pypi"]
        headers = [h.lower() for call in tokens for h in call.settings("header")]
        self.assertIn(f"authorization: bearer {BEARER}", headers)
        mints = [call for call in result.calls if call.url == MINT]
        sent = [data for call in mints for data in call.settings("data")]
        self.assertEqual(len(sent), 1, "one mint body")
        body: object = json.loads(sent[0])
        expected: dict[str, str] = {"token": IDENTITY}
        self.assertEqual(body, expected)
        self.assertTrue(result.uploads())
        for call in result.uploads():
            user: list[str] = [f"__token__:{MINTED}"]
            self.assertEqual(call.settings("user"), user)

    def test_rejects(self) -> None:
        """A wheel PyPI or pip would refuse fails the run, naming it, before upload.

        Wheel names: `{distribution}-{version}-{python}-{abi}-{platform}.whl`,
        platform tags joined by `.` (packaging.python.org, binary distribution
        format; platform compatibility tags). PyPI refuses `linux_*` tags.
        """
        cases = {
            "linux": wheel("linux_x86_64"),
            "linux among tags": wheel("manylinux_2_28_x86_64.linux_x86_64"),
            "other name": wheel(MUSL, name="starlightpdfx"),
            "other version": wheel(MUSL, version="1.2.1"),
            "METADATA name": wheel(MUSL, metadata=("other", VERSION)),
            "METADATA version": wheel(MUSL, metadata=("starlightpdf", "1.2.1")),
        }
        for case, bad in cases.items():
            with self.subTest(case):
                result = run([*GOOD, bad])
                self.assertNotEqual(result.status, 0, case)
                self.assertIn(bad[0], result.output)
                self.assertFalse(result.uploaded())

    def test_rerun(self) -> None:
        """A rerun skips the files PyPI holds with the same sha256 only.

        The JSON API lists the release's files with their digests.
        """
        with self.subTest("one held"):
            self.assert_uploaded(run(GOOD, held=GOOD[:1]), GOOD[1:])
        with self.subTest("all held"):
            result = run(GOOD, held=GOOD)
            self.assertEqual(result.status, 0, result.output)
            self.assertFalse(result.uploaded())
            urls: list[str] = [call.url for call in result.calls]
            self.assertNotIn(MINT, urls)
        with self.subTest("another hash"):
            result = run(GOOD, held=[(GOOD[0][0], b"other")])
            self.assertNotEqual(result.status, 0)
            self.assertFalse(result.uploaded())
        with self.subTest("server error"):
            result = run(GOOD, held=[], status=500)
            self.assertNotEqual(result.status, 0)
            self.assertFalse(result.uploaded())


if __name__ == "__main__":
    unittest.main()
