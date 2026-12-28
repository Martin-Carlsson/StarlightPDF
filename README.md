# StarlightPDF 🌟

An open-source PDF library that aims to cover everything you can do with a PDF: read, extract, create, edit, sign, render and optimize.

Website: [starlightpdf.com](https://starlightpdf.com)

> **Project status:** StarlightPDF is at the vision stage, with no release yet; many public methods fail with `NotImplemented`. The lists below describe where the project is going, and the status markers show how far each part has come.

## Legend

| Status | Meaning |
| --- | --- |
| ✅ | Done |
| 👨‍💻 | In progress |
| 🔜 | Next up |
| 💤 | Backlog |

## Languages

StarlightPDF will be available as a dependency in:

| Status | Language | Package source |
| --- | --- | --- |
| 👨‍💻 | Rust | crates.io |
| 💤 | C and C++ | C API, vcpkg, Conan |
| 👨‍💻 | Python | PyPI |
| 💤 | .NET (C#, F#, VB.NET) | NuGet |
| 💤 | Go | Go modules |
| 💤 | Java, Kotlin, Scala | Maven Central |
| 👨‍💻 | JavaScript and TypeScript (Node.js, browser) | npm, WebAssembly |
| 💤 | Swift and Objective-C | Swift Package Manager, CocoaPods |
| 💤 | Dart and Flutter | pub.dev |
| 🔜 | PHP | Packagist |
| 💤 | Ruby | RubyGems |
| 💤 | R | CRAN |
| 💤 | Julia | General registry |
| 💤 | Elixir and Erlang | Hex |
| 💤 | Perl | CPAN |
| 💤 | Lua | LuaRocks |
| 💤 | Haskell | Hackage |
| 💤 | Zig | Zig package manager |
| 💤 | Any other language | Command-line tool |

## Architecture

All logic is written once, in a Rust core crate. Four interfaces are to expose it; so far only the PyO3 and WebAssembly bindings exist:

| Interface | Tool | For |
| --- | --- | --- |
| C API | `extern "C"`, cbindgen header | Most listed languages |
| Native bindings | PyO3, UniFFI | Python (PyO3), Swift and Kotlin (UniFFI) |
| WebAssembly | wasm-bindgen | JavaScript (Node.js, browser) |
| Command line | Standalone command-line tool | Everything else |

A release builds prebuilt wheels per platform and the npm package, and publishes the wheels to PyPI.

Design decisions are recorded in [`.architecture-decisions/`](.architecture-decisions/).

## Features

### Reading and inspecting

- 👨‍💻 **Open and parse:** from file, stream or memory; password-protected files; lazy loading of large files
- 👨‍💻 **Document info:** page count, PDF version, page sizes, fonts used, embedded files, encryption status
- 👨‍💻 **Metadata:** read title, author, subject, keywords, dates; XMP metadata
- 👨‍💻 **Structure access:** raw objects, streams, cross-reference table, document catalog
- 💤 **Validation:** check a file against the PDF specification and report errors
- 👨‍💻 **Repair:** recover damaged or malformed files, rebuild the cross-reference table

### Content extraction

- ✅ **Text:** plain text, text with positions, fonts and colors, reading-order reconstruction
- 💤 **Layout analysis:** words, lines, paragraphs, columns, headings
- 💤 **Tables:** detect and extract to rows and columns
- 💤 **Images:** extract embedded images in original format, or convert on export to PNG, JPEG, TIFF, HEIC/HEIF
- 👨‍💻 **Other content:** vector graphics, attachments, links, bookmarks, form data, annotations, embedded fonts
- 👨‍💻 **Conversion out:**
  - ✅ Plain text, Markdown, HTML
  - 💤 XML, JSON, Word, Excel
- 💤 **OCR:** recognize text in scanned pages, add a searchable text layer
- ✅ **Search:** find text, regular expressions, return hit positions

### Page operations

- 👨‍💻 **Combine and divide:** merge files, split by page, range, size or bookmark, extract pages
- 👨‍💻 **Arrange:** reorder, delete, duplicate, insert blank pages, insert pages from other files
- ✅ **Transform:** rotate, crop, resize, scale, change page boxes (media, crop, bleed, trim, art)
- 👨‍💻 **Imposition:** N-up (several pages per sheet), booklets, posters, tiling
- 💤 **Superimpose:** place one page over or under another (letterheads, backgrounds)

### Creating content

- 👨‍💻 **Text:** fonts, sizes, colors, alignment, wrapping, right-to-left and vertical scripts, CJK
- 👨‍💻 **Fonts:** standard fonts, TrueType and OpenType embedding, subsetting, fallback
- 👨‍💻 **Graphics:** lines, shapes, paths, curves, fills, gradients, patterns, transparency, blend modes, clipping
- 👨‍💻 **Images:** masks and transparency, and these formats:
  - 👨‍💻 Common raster: JPEG, PNG, GIF, BMP, TIFF
  - 💤 Modern raster: WebP, HEIC/HEIF, AVIF, JPEG XL, JPEG 2000
  - 💤 Vector: SVG, EPS, EMF, WMF
  - 💤 Scanning and fax: JBIG2, CCITT Group 3 and 4, multi-page TIFF
  - 💤 Camera RAW: DNG, CR2, CR3, NEF, ARW, ORF, RAF, RW2
  - 💤 Professional and print: PSD, OpenEXR, Radiance HDR, DPX
  - 💤 Medical: DICOM
  - 💤 Legacy and other: ICO, TGA, PCX, PNM (PBM, PGM, PPM), XBM, XPM, DDS, QOI
- 👨‍💻 **Image handling:** EXIF orientation, ICC color profiles, HDR and 10-bit to standard conversion, multi-image files (HEIF sequences, multi-page TIFF), Live Photo stills
- 💤 **Layout engine:** paragraphs, tables, lists, columns, automatic page breaks, headers, footers, page numbers
- 💤 **Generators:** table of contents, barcodes, QR codes, charts
- 💤 **Conversion in:** from HTML and CSS, Markdown, Office documents, templates, and images (JPEG, PNG, TIFF, HEIC/HEIF), including many images into one PDF

### Editing existing content

- 👨‍💻 **Add:** text, images and shapes on existing pages
- ✅ **Stamps:** watermarks, headers, footers, page numbers, Bates numbering
- 👨‍💻 **Change:** edit text in place, find and replace text, replace or remove images, edit vector objects
- 👨‍💻 **Redaction:** permanently remove content, not just cover it
- 💤 **Flatten:** merge annotations, form fields, layers or transparency into the page
- 👨‍💻 **Metadata:** write or strip document info and XMP

### Navigation and interactivity

- 👨‍💻 **Bookmarks:** create, edit, delete, nest
- 👨‍💻 **Links:** internal links, web links, named destinations
- 💤 **Viewer settings:** page labels, opening page, layout and zoom, viewer preferences
- 💤 **Actions:** JavaScript, page transitions, article threads
- 💤 **Rich content:** layers (optional content), embedded multimedia, 3D

### Annotations

- ✅ **Markup:** highlight, underline, strikeout, squiggly
- 👨‍💻 **Notes and shapes:** sticky notes, free text, lines, arrows, rectangles, ink
- 👨‍💻 **Other types:** stamps, file attachments, redaction marks, popups
- 👨‍💻 **Management:** read, add, edit, delete, flatten, import and export (FDF, XFDF), appearance generation

### Forms

- 💤 **Fields:** text, checkbox, radio, dropdown, list, button, signature
- 💤 **Use:** read values, fill, flatten, import and export data (FDF, XFDF, XML, JSON)
- 💤 **Build:** create and edit fields, formatting, validation, calculation scripts
- 💤 **Legacy:** XFA forms

### Security

- 👨‍💻 **Encryption:** RC4, AES-128, AES-256; user and owner passwords; certificate-based
- 👨‍💻 **Permissions:** restrict printing, copying, editing, form filling
- 👨‍💻 **Decryption:** remove protection with the password
- 💤 **Sanitizing:** remove hidden data, scripts, metadata, attachments

### Digital signatures

- 👨‍💻 **Sign:** certificate signatures, visible or invisible, multiple signatures
  - 👨‍💻 incremental saves that keep signatures valid
- 👨‍💻 **Advanced:** timestamps, long-term validation, PAdES levels, certification signatures
- 👨‍💻 **Hardware:** smart cards, HSMs, remote signing services
- 👨‍💻 **Verify:** validate signatures, certificate chains, revocation, detect changes after signing

### Standards and compliance

- 💤 **Archiving:** PDF/A creation, conversion, validation
- 💤 **Accessibility:** PDF/UA, tagged PDF, structure tree, alt text, reading order
- 💤 **Print:** PDF/X, output intents, ICC color profiles
- 💤 **Other:** PDF/E, PDF/VT, PDF 2.0, ZUGFeRD and Factur-X e-invoices

### Rendering and printing

- 👨‍💻 **Rasterize:** pages to PNG and JPEG; thumbnails; chosen DPI; RGB and grayscale
  - 💤 TIFF, HEIC/HEIF, CMYK
- 💤 **Vector export:** to SVG, PostScript
- 💤 **Print:** send to a printer, with tray, duplex and scaling options
- 👨‍💻 **Display:** annotation and form field appearances, layer visibility
  - 💤 viewer components

### Optimization

- 👨‍💻 **Compress:** streams, object streams, image downsampling and recompression
- 👨‍💻 **Clean up:** remove unused objects, duplicate fonts and images, subset fonts
- 💤 **Linearize:** fast web view
- 💤 **Convert:** color spaces (RGB, CMYK, grayscale), PDF version

### Attachments and packaging

- 💤 **Embedded files:** add, extract, remove
- 💤 **Portfolios:** PDF collections, associated files

### Comparison and analysis

- 💤 **Diff:** compare two files by text, visually or by structure
- 💤 **Preflight:** check fonts, images, colors and print readiness

### Engineering properties

- 💤 **Performance:** streaming, low memory use, thread safety, async, batch processing
  - 👨‍💻 incremental updates
- 💤 **Deployment:** minimal, audited dependencies, cross-platform, WebAssembly, command-line tool
- 💤 **Robustness:** tolerance of malformed files, safe handling of untrusted input

## Working with Claude Code

| Command | What it does |
| --- | --- |
| `/issue <description>` | Drafts a bug or feature issue. |
| `/build [issue number]` | Builds the issue, opens a pull request and merges it when the merge command's conditions hold; refuses one blocked by an open issue or labelled `building` by another build, and starts none on tracked changes, a branch `<number>-*` or a build skill other than `main`'s. Without a number, labels `building` and builds the lowest open `build-ready` issue you opened that is neither blocked nor labelled. |

`/build` shows a progress pane, enabled and kept up to date by `.claude/settings.json`. Install it if missing:

```
claude plugin install build-voyage --marketplace Martin-Carlsson/StarlightPDF
```

`main` accepts only signed commits. To sign locally, add your SSH key on GitHub as a *Signing Key*.

## Contributing

StarlightPDF is just getting started, and contributions are welcome. Open an issue to discuss a feature from the list above before starting work on it, so effort isn't duplicated.

Before pushing, run `sh ci/setup.sh` once, then `sh ci/check.sh <area>` for each area CI runs. To run one conformance case from `tests/conformance/`, set `STARLIGHTPDF_CASE=<file>.tsv:<line>`, or to a case's `tests/corpus/` path for every case with that path.

## Releasing

To promote a nightly, first merge a pull request that sets `version` in `Cargo.toml`'s `[workspace.package]` to the new `X.Y.Z` and wait for that night's `nightly-YYYY-MM-DD` tag. Then, under Actions, run *Promote a nightly to a release* on `main` with that tag and version. It checks that the tag is on `main`, that CI passed on its commit and that the version is that commit's and above every release; builds the wheels and the npm package; uploads the wheels to PyPI; then tags the commit `vX.Y.Z` and publishes a GitHub release with them. It publishes nothing to npm. If the upload fails, re-run the failed jobs: a new run builds different wheels, which PyPI refuses under the same names.

## Legal

### License

StarlightPDF is released under the [Apache License 2.0](LICENSE). You can use it in open-source and closed-source projects, including commercial products.

Running StarlightPDF needs nothing more. To distribute the crate, the Python or the npm package, include its `THIRD-PARTY-NOTICES.txt`, which lists the licenses of the code and data built into it.

### Governing law and venue

Danish law. Copenhagen City Court.

### Dependencies

| Name | License | Links | What and why |
| --- | --- | --- | --- |
| hayro-ccitt | [Apache-2.0](https://github.com/LaurenzV/hayro/blob/HEAD/hayro-ccitt/LICENSE-APACHE) OR [MIT](https://github.com/LaurenzV/hayro/blob/HEAD/hayro-ccitt/LICENSE-MIT) | [Repository](https://github.com/LaurenzV/hayro), [crates.io](https://crates.io/crates/hayro-ccitt) | CCITT fax decoder: risky to write here; hayro-jbig2 needs it too. |
| hayro-jbig2 | [Apache-2.0](https://github.com/LaurenzV/hayro/blob/HEAD/hayro-jbig2/LICENSE-APACHE) OR [MIT](https://github.com/LaurenzV/hayro/blob/HEAD/hayro-jbig2/LICENSE-MIT) | [Repository](https://github.com/LaurenzV/hayro), [crates.io](https://crates.io/crates/hayro-jbig2) | JBIG2 decoder: large and risky to write here. |
| hayro-jpeg2000 | [Apache-2.0](https://github.com/LaurenzV/hayro/blob/HEAD/hayro-jpeg2000/LICENSE-APACHE) OR [MIT](https://github.com/LaurenzV/hayro/blob/HEAD/hayro-jpeg2000/LICENSE-MIT) | [Repository](https://github.com/LaurenzV/hayro), [crates.io](https://crates.io/crates/hayro-jpeg2000) | JPEG 2000 decoder: very large and risky to write here. |
| regex | [MIT](https://github.com/rust-lang/regex/blob/HEAD/LICENSE-MIT) OR [Apache-2.0](https://github.com/rust-lang/regex/blob/HEAD/LICENSE-APACHE) | [Repository](https://github.com/rust-lang/regex), [crates.io](https://crates.io/crates/regex) | Regular expressions for search: a matcher that is linear in the text and knows Unicode is large and risky to write here. |
| regex-automata | [MIT](https://github.com/rust-lang/regex/blob/HEAD/regex-automata/LICENSE-MIT) OR [Apache-2.0](https://github.com/rust-lang/regex/blob/HEAD/regex-automata/LICENSE-APACHE) | [Repository](https://github.com/rust-lang/regex), [crates.io](https://crates.io/crates/regex-automata) | The matching engines; needed by regex. |
| regex-syntax | [MIT](https://github.com/rust-lang/regex/blob/HEAD/regex-syntax/LICENSE-MIT) OR [Apache-2.0](https://github.com/rust-lang/regex/blob/HEAD/regex-syntax/LICENSE-APACHE) | [Repository](https://github.com/rust-lang/regex), [crates.io](https://crates.io/crates/regex-syntax) | The pattern parser; needed by regex-automata. |
| stringprep | [MIT](https://github.com/sfackler/rust-stringprep/blob/HEAD/LICENSE-MIT) OR [Apache-2.0](https://github.com/sfackler/rust-stringprep/blob/HEAD/LICENSE-APACHE) | [Repository](https://github.com/sfackler/rust-stringprep), [crates.io](https://crates.io/crates/stringprep) | SASLprep (RFC 4013) of revision 5 and 6 passwords: its Unicode tables and NFKC are large to write here. |
| unicode-bidi | [MIT](https://github.com/servo/unicode-bidi/blob/HEAD/LICENSE-MIT) OR [Apache-2.0](https://github.com/servo/unicode-bidi/blob/HEAD/LICENSE-APACHE) | [Repository](https://github.com/servo/unicode-bidi), [crates.io](https://crates.io/crates/unicode-bidi) | Bidirectional character classes; needed by stringprep. |
| unicode-normalization | ([MIT](https://github.com/unicode-rs/unicode-normalization/blob/HEAD/LICENSE-MIT) OR [Apache-2.0](https://github.com/unicode-rs/unicode-normalization/blob/HEAD/LICENSE-APACHE)) AND [Unicode-3.0](https://github.com/unicode-rs/unicode-normalization/blob/HEAD/LICENSE-UNICODE) | [Repository](https://github.com/unicode-rs/unicode-normalization), [crates.io](https://crates.io/crates/unicode-normalization) | NFKC of a password prepared as a query, which stringprep does not offer, and of searched text; also needed by stringprep. |
| unicode-properties | ([MIT](https://github.com/unicode-rs/unicode-properties/blob/HEAD/LICENSE-MIT) OR [Apache-2.0](https://github.com/unicode-rs/unicode-properties/blob/HEAD/LICENSE-APACHE)) AND [Unicode-3.0](https://github.com/unicode-rs/unicode-properties/blob/HEAD/LICENSE-UNICODE) | [Repository](https://github.com/unicode-rs/unicode-properties), [crates.io](https://crates.io/crates/unicode-properties) | General category tables; needed by stringprep. |
| tinyvec | [Zlib](https://github.com/Lokathor/tinyvec/blob/HEAD/LICENSE-ZLIB.md) OR [Apache-2.0](https://github.com/Lokathor/tinyvec/blob/HEAD/LICENSE-APACHE.md) OR [MIT](https://github.com/Lokathor/tinyvec/blob/HEAD/LICENSE-MIT.md) | [Repository](https://github.com/Lokathor/tinyvec), [crates.io](https://crates.io/crates/tinyvec) | Small vectors without `unsafe`; needed by unicode-normalization. |
| Foxit fonts | [BSD-3-Clause](https://pdfium.googlesource.com/pdfium/+/7febbd6a8148712538cee229965ec27e39a405ec/LICENSE) | [Repository](https://pdfium.googlesource.com/pdfium/+/7febbd6a8148712538cee229965ec27e39a405ec/core/fxge/fontdata/chromefontdata/) | Rendering: PDFium chromium/8212's stand-ins for the 14 standard fonts, for text whose font is not embedded; in `core/data/fonts`. |
| Unicode Character Database | [Unicode-3.0](https://www.unicode.org/license.txt) | [Scripts.txt](https://www.unicode.org/Public/16.0.0/ucd/Scripts.txt) | Rendering: version 16.0's scripts, to refuse drawing text that needs a shaping engine not written here and to shape other text by its script; made from regex-syntax's copy; in `core/data/scripts.bin` and `core/data/script-tags.bin`. |
| Unicode Character Database | [Unicode-3.0](https://www.unicode.org/license.txt) | [Repository](https://www.unicode.org/Public/16.0.0/ucd/) | Rendering: version 16.0.0's bidirectional classes, to read right-to-left text in logical order and to draw it; its brackets and mirrored characters, to draw it; its joining types, to shape Arabic; and its Arabic presentation forms, to edit text written with them; in `core/data/unicode`. |
| Unicode Character Database | [Unicode-3.0](https://www.unicode.org/license.txt) | [BidiCharacterTest.txt](https://www.unicode.org/Public/16.0.0/ucd/BidiCharacterTest.txt) | Tests only: version 16.0.0's conformance test of the bidirectional algorithm; in `tests/unicode`. |
| pyo3 | [MIT](https://github.com/pyo3/pyo3/blob/HEAD/LICENSE-MIT) OR [Apache-2.0](https://github.com/pyo3/pyo3/blob/HEAD/LICENSE-APACHE) | [Repository](https://github.com/pyo3/pyo3), [crates.io](https://crates.io/crates/pyo3), [Homepage](https://pyo3.rs/) | Python binding layer; hand-written FFI would be large and unsafe. |
| pyo3-ffi | [MIT](https://github.com/pyo3/pyo3/blob/HEAD/LICENSE-MIT) OR [Apache-2.0](https://github.com/pyo3/pyo3/blob/HEAD/LICENSE-APACHE) | [Repository](https://github.com/pyo3/pyo3), [crates.io](https://crates.io/crates/pyo3-ffi), [Homepage](https://pyo3.rs/) | CPython C API declarations; needed by pyo3. |
| pyo3-macros | [MIT](https://github.com/pyo3/pyo3/blob/HEAD/LICENSE-MIT) OR [Apache-2.0](https://github.com/pyo3/pyo3/blob/HEAD/LICENSE-APACHE) | [Repository](https://github.com/pyo3/pyo3), [crates.io](https://crates.io/crates/pyo3-macros), [Homepage](https://pyo3.rs/) | pyo3's procedural macros; needed by pyo3. |
| pyo3-macros-backend | [MIT](https://github.com/pyo3/pyo3/blob/HEAD/LICENSE-MIT) OR [Apache-2.0](https://github.com/pyo3/pyo3/blob/HEAD/LICENSE-APACHE) | [Repository](https://github.com/pyo3/pyo3), [crates.io](https://crates.io/crates/pyo3-macros-backend), [Homepage](https://pyo3.rs/) | Code generation; needed by pyo3-macros. |
| pyo3-build-config | [MIT](https://github.com/pyo3/pyo3/blob/HEAD/LICENSE-MIT) OR [Apache-2.0](https://github.com/pyo3/pyo3/blob/HEAD/LICENSE-APACHE) | [Repository](https://github.com/pyo3/pyo3), [crates.io](https://crates.io/crates/pyo3-build-config), [Homepage](https://pyo3.rs/) | Finds the Python interpreter at build time; needed by pyo3 and pyo3-ffi. |
| libc | [MIT](https://github.com/rust-lang/libc/blob/HEAD/LICENSE-MIT) OR [Apache-2.0](https://github.com/rust-lang/libc/blob/HEAD/LICENSE-APACHE) | [Repository](https://github.com/rust-lang/libc), [crates.io](https://crates.io/crates/libc) | C library types and functions; needed by pyo3, pyo3-ffi, cc, jobserver and getrandom. |
| once_cell | [MIT](https://github.com/matklad/once_cell/blob/HEAD/LICENSE-MIT) OR [Apache-2.0](https://github.com/matklad/once_cell/blob/HEAD/LICENSE-APACHE) | [Repository](https://github.com/matklad/once_cell), [crates.io](https://crates.io/crates/once_cell) | One-time initialization; needed by pyo3. |
| portable-atomic | [Apache-2.0](https://github.com/taiki-e/portable-atomic/blob/HEAD/LICENSE-APACHE) OR [MIT](https://github.com/taiki-e/portable-atomic/blob/HEAD/LICENSE-MIT) | [Repository](https://github.com/taiki-e/portable-atomic), [crates.io](https://crates.io/crates/portable-atomic) | Atomic types on every target; needed by pyo3. |
| target-lexicon | [Apache-2.0](https://github.com/bytecodealliance/target-lexicon/blob/HEAD/LICENSE) WITH [LLVM-exception](https://github.com/bytecodealliance/target-lexicon/blob/HEAD/LICENSE) | [Repository](https://github.com/bytecodealliance/target-lexicon), [crates.io](https://crates.io/crates/target-lexicon) | Parses target triples; needed by pyo3-build-config. |
| proc-macro2 | [MIT](https://github.com/dtolnay/proc-macro2/blob/HEAD/LICENSE-MIT) OR [Apache-2.0](https://github.com/dtolnay/proc-macro2/blob/HEAD/LICENSE-APACHE) | [Repository](https://github.com/dtolnay/proc-macro2), [crates.io](https://crates.io/crates/proc-macro2) | Token streams for procedural macros; needed by pyo3-macros and wasm-bindgen-macro. |
| quote | [MIT](https://github.com/dtolnay/quote/blob/HEAD/LICENSE-MIT) OR [Apache-2.0](https://github.com/dtolnay/quote/blob/HEAD/LICENSE-APACHE) | [Repository](https://github.com/dtolnay/quote), [crates.io](https://crates.io/crates/quote) | Turns templates into Rust tokens; needed by pyo3-macros and wasm-bindgen-macro. |
| syn | [MIT](https://github.com/dtolnay/syn/blob/HEAD/LICENSE-MIT) OR [Apache-2.0](https://github.com/dtolnay/syn/blob/HEAD/LICENSE-APACHE) | [Repository](https://github.com/dtolnay/syn), [crates.io](https://crates.io/crates/syn) | Parses Rust source; needed by pyo3-macros and wasm-bindgen-macro. |
| heck | [MIT](https://github.com/withoutboats/heck/blob/HEAD/LICENSE-MIT) OR [Apache-2.0](https://github.com/withoutboats/heck/blob/HEAD/LICENSE-APACHE) | [Repository](https://github.com/withoutboats/heck), [crates.io](https://crates.io/crates/heck) | Case conversion; needed by pyo3-macros-backend. |
| unicode-ident | ([MIT](https://github.com/dtolnay/unicode-ident/blob/HEAD/LICENSE-MIT) OR [Apache-2.0](https://github.com/dtolnay/unicode-ident/blob/HEAD/LICENSE-APACHE)) AND [Unicode-3.0](https://github.com/dtolnay/unicode-ident/blob/HEAD/LICENSE-UNICODE) | [Repository](https://github.com/dtolnay/unicode-ident), [crates.io](https://crates.io/crates/unicode-ident) | Identifier character tables; needed by proc-macro2, syn and wasm-bindgen-shared. |
| wasm-bindgen | [MIT](https://github.com/wasm-bindgen/wasm-bindgen/blob/HEAD/LICENSE-MIT) OR [Apache-2.0](https://github.com/wasm-bindgen/wasm-bindgen/blob/HEAD/LICENSE-APACHE) | [Repository](https://github.com/wasm-bindgen/wasm-bindgen), [crates.io](https://crates.io/crates/wasm-bindgen), [Homepage](https://wasm-bindgen.github.io/wasm-bindgen/) | WebAssembly glue; hand-written glue needs `unsafe`. |
| js-sys | [MIT](https://github.com/wasm-bindgen/wasm-bindgen/blob/HEAD/LICENSE-MIT) OR [Apache-2.0](https://github.com/wasm-bindgen/wasm-bindgen/blob/HEAD/LICENSE-APACHE) | [Repository](https://github.com/wasm-bindgen/wasm-bindgen/tree/master/crates/js-sys), [crates.io](https://crates.io/crates/js-sys), [Homepage](https://wasm-bindgen.github.io/wasm-bindgen/) | JavaScript built-in types; needed with wasm-bindgen. |
| wasm-bindgen-macro | [MIT](https://github.com/wasm-bindgen/wasm-bindgen/blob/HEAD/LICENSE-MIT) OR [Apache-2.0](https://github.com/wasm-bindgen/wasm-bindgen/blob/HEAD/LICENSE-APACHE) | [Repository](https://github.com/wasm-bindgen/wasm-bindgen), [crates.io](https://crates.io/crates/wasm-bindgen-macro), [Homepage](https://wasm-bindgen.github.io/wasm-bindgen/) | wasm-bindgen's procedural macros; needed by wasm-bindgen. |
| wasm-bindgen-macro-support | [MIT](https://github.com/wasm-bindgen/wasm-bindgen/blob/HEAD/LICENSE-MIT) OR [Apache-2.0](https://github.com/wasm-bindgen/wasm-bindgen/blob/HEAD/LICENSE-APACHE) | [Repository](https://github.com/wasm-bindgen/wasm-bindgen), [crates.io](https://crates.io/crates/wasm-bindgen-macro-support), [Homepage](https://wasm-bindgen.github.io/wasm-bindgen/) | Code generation; needed by wasm-bindgen-macro. |
| wasm-bindgen-shared | [MIT](https://github.com/wasm-bindgen/wasm-bindgen/blob/HEAD/LICENSE-MIT) OR [Apache-2.0](https://github.com/wasm-bindgen/wasm-bindgen/blob/HEAD/LICENSE-APACHE) | [Repository](https://github.com/wasm-bindgen/wasm-bindgen), [crates.io](https://crates.io/crates/wasm-bindgen-shared), [Homepage](https://wasm-bindgen.github.io/wasm-bindgen/) | Data shared by the macros and wasm-bindgen-cli; needed by wasm-bindgen and wasm-bindgen-macro-support. |
| rustversion | [MIT](https://github.com/dtolnay/rustversion/blob/HEAD/LICENSE-MIT) OR [Apache-2.0](https://github.com/dtolnay/rustversion/blob/HEAD/LICENSE-APACHE) | [Repository](https://github.com/dtolnay/rustversion), [crates.io](https://crates.io/crates/rustversion) | Checks the compiler version at build time; needed by wasm-bindgen. |
| bumpalo | [MIT](https://github.com/fitzgen/bumpalo/blob/HEAD/LICENSE-MIT) OR [Apache-2.0](https://github.com/fitzgen/bumpalo/blob/HEAD/LICENSE-APACHE) | [Repository](https://github.com/fitzgen/bumpalo), [crates.io](https://crates.io/crates/bumpalo) | Arena allocation; needed by wasm-bindgen-macro-support. |
| libfuzzer-sys | ([MIT](https://github.com/rust-fuzz/libfuzzer/blob/HEAD/LICENSE-MIT) OR [Apache-2.0](https://github.com/rust-fuzz/libfuzzer/blob/HEAD/LICENSE-APACHE)) AND [NCSA](https://github.com/rust-fuzz/libfuzzer/blob/HEAD/README.md#license) | [Repository](https://github.com/rust-fuzz/libfuzzer), [crates.io](https://crates.io/crates/libfuzzer-sys) | libFuzzer runtime: the standard coverage-guided fuzzer for Rust; large to write here. |
| arbitrary | [MIT](https://github.com/rust-fuzz/arbitrary/blob/HEAD/LICENSE-MIT) OR [Apache-2.0](https://github.com/rust-fuzz/arbitrary/blob/HEAD/LICENSE-APACHE) | [Repository](https://github.com/rust-fuzz/arbitrary), [crates.io](https://crates.io/crates/arbitrary) | Structured fuzz inputs; needed by libfuzzer-sys. |
| cc | [MIT](https://github.com/rust-lang/cc-rs/blob/HEAD/LICENSE-MIT) OR [Apache-2.0](https://github.com/rust-lang/cc-rs/blob/HEAD/LICENSE-APACHE) | [Repository](https://github.com/rust-lang/cc-rs), [crates.io](https://crates.io/crates/cc) | Compiles libFuzzer at build time; needed by libfuzzer-sys. |
| find-msvc-tools | [MIT](https://github.com/rust-lang/cc-rs/blob/HEAD/LICENSE-MIT) OR [Apache-2.0](https://github.com/rust-lang/cc-rs/blob/HEAD/LICENSE-APACHE) | [Repository](https://github.com/rust-lang/cc-rs), [crates.io](https://crates.io/crates/find-msvc-tools) | Finds MSVC on Windows; needed by cc. |
| jobserver | [MIT](https://github.com/rust-lang/jobserver-rs/blob/HEAD/LICENSE-MIT) OR [Apache-2.0](https://github.com/rust-lang/jobserver-rs/blob/HEAD/LICENSE-APACHE) | [Repository](https://github.com/rust-lang/jobserver-rs), [crates.io](https://crates.io/crates/jobserver) | Limits parallel compiler jobs; needed by cc. |
| shlex | [MIT](https://github.com/comex/rust-shlex/blob/HEAD/LICENSE-MIT) OR [Apache-2.0](https://github.com/comex/rust-shlex/blob/HEAD/LICENSE-APACHE) | [Repository](https://github.com/comex/rust-shlex), [crates.io](https://crates.io/crates/shlex) | Splits compiler flags; needed by cc. |
| getrandom | [MIT](https://github.com/rust-random/getrandom/blob/HEAD/LICENSE-MIT) OR [Apache-2.0](https://github.com/rust-random/getrandom/blob/HEAD/LICENSE-APACHE) | [Repository](https://github.com/rust-random/getrandom), [crates.io](https://crates.io/crates/getrandom) | Random AES initialization vectors, keys and salts (ISO 32000-2:2020, 7.6) from the operating system or, in WebAssembly, the host. |
| cfg-if | [MIT](https://github.com/rust-lang/cfg-if/blob/HEAD/LICENSE-MIT) OR [Apache-2.0](https://github.com/rust-lang/cfg-if/blob/HEAD/LICENSE-APACHE) | [Repository](https://github.com/rust-lang/cfg-if), [crates.io](https://crates.io/crates/cfg-if) | Platform-specific items; needed by getrandom, wasm-bindgen and js-sys. |
| r-efi | [MIT](https://github.com/r-efi/r-efi/blob/HEAD/AUTHORS) OR [Apache-2.0](https://github.com/r-efi/r-efi/blob/HEAD/AUTHORS) OR [LGPL-2.1-or-later](https://github.com/r-efi/r-efi/blob/HEAD/AUTHORS) | [Repository](https://github.com/r-efi/r-efi), [crates.io](https://crates.io/crates/r-efi) | UEFI definitions; needed by getrandom on UEFI. |
| cargo-deny | [MIT](https://github.com/EmbarkStudios/cargo-deny/blob/HEAD/LICENSE-MIT) OR [Apache-2.0](https://github.com/EmbarkStudios/cargo-deny/blob/HEAD/LICENSE-APACHE) | [Repository](https://github.com/EmbarkStudios/cargo-deny), [crates.io](https://crates.io/crates/cargo-deny/0.22.3) | CI tool; checks licenses and advisories. Its tree's advisories and licenses `deny.toml` refuses are allowed one by one, with reasons, in `ci/tools/cargo-deny/exceptions.toml`: it only runs; never shipped. |
| cargo-vet | [Apache-2.0](https://github.com/mozilla/cargo-vet/blob/HEAD/LICENSE-APACHE) OR [MIT](https://github.com/mozilla/cargo-vet/blob/HEAD/LICENSE-MIT) | [Repository](https://github.com/mozilla/cargo-vet), [crates.io](https://crates.io/crates/cargo-vet/0.10.5), [Homepage](https://mozilla.github.io/cargo-vet/) | CI tool; records and imports source audits. Its tree's advisories and licenses `deny.toml` refuses are allowed one by one, with reasons, in `ci/tools/cargo-vet/exceptions.toml`: it only runs; never shipped. |
| cargo-fuzz | [MIT](https://github.com/rust-fuzz/cargo-fuzz/blob/HEAD/LICENSE-MIT) OR [Apache-2.0](https://github.com/rust-fuzz/cargo-fuzz/blob/HEAD/LICENSE-APACHE) | [Repository](https://github.com/rust-fuzz/cargo-fuzz), [crates.io](https://crates.io/crates/cargo-fuzz/0.13.2) | CI tool; runs the fuzz targets. |
| wasm-bindgen-cli | [MIT](https://github.com/wasm-bindgen/wasm-bindgen/blob/HEAD/LICENSE-MIT) OR [Apache-2.0](https://github.com/wasm-bindgen/wasm-bindgen/blob/HEAD/LICENSE-APACHE) | [Repository](https://github.com/wasm-bindgen/wasm-bindgen), [crates.io](https://crates.io/crates/wasm-bindgen-cli/0.2.130), [Homepage](https://wasm-bindgen.github.io/wasm-bindgen/) | CI tool; writes the JavaScript glue. Its tree's advisories and licenses `deny.toml` refuses are allowed one by one, with reasons, in `ci/tools/wasm-bindgen-cli/exceptions.toml`: it only runs; never shipped. |
| actionlint | [MIT](https://github.com/rhysd/actionlint/blob/HEAD/LICENSE.txt) | [Repository](https://github.com/rhysd/actionlint), [pkg.go.dev](https://pkg.go.dev/github.com/rhysd/actionlint), [Homepage](https://rhysd.github.io/actionlint/) | CI tool; lints workflows. The standard tool, and large to write here. |
| shellcheck | [GPL-3.0](https://github.com/koalaman/shellcheck/blob/HEAD/LICENSE) | [Repository](https://github.com/koalaman/shellcheck), [Homepage](https://www.shellcheck.net) | CI tool; lints the shell scripts and workflow run: scripts. The standard tool. Checks only run it; never shipped. |
| actions/upload-artifact | [MIT](https://github.com/actions/upload-artifact/blob/HEAD/LICENSE) | [Repository](https://github.com/actions/upload-artifact) | CI tool; hands the release's files and save digests to later jobs. The standard tool. |
| actions/download-artifact | [MIT](https://github.com/actions/download-artifact/blob/HEAD/LICENSE) | [Repository](https://github.com/actions/download-artifact) | CI tool; collects the release's files and save digests. The standard tool. |
| prettier | [MIT](https://github.com/prettier/prettier/blob/HEAD/LICENSE) | [Repository](https://github.com/prettier/prettier), [npm](https://www.npmjs.com/package/prettier), [Homepage](https://prettier.io) | CI tool; formats the mods and the JavaScript binding. The standard tool. |
| ruff | [MIT](https://github.com/astral-sh/ruff/blob/HEAD/LICENSE) | [Repository](https://github.com/astral-sh/ruff), [PyPI](https://pypi.org/project/ruff/), [Homepage](https://docs.astral.sh/ruff) | CI tool; lints and formats the Python. The standard tool, and large to write here. |
| mypy | [MIT](https://github.com/python/mypy/blob/HEAD/LICENSE) | [Repository](https://github.com/python/mypy), [PyPI](https://pypi.org/project/mypy/), [Homepage](https://www.mypy-lang.org) | CI tool; type-checks the Python binding's stub and tests. The standard tool, and large to write here. Needs ast-serialize (MIT), librt (MIT), mypy-extensions (MIT), typing_extensions (PSF-2.0) and pathspec (MPL-2.0), the last two allowed as checks only run them; never shipped. |
| typescript | [Apache-2.0](https://github.com/microsoft/TypeScript/blob/HEAD/LICENSE.txt) | [Repository](https://github.com/microsoft/TypeScript), [npm](https://www.npmjs.com/package/typescript), [Homepage](https://www.typescriptlang.org/) | CI tool; compiles the JavaScript binding (7.1.2) and type-checks it and its tests, and locally the mods. The standard tool. Website, only runs: type-checks it and its tests. |
| svelte | MIT | [Repository](https://github.com/sveltejs/svelte), [npm](https://www.npmjs.com/package/svelte), [Homepage](https://svelte.dev) | Website: the UI framework; large to write here. |
| @sveltejs/kit | MIT | [Repository](https://github.com/sveltejs/kit), [npm](https://www.npmjs.com/package/@sveltejs/kit), [Homepage](https://svelte.dev/docs/kit) | Website: routing and prerendering; Svelte's standard app framework. |
| @ui-sdk/svelte | Apache-2.0 | [Repository](https://github.com/vercel-labs/ui), [npm](https://www.npmjs.com/package/@ui-sdk/svelte), [Homepage](https://ui-sdk.dev) | Website: accessible component behaviours; risky to write here. Beta. |
| @ui-sdk/core | Apache-2.0 | [Repository](https://github.com/vercel-labs/ui), [npm](https://www.npmjs.com/package/@ui-sdk/core), [Homepage](https://ui-sdk.dev) | Website: the cascade layers of @ui-sdk/svelte's styles, and reordering, selecting and resizing, risky to write here; needed by it too. Beta. |
| @phosphor-icons/core | MIT | [Repository](https://github.com/phosphor-icons/core), [npm](https://www.npmjs.com/package/@phosphor-icons/core), [Homepage](https://phosphoricons.com) | Website: its icons; large to draw here. |
| @mdsvex/render | MIT | [Repository](https://github.com/pngwn/MDsveX), [npm](https://www.npmjs.com/package/@mdsvex/render) | Website: renders the documentation's Markdown; large to write here. |
| @mdsvex/parse | MIT | [Repository](https://github.com/pngwn/MDsveX), [npm](https://www.npmjs.com/package/@mdsvex/parse) | Website: parses the documentation's Markdown for @mdsvex/render. |
| @speed-highlight/core | CC0-1.0 | [Repository](https://github.com/speed-highlight/core), [npm](https://www.npmjs.com/package/@speed-highlight/core) | Website, only runs: highlights the documentation's code as it is built; nothing of it is served. Large to write here. |
| tailwindcss | MIT | [Repository](https://github.com/tailwindlabs/tailwindcss), [npm](https://www.npmjs.com/package/tailwindcss), [Homepage](https://tailwindcss.com) | Website: utility CSS generated at build; the standard tool. |
| @tailwindcss/vite | MIT | [Repository](https://github.com/tailwindlabs/tailwindcss), [npm](https://www.npmjs.com/package/@tailwindcss/vite), [Homepage](https://tailwindcss.com) | Website: runs tailwindcss in Vite; Tailwind's standard Vite integration. |
| vite | MIT | [Repository](https://github.com/vitejs/vite), [npm](https://www.npmjs.com/package/vite), [Homepage](https://vite.dev) | Website, only runs: the bundler; SvelteKit requires it. |
| @sveltejs/vite-plugin-svelte | MIT | [Repository](https://github.com/sveltejs/vite-plugin-svelte), [npm](https://www.npmjs.com/package/@sveltejs/vite-plugin-svelte) | Website, only runs: compiles Svelte in Vite; SvelteKit requires it. |
| @sveltejs/adapter-static | MIT | [Repository](https://github.com/sveltejs/kit), [npm](https://www.npmjs.com/package/@sveltejs/adapter-static), [Homepage](https://svelte.dev/docs/kit/adapter-static) | Website, only runs: writes the prerendered site as static files. |
| svelte-check | MIT | [Repository](https://github.com/sveltejs/language-tools), [npm](https://www.npmjs.com/package/svelte-check) | Website, only runs: type-checks components; the standard tool. |
| @sveltejs/ts-content-mapper | MIT | [Repository](https://github.com/sveltejs/language-tools), [npm](https://www.npmjs.com/package/@sveltejs/ts-content-mapper) | Website, only runs: lets TypeScript 7 read Svelte files, which `svelte-check` requires with it. |
| @biomejs/biome | MIT OR Apache-2.0 | [Repository](https://github.com/biomejs/biome), [npm](https://www.npmjs.com/package/@biomejs/biome), [Homepage](https://biomejs.dev) | Website, only runs: lints and formats it, Svelte files through its experimental support; one tool in place of ESLint and Prettier. |
| wrangler | MIT OR Apache-2.0 | [Repository](https://github.com/cloudflare/workers-sdk), [npm](https://www.npmjs.com/package/wrangler) | Website, only runs: deploys to Cloudflare; the standard tool. |
| pnpm | MIT | [Repository](https://github.com/pnpm/pnpm), [npm](https://www.npmjs.com/package/pnpm), [Homepage](https://pnpm.io) | CI tool; installs the website's packages and blocks install scripts. |
| sv | MIT | [Repository](https://github.com/sveltejs/cli), [npm](https://www.npmjs.com/package/sv), [Homepage](https://svelte.dev/docs/cli) | Run once; scaffolds the website and adds Tailwind and `ai-tools`. |
| skills | MIT | [Repository](https://github.com/vercel-labs/skills), [npm](https://www.npmjs.com/package/skills) | Run once; installs the UI SDK skill. |
| Noto Emoji | [Apache-2.0](https://github.com/googlefonts/noto-emoji/blob/HEAD/LICENSE) | [Repository](https://github.com/googlefonts/noto-emoji) | Source of the 🌟 logo; Copyright 2013 Google, Inc. |
