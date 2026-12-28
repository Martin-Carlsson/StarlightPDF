# Rules

1. **Ship as few dependencies as reasonably possible.** When changing the Rust core (`core/`), prefer a solution that adds no dependencies. Remove avoidable dependencies as you work. Count both direct and transitive crates.
2. **Strictest settings, always.** Enable every compiler and linter check at its strictest level. Warnings are errors. Never disable, suppress or weaken a check to make code pass.
3. **Shortest text, always.** Answer the user with as little text as possible. The same goes for code comments and documentation.

## Dependencies

### Rust core

- Start with the Rust standard library and existing project code. Write small, straightforward functionality here. Avoid adding a crate for convenience.
- Use established Rust ecosystem crates when they are the standard choice for the job. Otherwise, add or keep a crate only when implementing and maintaining the functionality here would be disproportionately costly or risky.
- Review the dependency tree when adding a crate or enabling a feature. Among equally suitable solutions, choose the one that ships fewer crates.
- Enable only the features needed. Keep external calls localized and use them only for the work that justifies the dependency. Remove unused features and crates.

### Other code and tooling

The minimization rule excludes the website, language bindings, CI and development, build, test, packaging and deployment tools in every language. Use standard tools for their intended purposes. Other dependencies need a strong reason, such as substantial implementation effort or risk.

### Dependency checks

- Require a permissive license allowed by `deny.toml`, a reason in the manifest, a source audit in `supply-chain/` and no advisories. The license exceptions are shellcheck (GPL-3.0) and mypy's dependencies, which run only in checks and never ship.
- For bundled data in `core/data/`, require instead a `REUSE.toml` annotation, a README row with a reason and notices in `core/THIRD-PARTY-NOTICES.txt`.
- For the website (`website/`, npm), require exact versions, a lockfile, the `deny.toml` license list, an advisory check and a README row with a reason per direct dependency. No source audit per version is required. License exceptions are `lightningcss` and its platform packages (MPL-2.0), `@img/sharp-*` (LGPL-3.0-or-later), `graceful-fs` (BlueOak-1.0) and `@speed-highlight/core` (CC0-1.0).
- Nothing from Adobe (file, data, font, code or text), whatever its license. Otherwise write it or ask.

# Documentation

## GLOSSARY.md

```md
**Term**:
{One or two sentences on what it is.}
_Avoid_: {rejected synonyms}
```

- One term per concept.
- Project-specific terms only.
- Group related terms under subheadings.

## .architecture-decisions/

- A file covers one topic and holds every decision on it: a title, then per decision its context, the decision and why.
- Add a decision to the existing file on its topic; make a new file only when none covers it.
- Name files `descriptive-slug.md`, unnumbered, so the name alone tells an agent the topic.
- Each file stands alone; never build on another file.
- When a decision changes, rewrite it in place; when it no longer applies, delete it, or the file if it was the last. Never add a superseding one.
- Record only decisions that are hard to reverse, surprising without context and a real trade-off.

# Testing

- **Test what matters.** Add a test only where it guards behaviour that could break unnoticed; one good test beats many. Never add a test that repeats another or checks wording. A bug fix in code starts with a test that fails without the fix.
- **Public API first.** Test behaviour through the public API; test internals directly only where a standard publishes test vectors.
- **Cite the spec.** Where a test verifies a standard, name the standard and clause.
- **Round-trip.** Whatever the library writes, it must read back with the same content.
- **Corpus.** Valid and malformed test files live in `tests/corpus/`. Every file is made by this project; never add a file created by someone else.
- **Independent expectations.** Expected values come from a standard or from reasoning that shares no code with the library; never copy them from its output.
- **Fuzz every parser.** Untrusted input must never crash, hang or exhaust memory. Each corpus file replays in under 1 s, with no allocation over 256 MB and at most 2048 MB resident. Every finding becomes a corpus file.
- **Deterministic.** No network, clock, randomness or dependence on test order.
- **One conformance suite.** Shared cases are data files that every language binding runs.
- **Never weaken a test.** Don't skip, loosen or delete a test to make it pass; fix the code.
- **Changed code only.** CI runs a test or check only when the pull request changes code it covers or depends on.
- **Fast CI.** Every CI job, on every OS, finishes within 10 minutes.
- **Test dependencies.** Follow the tooling policy and dependency checks above. Rule 2 applies to test code.

# Releases

- **Trunk-based.** `main` is the only long-lived branch.
- **Nightly.** Automation tags `main` as `nightly-YYYY-MM-DD` at 22:00 UTC.
- **Release.** Only a human promotes a nightly to `vX.Y.Z`.
