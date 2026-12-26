# Installation

Build StarlightPDF from source for Rust, JavaScript or Python.

> No release exists yet. Nothing is on crates.io, npm or PyPI, so a registry install fails today. Build from the repository at `https://github.com/Martin-Carlsson/StarlightPDF`.

## Requirements

| Language   | Needs                                                                           |
| ---------- | ------------------------------------------------------------------------------- |
| Rust       | Rust 1.100.1 or newer                                                           |
| JavaScript | Node.js 24 or newer, or a current browser (CI tests Chrome, Firefox and Safari) |
| Python     | CPython 3.11 or newer                                                           |

Building the JavaScript or Python package also needs the Rust toolchain. CI builds and tests on Linux x86_64, macOS arm64 and Windows x64.

## Rust

Add the crate as a git dependency.

```toml
[dependencies]
starlightpdf = { git = "https://github.com/Martin-Carlsson/StarlightPDF" }
```

Or, from a clone, a path dependency on `core/`.

```toml
[dependencies]
starlightpdf = { path = "../StarlightPDF/core" }
```

An older compiler fails: `starlightpdf@0.1.0 requires rustc 1.100.1`.

## JavaScript

Build the npm package in a clone, with `rustup` and Node.js 24 with npm installed, then install the tarball into your project.

```sh
sh ci/setup.sh javascript
sh ci/javascript-package.sh
npm install /path/to/StarlightPDF/target/javascript/starlightpdf-0.1.0.tgz
```

`ci/setup.sh javascript` installs the pinned Rust toolchain, the `wasm32-unknown-unknown` target, `wasm-bindgen` and TypeScript; the build also runs Python 3.11 or newer. The package is ESM only and ships prebuilt WebAssembly, so its users need no Rust.

## Python

Install from the repository with pip. pip compiles the extension, so it needs the Rust toolchain; `rustup` picks the pinned version.

```sh
pip install "git+https://github.com/Martin-Carlsson/StarlightPDF#subdirectory=bindings/python"
```

Or from a clone:

```sh
pip install ./bindings/python
```

The result is one `abi3` wheel for every CPython from 3.11, typed (`py.typed`).

## Rendering

Rendering, conversion and signing are the optional capabilities. Rendering holds the rasterizer, the JPEG, CCITT, JBIG2 and JPEG 2000 decoders, font programs and the bundled fallback fonts; conversion needs rendering; signing holds verifying and signing. Builds without rendering below have neither conversion nor signing; in Rust they are the default features `conversion` and `signing`.

| Language   | With rendering                                           | Without rendering                                |
| ---------- | -------------------------------------------------------- | ------------------------------------------------ |
| Rust       | Default features `conversion`, `rendering` and `signing` | `default-features = false`                       |
| JavaScript | `import … from "starlightpdf"`                           | `import … from "starlightpdf/without-rendering"` |
| Python     | Always                                                   | Not available                                    |

```toml
[dependencies]
starlightpdf = { git = "https://github.com/Martin-Carlsson/StarlightPDF", default-features = false }
```

The two JavaScript entry points have the same API; the one without rendering downloads a smaller module. Without rendering, these fail with `CapabilityMissing`:

- `Page.render`
- `Page.blocks`
- `Page.text`
- `Document.search` and `Document.replace_text`
- `Document.convert_to`
- `Page.draw_text` and `Page.edit_text`
- `Document.add_font` and `Font.info`
- `Document.stamp` with `text`
- `Document.apply_redactions` when a page in scope has a redaction mark
- `Document.save` with `color_space`, `image_quality`, `image_resolution` or the `SubsetFonts` optimization
- `Signature.verify`, `Document.prepare_signature` and `PendingSignature.to_sign`, `finalize`, without signing

Check at run time with [`capabilities`](/docs/features/library#capabilities).

Rust also has the feature `work-count`. It is for tests only and outside semver.

## Releases

A release will be a promoted nightly with one version number for every language. According to the release workflow:

| Package    | Where it will be published                                                                             |
| ---------- | ------------------------------------------------------------------------------------------------------ |
| Python     | PyPI and the GitHub release, as wheels only: Linux x86_64 (`manylinux_2_34`), macOS arm64, Windows x64 |
| JavaScript | The GitHub release, as a `.tgz` to install with npm; not npm                                           |
| Rust       | Not published; use git                                                                                 |

Other platforms build from source.

## Third-party notices

Running StarlightPDF needs nothing more. To distribute the crate, the Python package or the npm package, include its `THIRD-PARTY-NOTICES.txt`, which lists the licenses of the code and data built into it. The npm package holds it at its root, the wheel in its `.dist-info/licenses/`, the crate at `core/THIRD-PARTY-NOTICES.txt`.
