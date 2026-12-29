# Dependencies are licensed, audited and justified

Third-party code brings supply-chain risk and upkeep, but rewriting standard tools is waste. So code that ships, whatever is built into a released package, bundled data included, is written here or uses the Rust standard library; it takes a dependency only when writing it here would be large or risky to get wrong, or it is the established standard for the job. Code that never ships (tests, fuzzing, CI, linting, packaging, release) may use the standard tool for its job with no further reason. Neither bar loosens a check, as a build or test tool can still tamper with a release.

Only permissive licenses are allowed, so StarlightPDF stays usable under Apache-2.0 in closed-source products. The exceptions outside the website are shellcheck (GPL-3.0) and mypy's dependencies typing_extensions (PSF-2.0) and pathspec (MPL-2.0), which checks only run: nothing links, vendors or ships them. cargo-deny checks licenses and advisories. cargo-vet requires a source audit of every Rust package version, recorded here or imported from Mozilla, Google, Bytecode Alliance or ISRG, and no exemptions. The crates CI installs as tools pass cargo-deny over the trees locked in `ci/tools/`, but get no source audits. What a tool's tree holds that `deny.toml` refuses, an advisory, a yanked version or a license such as CDLA-Permissive-2.0 or MPL-2.0, is allowed only as listed by id or crate version, each with its reason, in `ci/tools/NAME/exceptions.toml`, since these tools only run in CI on this repository's files and never ship; one that no longer applies fails. A tool CI unpacks from its release archive is checked over the lockfile its crate ships, which for cargo-deny and cargo-vet is the one committed at the tag their releases are built from; wasm-bindgen's repository commits none, so its release binary is assumed built with the versions its crate's lockfile records. Each direct dependency's reason is a `#` comment on its manifest line.

## The website has a rule of its own

Its npm packages cannot be audited by hand, and none is in the library. So `website/` needs only exact versions in `package.json`, a lockfile, `deny.toml`'s license allow list, an advisory check of the lockfile, and a README row with the reason for each direct dependency; no source audit per version.

Four exceptions, by package name and license, as shellcheck is one: `lightningcss` and its platform packages (MPL-2.0), `@img/sharp-*` with libvips (LGPL-3.0-or-later), `graceful-fs` (BlueOak-1.0.0) and `@speed-highlight/core` (CC0-1.0). They only run at build or deploy and nothing of them is in the site. By name, so a later package under these licenses fails CI.

## Rendering bundles Apache-2.0 fonts, nothing from Adobe

Text in a font a PDF does not embed needs a font to draw in, and users should need no files of their own. So `core/data/fonts` holds a face for each of the 14 standard fonts, made from Arimo, Tinos, Cousine, Droid Serif and Noto Sans Symbols. They are taken at old versions, under Apache-2.0, StarlightPDF's own license, so the fonts add none to the packages; Arimo, Tinos, Cousine and Noto Sans Symbols have since moved to OFL-1.1, which `deny.toml` does not allow.

Each face holds only the glyphs of its character set in ISO 32000-2:2020, Annex D. The price is widths: ¯ ± µ · ÷ advance differently than in Helvetica and Times, and Symbol's and ZapfDingbats' glyphs throughout, so text without `Widths` in those can overlap or leave gaps.

Nothing from Adobe is bundled, even under a permissive license: the owner's rule. Its price is predefined CMaps, whose tables only Adobe publishes, only where the caller supplies them, and no width for a glyph the bundled fonts lack.

The data is no crate, so cargo-deny and cargo-vet do not see it: `REUSE.toml`, the README and `core/THIRD-PARTY-NOTICES.txt`, which `ci/notices.py` appends to the packages' notices, cover it, and `ci/licenses.sh` fails where they or the data name Adobe's copyright or license. `ci/bundled_data.py` writes the fonts and scripts from pinned files; CI does not rerun it. It makes the fonts with fontTools, pinned at 4.28.1: newer versions either have a known advisory or name their license only in PyPI's plain license field, which `ci/python-dependencies.py` does not read.

## Cryptography is written in the core

Decrypting PDFs, and encrypting them when saved, with the source's key or new passwords, needs AES, SHA-2, MD5 and RC4; verifying signatures needs DER, X.509 and CMS reading, SHA-1, RSA and ECDSA; signing needs DER and CMS writing, as the caller signs and the core holds no private key. They are written in the core crate, not taken from RustCrypto. They are fully specified with published test vectors. Constant time matters as little for encrypting as for decrypting, as a save runs on the caller's machine with the caller's password, and not at all for verifying, which uses public keys only. RustCrypto would add 47 crates, most to audit by hand, some only as release candidates. Randomness (initialization vectors, file key, salts) comes from getrandom.

## Password preparation and normalization are written here

Revision 5 and 6 passwords need SASLprep (RFC 4013), and they and searched text NFKC. The crates for them, stringprep and unicode-normalization, brought five to trust, audit and license, with a newer Unicode than the core's own tables. So both are written here: RFC 3454's tables in source, as they never change, and normalization and bidirectional classes on the bundled Unicode 16.0 tables, one version across the crate. The price is upkeep, and passwords prepared by 16.0 instead of RFC 3454's 3.2: 5 CJK compatibility ideographs and the code points a query keeps unassigned that 16.0 decomposes normalize differently, and 278 code points classify differently.

## Search matches regular expressions with regex

`search` takes a regular expression. A matcher linear in the text, so a hostile pattern cannot hang it, that knows Unicode is large and risky to write, so regex is a dependency, with regex-automata and regex-syntax, in every build, as search validates patterns without rendering too. Without default features, so without its faster engines and literal search, which need aho-corasick and memchr; the price is slower matching. Without `std` too, as with it Cargo locks aho-corasick and memchr although they are never built (rust-lang/cargo#10801), so regex's pool uses a spin lock and a `Regex` must only be used behind the cursor's mutex.

## Rendering takes three decoders and writes the rest

Rendering needs decoders, font parsers, a rasterizer and colour conversion. Only the JPEG 2000, JBIG2 and CCITT fax decoders are dependencies (hayro): they are large and risky to write, and forbid `unsafe`. They are unbounded on hostile input, so the core passes them only what its guards have bounded, and what the guards cannot bound fails `Unsupported`. The two CC0-1.0 ICC profiles inside hayro-jpeg2000 are accepted, as CC0 asks nothing of users.

The rest is written in the core. Type 1 must be written anyway and embedding needs the same font parsers, so not ttf-parser or skrifa; pages are rendered in bands, so not tiny-skia; ICC and JPEG are fully specified, and moxcms and zune-jpeg bring `unsafe` code.
