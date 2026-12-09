---
name: build
description: Build a GitHub issue until its definition of done is met, then open a pull request and merge it if safe.
argument-hint: [issue number]
disable-model-invocation: true
hooks:
  Stop:
    - hooks:
        - type: command
          command: sh "$CLAUDE_PROJECT_DIR/.claude/skills/build/hook.sh" stop
  PreToolUse:
    - hooks:
        - type: command
          command: sh "$CLAUDE_PROJECT_DIR/.claude/skills/build/hook.sh" tool
---

Build issue $ARGUMENTS. With a number, first run `sh .claude/skills/build/hook.sh start <number>`. With no number, run `sh .claude/skills/build/hook.sh next` and build the issue it prints. If either exits non-zero, say what it printed and stop. Do not stop until its Definition of done is met and the pull request is open, its CI is green, the retro comment is posted and the merge command has run.

A Stop hook sends you back unless every check passes on the current files, a clean review of them is recorded, and the open pull request's CI is green, its retro comment is recorded and the merge command has run on its head commit; no CI checks (`hook.sh ci` waits its limit for them first), or only the code scanning check (`CodeQL`) failing, counts as green. Each user message restarts a 72-hour clock; when it runs out, the state reads `status: paused`, stops pass and tool calls are refused until the user writes: stop and ask whether to continue.

1. **Read** the issue (`gh issue view <number> --json title,body,comments`) and `CLAUDE.md`. If the Goal or Definition of done is missing or not checkable, update the issue with what you would recommend, a decision made by the build. Then make sure it is labelled `build-ready` and `bug` or `feature`. Run `gh issue edit <number> --add-label building`.
2. **Explore.** Write `.claude/build/state`:

   ```
   status: working
   issue: <number> <title>
   phase: explore
   ```

   Then subagents, briefed as under **Orchestrate**, map the relevant code and spec clauses, in parallel; record the design in `.claude/build/plan.md`.
3. **Define checks.** For each Definition of done item, add `check: <command, run from the repository root>` to the state file: a shell command that exits 0 only when the item holds, and can do so while the build runs (the issue is labelled `building`); a test only where the item needs one and `CLAUDE.md` calls for it, otherwise a direct command. A check names behaviour, not text layout or spelling.

   Checks that read results of one test run share one command before the first ` | `, a plain one (words, paths and `2>&1` only), e.g. `<suite> 2>&1 | grep -qxF '<test>'`: `hook.sh check` has it run once and feeds its output to each check's filter. A check ending in `# inputs: <pathspec>...` reruns only when those paths change. An item whose behaviour can only be observed after merge gets a static check; the pull request says it is verifiable only after merge, with the command to run then. Check a crates.io link with a user agent against `https://crates.io/api/v1/crates/<name>`: the page answers curl 403 or 404, the API 403 without one.

   Run `sh .claude/skills/build/hook.sh check`: every check should fail now.

   Keep `phase:` current: `explore`, `test`, `implement`, `review`, `pr`, `ci`, `retro`.

   Then create branch `<number>-<slug>`, at most 60 characters, with `git switch -c <branch> --no-track origin/main`; it has no upstream, so push with `git push -u origin HEAD`. If it already exists, check its pull request and commits; if someone else may be working on it, say so and stop as under **Cancelled**.

   Show the checks. Do not wait for approval.
4. **Orchestrate.** You plan, delegate and verify; subagents do the work. Except in a small documentation change, you read no source file, test file, diff or log yourself, in any step: a subagent reads them and reports what you need to plan, write the checks and verify. Brief each with the issue, its items, the files, the checks it must pass, the **No prompts** rule, and: keep your turn open until your own background commands end; isolated in a worktree, first reset it to the branch head (`git reset --hard <sha>`); format only your own files (`rustfmt --edition 2024 <file>`, never `cargo fmt`); plant faults only in a copy made by `sh .claude/skills/build/hook.sh copy`, which prints its path, with `CARGO_TARGET_DIR=<path>/target`. Each report holds its result, what you must decide and the ideas it came across outside the issue (one line each, with what prompted it), never file contents or a diff. Note retro material as you go: what took long, failed checks, review misses, expensive calls, missing facts.
   - **Test:** where an item needs a test and `CLAUDE.md` calls for it, a subagent writes it, failing, from the issue and the spec, never from the implementation, and none for behaviour the issue puts out of scope.
   - **Implement:** a different subagent per item makes its check pass by the simplest means that fully meets it: instructions or configuration before code, existing code before new. Add nothing that no item needs: no extra option, abstraction, fallback, check or test. Bug: reproduce first, then fix. Run items in parallel when their files don't overlap.
   - **Review:** run `git add -N .`, then a fresh subagent reviews the diff (`git diff $(git merge-base HEAD origin/main)`) against the issue and `CLAUDE.md`, and classifies the API change itself; the first round also looks for uncharged work or memory, reference chains and quadratic walks, and each later round covers only lines changed since the previous round and what they affect. Each round's notes record the hash `sh .claude/skills/build/hook.sh tree` prints as it starts; the next round reviews `git diff <hash>`. Every brief names what the issue puts out of scope; the reviewer reports nothing there. Each review runs `sh .claude/skills/build/hook.sh unneeded '<test command>'` for the changed code and reports each line it prints as "needs a test or is removable", never as an instruction to remove or reshape it; before reporting, it TERMs the PID in `.claude/build/unneeded.pid` if the run is still going. It traces every file, function and test the diff adds to an item, and asks for the rest to be removed or simplified, for tests that repeat another to be removed, for each limit an item sets to be tried with the input that fits it worst (a width with one unbreakable word), and for every documentation file and code comment the diff adds or changes to be merged with an existing one on the same topic, deleted if unneeded, or shortened, where it can be; such a fix leaves no file that repeats another. Each round's fixes go to a new implementer briefed with the findings' file:line and the plan; review again until clean, then run `sh .claude/skills/build/hook.sh reviewed`. Keep review notes in `.claude/build/`; each later brief lists what earlier rounds settled, fixed or rejected and why, and the reviewer reopens none of it without a new fact. A reviewer gets 60 minutes, then SendMessage tells it to report what it has; TaskStop it if it has not 10 minutes later. Time both with background `sleep`s (not polling); when it reports, stop them by task ID with TaskStop, never by process pattern.
   - **Small documentation change:** when every check is a direct command and the change touches only Markdown files outside `.claude/`, with at most 10 lines added plus removed, you read and edit those files, run `sh .claude/skills/build/hook.sh reviewed` and open the pull request yourself, with no explore, test, implement or review subagent; one touching only `.claude/skills/*/SKILL.md` within that bound is made the same way, but reviewed once by a review subagent before `hook.sh reviewed` runs. The build returns to subagents as soon as the change needs another file or more lines.

   While a subagent runs, end your turn and never poll: the Stop hook lets a stop through.

   After every hand-back and after any change, run `sh .claude/skills/build/hook.sh check` from the repository root yourself; never trust a report. It names each failing check; a subagent reruns it and fixes the cause.
5. **Open the pull request** once every check passes and the review is clean: run `sh .claude/skills/build/hook.sh check all` in the background, then a subagent commits, pushes and fills in `.github/pull_request_template.md`, ready for review; its What names each operation implemented, and its API, Dependencies and Decisions lines read exactly `- **API:** none`, `- **Dependencies:** none` and `- **Decisions made by the build:** none` when there is none; it names each test or conformance file whose existing lines the diff changes or removes. Label it `api-additive` or `api-breaking`; no label means none. Label it `adds-dependency` if it adds one. Then add `pr: <url>` to the state file.
6. **Follow CI.** Set `phase: ci` and run `sh .claude/skills/build/hook.sh ci` with Bash timeout 600000, again while it prints `pending`. If a CI check fails, a subagent reads its log (`gh run view --log-failed`) and fixes the cause; review the changed lines as under **Review**, run `hook.sh reviewed`, push and follow the new run. If the only failing check is a code scanning alert you judge a false positive, name the alert and your reason under **Decisions made by the build**, dismiss nothing, change no code scanning configuration and go on to the retro.
7. **Retro.** Once CI is green, set `phase: retro`. This step changes no file but the state file and pushes no commit. Post one comment on the pull request with `gh pr comment`, then add `comment: <url>` to the state file. Its sections:
   - `Ideas for future issues`: what the build's agents came across outside the issue: a bug, a missing test, a simplification or a feature. Each is one line that states the outcome, ready to pass to `/issue`, and names what prompted it. Leave out an idea that an open issue already covers (check with `gh issue list`).
   - `Retro`: suggested changes to the agents' environment (skills, `CLAUDE.md`, checks, hooks, tools), never to the product, most severe first. Each names what happened in this build that prompted it, and is one of: navigation (something took long to find), automated check (a mistake a check could have caught; suggest it as a check, never as an instruction), review (a mistake the review missed), steering (an instruction that changed nothing, or belongs in a check), tool economy (an expensive tool call), information access (a fact the agents could not get).

   A section with nothing to report reads `Nothing.`
8. **Merge.** A subagent that took no part in the build reads the diff, the issue and the pull request body and answers `safe` or `unsafe` with one reason: `unsafe` when in doubt, and always when the body says a check was changed after the test phase ended, an item is verifiable only after merge or `Not done` is not `Nothing.`; when a test or conformance suite case that `main` has is removed or checks less than before and no item of the issue requires it; or when the body reads `- **API:** none` yet the diff adds, removes or changes a public name, type or signature, other than a binding crate exposing an operation the core crate already declares. Add `verdict: safe|unsafe <sha> <reason>` to the state file, `<sha>` from `git rev-parse HEAD`, and run `sh .claude/skills/build/hook.sh merge`. If `up to date` fails, whichever other conditions failed, merge `origin/main` into the branch, run `sh .claude/skills/build/hook.sh check`, review only how the pull request's own diff changed (compare `git diff $(git merge-base HEAD origin/main)` before and after the merge), run `hook.sh reviewed`, push, follow CI and ask for the verdict again, at most three times. Never otherwise change the pull request to make a condition hold. A pull request failing `paths`, `tests`, `threads` or `decisions` is left for a human to merge; that is not a failure.

   Your last message to the user says whether the pull request was merged and repeats the command's lines: after a merge, what each condition found; otherwise, each failed condition.

## Rules

- **Decisions in the issue are constraints.** Record one in `.architecture-decisions/` only if it is hard to reverse, surprising without context and a real trade-off; follow the rest without recording them. Deviate only from one that does not work, as a decision made by the build.
- **No questions.** Ask only under **Ask, don't loop**. Where the repository, its issues and its pull requests lack a fact you need, or a choice is hard to reverse, surprising without context and a real trade-off, make the choice you would recommend and record it in a comment on the issue and under **Decisions made by the build** in the pull request body. Make every other choice yourself, unrecorded.
- **No prompts.** No `rm` through a variable, `cd` or glob; temporary files only under the scratchpad or `.claude/build/`, by literal path; no download beyond what `ci/setup.sh` installs.
- **Dependencies:** one the issue does not name is added without asking when Rule 1 is met. Where no imported audit covers it, a subagent reviews its source and runs `cargo vet certify`; never an exemption.
- **API change:** `none`, `additive` or `breaking`.
  Implementing an operation that returned `NotImplemented` with no public name, type or signature added, removed or changed is `none`, as is a binding crate exposing an operation the core crate already declares.
  Breaking means existing callers must change or get a different result, including different bytes written. Use it before 1.0 too. A breaking change the issue does not name is a decision made by the build, listed with each result that changed; each conformance suite case whose result changes keeps its old result in a twin with the `strict` argument, where `strict` keeps it.
- **Never weaken a check.** Once the test phase ends, change one only if it was wrong, and say why in the pull request.
- **Ask, don't loop.** If a check, or the same CI check, has failed three times and you have no new idea: set `status: blocked`, ask one precise question and stop. When they answer, set `status: working`.
- **Cancelled.** If the user cancels the build, run `gh issue edit <number> --remove-label building`, then delete `.claude/build/state`.
