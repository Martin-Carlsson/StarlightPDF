"""Type-checks every mod against Claude Code's API declarations.

typescript 7.1.2 (Apache-2.0): the standard type-checker; too large to write here.
"""

import os
import pathlib
import shlex
import subprocess
import sys

TSC = shlex.split("""
npx -y -p typescript@7.1.2 tsc --noEmit
--target es2023 --lib es2023 --types '' --module esnext --moduleResolution bundler
--jsx react --jsxFactory h --jsxFragmentFactory Fragment
--strict --noUncheckedIndexedAccess --exactOptionalPropertyTypes --noImplicitReturns
--noFallthroughCasesInSwitch --noImplicitOverride --noPropertyAccessFromIndexSignature
--noUnusedLocals --noUnusedParameters
--allowUnreachableCode false --allowUnusedLabels false
--noUncheckedSideEffectImports --verbatimModuleSyntax --isolatedModules
--erasableSyntaxOnly --declaration --isolatedDeclarations
""")


def modified(file: pathlib.Path) -> int:
    """Return the time `file` last changed."""
    return file.stat().st_mtime_ns


def main() -> int:
    """Return 1 if the type-check fails, else 0."""
    tmp = os.environ.get("CLAUDE_CODE_TMPDIR") or pathlib.Path("/", "tmp")
    uid = subprocess.run(
        ["id", "-u"], check=True, stdout=subprocess.PIPE, encoding="utf-8"
    ).stdout.strip()
    root = pathlib.Path(tmp, f"claude-{uid}", "bundled-skills")
    # As the shell's *, not a hidden directory.
    found = root.glob("[!.]*/[!.]*/plugin-authoring/types/claude-code.d.ts")
    newest = max(sorted(found), key=modified, default=None)
    if newest is None:
        sys.exit(
            f"typecheck.py: no claude-code.d.ts in {root}; "
            "load the plugin-authoring skill to write it"
        )
    mods = [
        str(f)
        for f in sorted(pathlib.Path(__file__).parent.rglob("*.ts*"))
        if f.suffix in {".ts", ".tsx"} and "node_modules" not in f.parts
    ]
    if not mods:
        return 0
    done = subprocess.run(  # noqa: S603 arguments are this script's
        [*TSC, str(newest), *mods], check=False
    )
    return int(done.returncode != 0)


if __name__ == "__main__":
    sys.exit(main())
