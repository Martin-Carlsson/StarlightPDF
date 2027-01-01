"""Installs the tools and fetches the data of CI areas, so their checks need no network.

Usage: setup.py [AREA...], every area by default. CI runs this too.
"""

import json
import os
import platform
import re
import shutil
import subprocess
import sys
import tempfile
from fnmatch import fnmatchcase
from hashlib import sha256
from pathlib import Path

import lib

# A release archive: its path under github.com and its SHA-256.
Archive = tuple[str, str]

# Where in a list of Linux, macOS and Windows archives this system's is.
SYSTEM = f"{platform.system()} {platform.machine()}"
PLATFORM = {"Linux x86_64": 0, "Darwin arm64": 1, "Windows AMD64": 2}.get(SYSTEM)
BIN = Path(os.environ.get("CARGO_HOME") or Path.home() / ".cargo", "bin")
TOOLS = Path("target/tools")


def verify(path: Path, digest: str) -> None:
    """Exit unless the file at `path` has SHA-256 `digest`."""
    if sha256(path.read_bytes()).hexdigest() != digest:
        sys.exit(f"{path}: not of SHA-256 {digest}")
    sys.stdout.write(f"{path}: OK\n")


def download(url: str, file: str | Path = "-") -> bytes:
    """Download `url` to `file`, or return it; exit, naming it, if that fails."""
    done = lib.download(url, "curl -fsSL -o", file, stdout=subprocess.PIPE)
    if done.returncode:
        sys.stderr.write(f"{url}: curl exit {done.returncode}\n")
        sys.exit(done.returncode)
    return done.stdout


def unpack(directory: Path, archive: Archive) -> None:
    """Move the files of a release archive, but documents, into `directory`."""
    path, digest = archive
    with tempfile.TemporaryDirectory() as tmp:
        file = Path(tmp, path.rsplit("/", 1)[-1])
        download(f"https://github.com/{path}", file)
        verify(file, digest)
        unpacked = Path(tmp, "unpacked")
        unpacked.mkdir()
        # A relative path, as GNU tar takes the C: of another for a host.
        extract = "unzip -q" if file.suffix == ".zip" else "tar -xf"
        lib.run(extract, f"../{file.name}", cwd=unpacked)
        directory.mkdir(parents=True, exist_ok=True)
        for found in unpacked.rglob("*"):
            document = found.suffix == ".md" or found.name.startswith("LICENSE")
            if found.is_file() and not document:
                # Never written in place: it may be running.
                (directory / found.name).unlink(missing_ok=True)
                shutil.move(found, directory / found.name)


def crate(spec: str) -> Path:
    """Unpack crate NAME@VERSION from crates.io, checked as cargo checks it.

    It goes into target/tools/NAME-VERSION, which this returns, as a workspace of its
    own with ci/tools/NAME/Cargo.lock; the crates that locks are fetched.
    """
    name, version = spec.split("@")
    # The crates.io index path of the name.
    short = {1: "1", 2: "2", 3: f"3/{name[0]}"}
    index = short.get(len(name), f"{name[:2]}/{name[2:4]}")
    digest = ""
    for line in download(f"https://index.crates.io/{index}/{name}").splitlines():
        release: dict[str, object] = json.loads(line)
        if release["vers"] == version:
            digest = str(release["cksum"])
    if not digest:
        sys.exit(f"no {spec} on crates.io")
    directory = TOOLS / f"{name}-{version}"
    archive = TOOLS / f"{name}-{version}.crate"
    TOOLS.mkdir(parents=True, exist_ok=True)
    download(f"https://static.crates.io/crates/{name}/{archive.name}", archive)
    verify(archive, digest)
    if directory.exists():
        shutil.rmtree(directory)
    lib.run("tar -xzf", archive.name, cwd=TOOLS)
    with (directory / "Cargo.toml").open("a", encoding="utf-8") as file:
        file.write("\n[workspace]\n")
    shutil.copy(Path("ci/tools", name, "Cargo.lock"), directory)
    lib.run("cargo fetch --locked --manifest-path", directory / "Cargo.toml")
    return directory


def build(spec: str) -> None:
    """Build and install crate NAME@VERSION from ci/tools/NAME/Cargo.lock."""
    lib.run("cargo install --locked --path", crate(spec))


def fetch(spec: str, *archives: Archive) -> None:
    """Install crate NAME@VERSION from this system's release archive, or build it.

    An archive takes seconds, building CI minutes.
    """
    if PLATFORM is None:
        build(spec)
    else:
        unpack(BIN, archives[PLATFORM])


def tool(name: str, *archives: Archive) -> None:
    """Install a tool, not a crate, into target/bin from its Linux or macOS archive."""
    if PLATFORM is None or len(archives) <= PLATFORM:
        sys.exit(f"no {name} for {SYSTEM}")
    unpack(Path("target/bin"), archives[PLATFORM])


def wheels() -> None:
    """Fetch the wheels of requirements-dev.txt, for pip install --no-index."""
    lib.run(
        "python3 -m pip download -q -d target/python --require-hashes "
        "--only-binary :all: -r bindings/python/requirements-dev.txt"
    )


def npx_cache(package: str) -> None:
    """Fetch an npm package, by exact version, a check runs with npx --offline."""
    lib.run("npx -y -p", package, "-c", "exit 0", stdin="")


def use_node_24() -> None:
    """Put the runner's newest Node.js 24 on the PATH, of this and of later steps."""
    cache = Path(os.environ["RUNNER_TOOL_CACHE"], "node")
    # 24.MINOR.PATCH/ARCHITECTURE, on Linux and macOS with a bin.
    found = [
        directory
        for pattern in ("24.*/*/bin", "24.*/*")
        for directory in cache.glob(pattern)
        if any((directory / node).is_file() for node in ("node", "node.exe"))
    ]
    if not found:
        sys.exit(f"no Node.js 24 in {cache}")

    def version(directory: Path) -> tuple[list[int], str]:
        number = directory.relative_to(cache).parts[0]
        return [int(part) for part in number.split(".")], str(directory)

    newest = max(found, key=version)
    os.environ["PATH"] = f"{newest}{os.pathsep}{os.environ['PATH']}"
    with Path(os.environ["GITHUB_PATH"]).open("a", encoding="utf-8") as file:
        file.write(f"{newest}\n")


def node_npm() -> None:
    """Exit, naming npm, unless node's directory holds npm."""
    # GitHub's Windows runner defaults to an older Node.js; its tool cache holds 24.
    old = "if (parseInt(process.versions.node, 10) < 24) process.exit(1)"
    if os.environ.get("GITHUB_PATH") and lib.status("node -e", old):
        use_node_24()
    node = shutil.which("node")
    if node is None or not Path(node).with_name("npm").is_file():
        sys.exit(f"no npm beside node {node or ''}")


def deny(area: str) -> None:
    """Install cargo-deny and refresh what it reads offline."""
    fetch(
        "cargo-deny@0.22.3",
        (
            "EmbarkStudios/cargo-deny/releases/download/0.22.3/cargo-deny-0.22.3-x86_64-unknown-linux-musl.tar.gz",
            "f035cdae94653ba549241b4ef9e442b35649e9f7f5c1ee462381571763a9ff8c",
        ),
        (
            "EmbarkStudios/cargo-deny/releases/download/0.22.3/cargo-deny-0.22.3-aarch64-apple-darwin.tar.gz",
            "be9bf38764d7b87998a27cd1897e507161bd6ac18fca12609cb292b6853ba4c9",
        ),
        (
            "EmbarkStudios/cargo-deny/releases/download/0.22.3/cargo-deny-0.22.3-x86_64-pc-windows-msvc.tar.gz",
            "244ce1116e926a0c16dec32fffcaac92f6580c14768c8609c3be6861291d724c",
        ),
    )
    if area != "dependency-licenses":
        # The advisory database.
        lib.run("cargo deny --locked fetch db")
    if area == "tool-dependencies":
        for _, name, version in lib.tool_crates():
            crate(f"{name}@{version}")


def vet() -> None:
    """Install cargo-vet."""
    fetch(
        "cargo-vet@0.10.5",
        (
            "mozilla/cargo-vet/releases/download/v0.10.5/cargo-vet-x86_64-unknown-linux-gnu.tar.xz",
            "b4f365ae6acf5f4600e3d4f39102e1ea01228e8b91690ca928324a0aadc267ae",
        ),
        (
            "mozilla/cargo-vet/releases/download/v0.10.5/cargo-vet-aarch64-apple-darwin.tar.xz",
            "fdbd9cdff575bb3f326482d9e899c13236c90714291fce623c2afee0832d81da",
        ),
        (
            "mozilla/cargo-vet/releases/download/v0.10.5/cargo-vet-x86_64-pc-windows-msvc.zip",
            "971edf0626422562956d7a5903747a50fc540a309304092d4362343538ea3f3e",
        ),
    )


def licenses() -> None:
    """Fetch the licenses of this file's tool crates and of the Python packages."""
    # ci/dependencies.py reads the crates' as it does the locked ones.
    for _, name, version in lib.tool_crates():
        spec = f"{name}@{version}"
        lib.run("cargo info", spec, stdin="", stdout=subprocess.DEVNULL)
    lib.run("python3 -I ci/python-dependencies.py fetch")


def fuzz() -> None:
    """Install cargo-fuzz and ci/fuzz.py's nightly."""
    build("cargo-fuzz@0.13.2")
    text = Path("ci/fuzz.py").read_text(encoding="utf-8")
    nightly = re.search(r'^NIGHTLY = "(.+)"$', text, re.MULTILINE)
    if not nightly:
        sys.exit("ci/fuzz.py: no NIGHTLY")
    install = "rustup toolchain install --no-self-update --profile minimal"
    lib.run(install, str(nightly[1]))


def javascript(area: str) -> None:
    """Install what builds and checks the WebAssembly package or the website."""
    lib.run("rustup target add wasm32-unknown-unknown")
    fetch(
        "wasm-bindgen-cli@0.2.130",
        (
            "wasm-bindgen/wasm-bindgen/releases/download/0.2.130/wasm-bindgen-0.2.130-x86_64-unknown-linux-musl.tar.gz",
            "9687f3bb551b9f66f37ed32a40d7913a00f7962db653054e56857bc306c3227f",
        ),
        (
            "wasm-bindgen/wasm-bindgen/releases/download/0.2.130/wasm-bindgen-0.2.130-aarch64-apple-darwin.tar.gz",
            "b90ddb9357f584b1af897d58ad77e4cce2b48fc17e2a967bc249a87f72809444",
        ),
        (
            "wasm-bindgen/wasm-bindgen/releases/download/0.2.130/wasm-bindgen-0.2.130-x86_64-pc-windows-msvc.tar.gz",
            "844d23f1b56097549b936dd2e0d561fadebc1e8c9e985d5068b6b919654104ad",
        ),
    )
    npx_cache("typescript@7.1.2")
    if area in {"docs-javascript", "javascript"}:
        npx_cache("prettier@3.10.3")
    if area == "website":
        npx_cache("pnpm@12.30.1")
        install = "npx --offline -y pnpm@12.30.1 install --frozen-lockfile"
        lib.run(install, cwd="website")


def ruff() -> None:
    """Install ruff and fetch mypy."""
    wheels()
    tool(
        "ruff",
        (
            "astral-sh/ruff/releases/download/0.17.8/ruff-x86_64-unknown-linux-gnu.tar.gz",
            "eb8f0373b712c82e328f85665d1db98ca3442c7e3a7bf6ba64bc9cbaaf94d5d5",
        ),
        (
            "astral-sh/ruff/releases/download/0.17.8/ruff-aarch64-apple-darwin.tar.gz",
            "4a03725c823daa642e533db3a50b8d76b11149626ec39b0bcc1ad4b356704f5b",
        ),
    )


def actionlint() -> None:
    """Install actionlint."""
    tool(
        "actionlint",
        (
            "rhysd/actionlint/releases/download/v1.7.12/actionlint_1.7.12_linux_amd64.tar.gz",
            "8aca8db96f1b94770f1b0d72b6dddcb1ebb8123cb3712530b08cc387b349a3d8",
        ),
        (
            "rhysd/actionlint/releases/download/v1.7.12/actionlint_1.7.12_darwin_arm64.tar.gz",
            "aba9ced2dee8d27fecca3dc7feb1a7f9a52caefa1eb46f3271ea66b6e0e6953f",
        ),
    )


def website_advisories() -> None:
    """Save the report and status of pnpm audit, which has no offline mode."""
    npx_cache("pnpm@12.30.1")
    Path("target").mkdir(exist_ok=True)
    with Path("target/website-advisories.txt").open("wb") as report:
        status = lib.status(
            "npx --offline -y pnpm@12.30.1 audit --audit-level low",
            cwd="website",
            stdout=report,
            stderr=subprocess.STDOUT,
        )
    Path("target/website-advisories.status").write_text(f"{status}\n", encoding="utf-8")


def matches(area: str, patterns: str) -> bool:
    """Return whether one of `patterns` matches `area`."""
    return any(fnmatchcase(area, pattern) for pattern in patterns.split())


def install_python(area: str) -> None:
    """Install what an area of Python tools or scripts needs."""
    if area in {"corpus", "python"}:
        wheels()
    elif area in {"docs-python", "ruff", "workflows"}:
        ruff()
        if area == "workflows":
            actionlint()
    elif area == "hook":
        # The tools of the lints hook.py check runs.
        lib.run("python3 ci/setup.py mods ruff")
    elif area == "website-dependencies":
        lib.run("python3 -I ci/website-dependencies.py fetch")


def install_languages(area: str) -> None:
    """Check Node.js and install Rust and the locked crates, where needed."""
    if matches(
        area, "docs-javascript javascript javascript-* mods website website-advisories"
    ):
        node_npm()
    if matches(
        area,
        "advisories audits benchmark ci-notices core core-* dependencies "
        "dependency-licenses docs-* fuzz javascript javascript-* memory memory-* "
        "python tool-dependencies website",
    ):
        with tempfile.TemporaryDirectory() as tmp:
            base = lib.base_tree(Path(tmp)) if area == "benchmark" else None
            for tree in (Path(), base) if base else (Path(),):
                # rust-toolchain.toml's.
                lib.run("rustup toolchain install --no-self-update", cwd=tree)
                lib.run("cargo fetch --locked", cwd=tree)


def install(area: str) -> None:
    """Install what an area needs."""
    # A fuzz area of ci/fuzz-areas.txt sets up as fuzz.
    if area in {row[0] for row in lib.fuzz_rows()}:
        area = "fuzz"
    install_languages(area)
    if area in {"advisories", "dependency-licenses", "tool-dependencies"}:
        deny(area)
    elif area == "audits":
        vet()
    elif area == "dependencies":
        licenses()
    elif area == "fuzz":
        fuzz()
    elif matches(area, "docs-javascript javascript javascript-* website"):
        javascript(area)
    elif area == "mods":
        npx_cache("prettier@3.10.3")
    elif area == "website-advisories":
        website_advisories()
    else:
        install_python(area)


def main() -> None:
    """Set up each area, naming the one that fails."""
    os.chdir(lib.ROOT)
    areas = sys.argv[1:]
    if not areas:
        areas = lib.output("python3 ci/areas.py", stdin="ci/check.py\n").splitlines()
    for area in areas:
        try:
            install(area)
        except BaseException:
            sys.stderr.write(f"setup failed: {area}\n")
            raise


main()
