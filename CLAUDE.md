# Rules

1. **Dependencies only for a strong reason.** Any crate, the core included, and build, test and CI tooling may use a dependency when writing it here would be large or risky to get wrong, or it is the standard tool for the job. It must have a permissive license (except shellcheck, GPL-3.0, and mypy's dependencies, which checks only run, never ship) and pass the checks: license allow list in `deny.toml`, a reason comment in the manifest, a source audit in `supply-chain/`, no advisories. Bundled data (`core/data/`) needs instead a `REUSE.toml` annotation, a README row with a reason and its notices in `core/THIRD-PARTY-NOTICES.txt`. The website (`website/`, npm) has its own rule: exact versions, a lockfile, `deny.toml`'s license list, an advisory check and a README row with a reason per direct dependency, but no source audit per version. Exceptions by package name: `lightningcss` and its platform packages (MPL-2.0), `@img/sharp-*` (LGPL-3.0-or-later), `graceful-fs` (BlueOak-1.0.0), `@speed-highlight/core` (CC0-1.0). Nothing from Adobe (file, data, font, code or text), whatever its license. Otherwise write it or ask.
2. **Strictest settings, always.** Enable every compiler and linter check at its strictest level. Warnings are errors. Never disable, suppress or weaken a check to make code pass.
3. **Shortest text, always.** Answer the user with as little text as possible. The same goes for code comments and documentation.

## Shipped Rust core

Keep the direct and transitive dependencies that ship with `core/` as few as reasonably practical. Prefer the Rust standard library for straightforward tasks. Keep established Rust ecosystem crates when they are the standard choice for the job. Avoid rewriting complex or risky code just to reduce the crate count. Enable only the features needed and keep external calls localized.

This minimization goal excludes the website, language bindings, CI and tools for development, building, testing, packaging or deployment in any language. Rule 1 still applies to them.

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
- **Rules 1 and 2 apply.** Test code follows the same dependency rule and passes the same checks.

# Releases

- **Trunk-based.** `main` is the only long-lived branch.
- **Nightly.** Automation tags `main` as `nightly-YYYY-MM-DD` at 22:00 UTC.
- **Release.** Only a human promotes a nightly to `vX.Y.Z`.
