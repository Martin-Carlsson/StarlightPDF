# Runs on: linux
"""Builds and tests the website.

Usage: python3 ci/check.py website [1/3|2/3|3/3|deploy]: all, a CI part, or the site to
deploy with its own tests.
"""

import re
import shutil
import sys
from pathlib import Path

import lib

# Split so that the parts take as long; a file not named here is in 3/3, and in deploy
# unless the tool's.
FIRST = "tool-(compress|crop|details|marks|panels|sheets|split).test.mts"
SECOND = "tool-(console|desk|files|keep|redact|signed).test.mts"
# Cargo's defaults: with the release's settings the slowest part would pass 10 minutes.
DEFAULTS = {
    "CARGO_PROFILE_RELEASE_CODEGEN_UNITS": "16",
    "CARGO_PROFILE_RELEASE_LTO": "false",
}


def parts(name: str) -> tuple[str, ...]:
    """Return the parts that run the test file `name`."""
    if re.fullmatch(FIRST, name):
        return ("1/3",)
    if re.fullmatch(SECOND, name):
        return ("2/3",)
    return ("3/3",) if name.startswith("tool-") else ("3/3", "deploy")


def lint() -> None:
    """Lint and type check the website, all of it before failing."""
    failed = [
        lib.status(command, cwd="website")
        for command in (
            "node_modules/.bin/biome ci --error-on-warnings",
            (
                "node_modules/.bin/svelte-check "
                "--tsconfig ./tsconfig.json --fail-on-warnings"
            ),
            # The tests and the service worker, TypeScript projects of their own.
            "node_modules/.bin/tsc -p tests/tsconfig.json",
            "node_modules/.bin/tsc -p src/service-worker",
        )
    ]
    if any(failed):
        sys.exit(1)


def build() -> None:
    """Build the site."""
    lib.run("node_modules/.bin/vite build", cwd="website")
    shutil.copy("target/website/package/LICENSE", "website/build")
    # The site's module and the npm packages in its JavaScript and CSS, which vite
    # build lists.
    lib.run(
        "python3 ci/notices.py --manifest-path Cargo.toml "
        "--package starlightpdf-javascript --target wasm32-unknown-unknown "
        "--npm target/website/npm-packages.txt "
        "--output website/build/THIRD-PARTY-NOTICES.txt"
    )


def test(*files: str) -> int:
    """Run the test `files` and return the exit status."""
    return lib.status(
        "node --test --test-reporter=./bindings/javascript/tests/reporter.mts "
        "--test-reporter-destination=stdout --test-reporter=spec "
        "--test-reporter-destination=stderr",
        *files,
    )


def main() -> None:
    """Check the part named."""
    part = "".join(sys.argv[1:])
    if part not in {"", "1/3", "2/3", "3/3", "deploy"}:
        usage = "usage: python3 ci/check.py website [1/3|2/3|3/3|deploy]\n"
        sys.stderr.write(usage)
        sys.exit(2)
    lib.need("wasm-bindgen", "website")
    lib.need_node_24()
    env = {} if part == "deploy" else DEFAULTS
    lib.run("python3 ci/wasm-package.py target/website", env=env)
    # pnpm (MIT): installs the website's packages; blocks install scripts.
    lib.run(
        "npx --offline -y pnpm@12.30.1 install --frozen-lockfile --offline",
        cwd="website",
    )
    lib.run("node_modules/.bin/svelte-kit sync", cwd="website")
    first = part in {"", "1/3"}
    if first:
        lint()
    build()
    # By itself, as the browsers of the other tests starve the dev server.
    failed = test("website/tests/dev.test.mts") if first else 0
    files = [
        path.as_posix()
        for path in sorted(Path("website/tests").glob("*.test.mts"))
        if path.name != "dev.test.mts" and part in {"", *parts(path.name)}
    ]
    if test(*files) or failed:
        sys.exit(1)


main()
