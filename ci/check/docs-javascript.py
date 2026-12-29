# Runs on: linux
"""Checks the documentation's TypeScript code.

Its declarations, against the package's types, and its examples, formatted and type
checked as the binding's tests are and run in Node.js.
"""

from pathlib import Path

import lib

OUT = "target/docs/javascript"

lib.need("wasm-bindgen", "docs-javascript")
lib.need_node_24()
lib.run("python3 ci/javascript-package.py")
types = "target/javascript/package/index.d.ts"
lib.run("python3 -I ci/docs.py generate ts", OUT, types)
packed = sorted(Path("target/javascript").glob("starlightpdf-*.tgz"))
lib.run(
    "npm install -q --offline --ignore-scripts --no-audit --no-fund --no-package-lock",
    *(f"../../javascript/{path.name}" for path in packed),
    cwd=OUT,
)
# target/ is git-ignored, which prettier would skip.
lib.run(
    "npx --offline -y prettier@3.10.3 --config bindings/javascript/.prettierrc.json "
    "--ignore-path /dev/null --check",
    f"{OUT}/fences",
)
lib.run("npx --offline -y -p typescript@7.1.2 tsc -p", OUT)
# Examples read encrypted.pdf's password from the environment, as programs should.
lib.run("python3 -I ci/docs.py run", OUT, "node", env={"PDF_PASSWORD": "user"})
