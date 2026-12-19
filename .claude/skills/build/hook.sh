#!/bin/sh
# Hooks for the build skill. Usage: hook.sh stop|subagent|tool|prompt|check|reviewed|tree|ci|ready|next|start N|merge|copy [done PATH]|unneeded CMD [PATH...]|results FILE...
# stop: refuse until every check passes (an area may instead read also fails on main) on the current files, a clean review of them is recorded, a PR is recorded, its CI is green but for a code scanning alert, a comment is recorded and merge has run on the current head and, for the first three heads behind main, found it up to date.
#       Gives way once after 30 refusals with no check run in between.
#       Passes, uncounted, while its input lists a running or pending subagent, a subagent's running shell, or a running shell of hook.sh check while a live process holds the check lock, and while paused.
# 72 hours without the user pause the build: the state reads status: paused.
# subagent: refuse a subagent's stop while a running or pending shell it started runs; gives way once after 30 refusals of that subagent in a row.
# tool: refuse tool calls while paused, Agent or SendMessage calls holding a Co-Authored-By: line, Bash commands running gh pr merge or hook.sh prompt,
#       gh pr create or new until check all passed on the current files, or rm on a path not literal or after cd. gh and hook.sh text passes only quoted
#       or in a heredoc of cat, echo, grep, printf, tee, git commit or log, or gh pr or issue, piped into readers at most, in plain shell syntax.
# prompt: on a user prompt (UserPromptSubmit JSON on stdin; a task notification is not one), restart the clock and end a pause.
# check [all]: refuse while another check runs; else fetch origin main, mark new files git does not ignore intent-to-add, run every check (with all, also each area ci/areas.sh selects), the mods type-check if mods changed and the changed files' lints as their areas run them (a .rs file's: its crate's cargo fmt and clippy lines); fail each file main also changed since the merge base; record the results. Only this mode runs the state file's commands.
#       Without all, a check whose files after "# inputs: " (all if none) are unchanged since its last pass keeps it, unless another in its group reruns.
#       With all, an area keeps its pass in an earlier check all, unrun and not set up, while ci/areas.sh selects it for no file changed since;
#       so do lints that are its ci/check/AREA.sh or a line of it.
#       A command still running after $CHECK_LIMIT seconds (default 600) is ended with its processes and fails, never also fails on main; a signal ending check ends them too.
#       A copy a command makes is gone once check exits.
#       With all, an area runs its ci/check/AREA.sh, if any, traced. One failing, not ended, runs on the merge base's files too and reads
#       also fails on main if it fails there, not ended, every test it fails (named in cargo, TAP, unittest or hook.test.sh lines)
#       failing there too or, none failing on either side, at the same script line; the line names them, a fail line its tests failing only here.
# reviewed: record a clean review of the current files; after start or next, refuse until a check all fails nothing but areas also failing on main.
# tree: print the current files' hash; git diff HASH shows what changed since.
# ci: wait at most $CI_LIMIT seconds (default 510) for the PR's CI; print green (exit 0), failed or pending (exit 1); no checks at the limit count as green.
#     Retries gh errors; pending names the last one. After failed, a line per failed job: name, conclusion and a command printing its log.
#     Reruns once, then waits, a completed first attempt of ci.yml whose only jobs not passing were cancelled.
# ready: print the lowest open build-ready issue of mine not building and blocked by no open issue; exit 1 if none.
# next: as ready, one at a time across worktrees; label it building.
# start N: exit 1 naming N's open blockers; else 3 if N is building and the state does not name it.
#          Next, and start N unless the state names N, exit 1 naming tracked changes or N's local or origin branches N-*, or at
#          origin/main's commit if the build skill differs from its; else switch to new branch N-<title slug>, at most 60 characters, there.
#          Exiting 0, they print main's latest CI result on stderr unless it is success, and run ci/setup.sh, printing only a failure's
#          log path and last 20 lines.
# merge: label and squash-merge the PR if every condition holds; else name each failed one and exit 1.
#        tests fails on a test line main has, changed or removed, whose file the body does not name; threads on an unresolved review thread;
#        api and dependencies on a dependency, or an API line its labels disagree with; decisions only on no single Decisions line;
#        up to date on a file main also changed since the merge base.
# copy: print the path of a new directory outside the working tree holding its files git does not ignore, a .git listing the files git ls-files lists, and target/python and target/bin linked.
#       copy done PATH removes a copy copy printed; exit 1 for any other path. The stop ending a build, next and start N with a state
#       naming no build of N remove every copy copy printed.
# unneeded CMD [PATH...]: in a copy, print each code line the branch adds (in PATHs if given), outside tests, Markdown, JSON, .pyi, Cargo.lock, core/data/,
#       supply-chain/ and LICENSES/ and not moved unchanged, that sh -c CMD passes without; exit 1 if any, or if CMD fails on the unchanged files
#       (run first, unlimited; not at all with no line to try). A line's run over $UNNEEDED_LIMIT seconds (default 300) is needed. Records its PID
#       in unneeded.pid (TERM it to stop) and each verdict in unneeded; reruns skip lines recorded needed and, while CMD and the code (merge base and
#       changes but Markdown and comment lines) are the same, reprint lines recorded unneeded without trying them.
# results FILE...: print each FILE's results from core/examples/results.rs built on the merge base's code; where the working tree's
#       code gives others, a diff of both and exit 1. Exit 2 if a FILE is no file, over 2 if it can't compare. Binaries and outputs are cached in target/results.
set -eu -o pipefail

root=${CLAUDE_PROJECT_DIR:-}
if [ -z "${root}" ]; then root=$(git rev-parse --show-toplevel 2>/dev/null) || root=$(pwd); fi
cd "${root}"
dir=.claude/build
state=${dir}/state
count=${dir}/refusals
results=${dir}/results
clock=${dir}/started
done=${dir}/done
lock=${dir}/lock
merged=${dir}/merged
reviewed=${dir}/reviewed
ran=${dir}/ran
areas=${dir}/areas
unchecked=${dir}/unchecked
behind=${dir}/behind
copies=${dir}/copies
cap=30
limit=259200
again='run: sh .claude/skills/build/hook.sh check'
merge='sh .claude/skills/build/hook.sh merge'

# A hash of the working tree: every file git does not ignore.
tree() {
  index=$(mktemp)
  src=$(git rev-parse --git-path index 2>/dev/null) || true
  # -p keeps the index's mtime, by which git rehashes a file changed in the same second (racy git).
  cp -p "${src}" "${index}" 2>/dev/null || rm -f "${index}"
  GIT_INDEX_FILE="${index}" git add -A >/dev/null 2>&1 || true
  GIT_INDEX_FILE="${index}" git write-tree 2>/dev/null || true
  rm -f "${index}"
}

# Print the first check neither passing nor also failing on main in the last run, fail lines with no check: line included; nothing if none.
failing() {
  {
    sed -n 's/^check: //p' "${state}" | while IFS= read -r cmd; do
      C=${cmd} awk 'BEGIN { c = ENVIRON["C"]; a = "also fails on main: " c }
        $0 == "pass " c || $0 == a || index($0, a ": ") == 1 { f = 1 } END { exit !f }' "${results}" 2>/dev/null || printf '%s\n' "${cmd}"
    done
    sed -n 's/^fail //p' "${results}" 2>/dev/null || true
  } | sed -n 1p
}

refuse() {
  n=0
  if [ -f "${count}" ]; then n=$(cat "${count}"); fi
  if [ "${n}" -ge "${cap}" ]; then
    rm -f "${count}"
    printf '{"systemMessage":"build: gave up after %s refused stops"}\n' "${cap}"
    exit 0
  fi
  echo $((n + 1)) >"${count}"
  printf 'build: %s\n' "$1" >&2
  exit 2
}

# The open issues blocking issue $1, as #N lines.
blockers() {
  b=$(gh api --paginate "repos/{owner}/{repo}/issues/$1/dependencies/blocked_by" \
    --jq '.[] | "\(.number) \(.state)"') || return
  printf '%s\n' "${b}" | sed -n 's/^\([0-9]*\) open$/#\1/p'
}

# Print main's latest completed CI run on stderr unless it succeeded: conclusion, URL, origin/main's commits after
# its commit and up to 10 failed jobs.
main_ci() {
  r=$(gh api 'repos/{owner}/{repo}/actions/workflows/ci.yml/runs?branch=main&status=completed&per_page=1' \
    --jq '.workflow_runs[] | "\(.conclusion) \(.id) \(.head_sha) \(.html_url)"' 2>/dev/null) || r=
  case ${r} in
    '' | 'success '*) return ;;
    *) ;;
  esac
  read -r c id sha url <<END
${r}
END
  k=$(git rev-list --count "${sha}..origin/main" 2>/dev/null) || k=unknown
  echo "build: main's latest CI: ${c} ${url}; origin/main has ${k} commits after its commit; the build goes on" >&2
  gh api --paginate "repos/{owner}/{repo}/actions/runs/${id}/jobs?filter=latest&per_page=100" \
    --jq '.jobs[] | select(.conclusion != "success" and .conclusion != "skipped" and .conclusion != "neutral") | .name' 2>/dev/null |
    awk 'NR <= 10 { print "build: failed: " $0 } END { if (NR > 10) print "build: and " NR - 10 " more" }' >&2 || true
}

# Fetch origin's main; m is its commit.
fetch_main() {
  git fetch -q origin main </dev/null
  m=$(git rev-parse --verify origin/main)
}

# Exit 1 naming tracked files changed.
refuse_changes() {
  t=$(git status --porcelain --untracked-files=no)
  if [ -n "${t}" ]; then
    printf 'build: tracked files changed:\n%s\n' "${t}" >&2
    exit 1
  fi
}

# Exit 1 naming issue $1's local and origin branches, those starting $1-.
refuse_branches() {
  t=$({ git for-each-ref --format='%(refname:lstrip=2)' refs/heads && git ls-remote --heads origin | cut -f 2 | sed 's|^refs/heads/|origin/|'; } |
    P="$1-" awk 'index($0, ENVIRON["P"]) == 1 || index($0, "origin/" ENVIRON["P"]) == 1' | paste -sd ' ' -)
  if [ -n "${t}" ]; then
    echo "build: #$1 has branches: ${t}" >&2
    exit 1
  fi
}

# Exit 1 at origin/main's commit, detached, if the build skill differs from its.
refuse_stale() {
  s=.claude/skills/build/SKILL.md
  a=$(git hash-object "${s}" 2>/dev/null) || a=
  b=$(git rev-parse -q --verify "${m}:${s}") || b=
  if [ "${a}" != "${b}" ]; then
    echo "build: ${s} differs from origin/main's; switching to origin/main: run /build again there" >&2
    git switch -q --no-overwrite-ignore --detach "${m}"
    exit 1
  fi
}

# Switch to a new branch for issue $1 at m: N-<slug of its title>, at most 60 characters.
switch_to() {
  t=$(gh issue view "$1" --json title --jq .title)
  t=$(printf '%s\n' "$1-${t}" | LC_ALL=C tr '[:upper:]' '[:lower:]' | LC_ALL=C sed 's/[^a-z0-9][^a-z0-9]*/-/g' | cut -c 1-60 | sed 's/-$//')
  git switch -q --no-overwrite-ignore -c "${t}" "${m}"
}

# Set rows to PR $pr's checks as BUCKET, WORKFLOW, NAME, STATE, LINK tab-separated lines and buckets to their buckets, a code
# scanning alert (a failing check named CodeQL in no workflow) left out.
# Sets gherr to the error if gh fails other than for no checks reported, else to nothing; nochecks to 1 if no checks are reported.
ci_buckets() {
  err=$(mktemp "${dir}/gh.XXXXXX")
  code=0
  rows=$(gh pr checks "${pr}" --json bucket,workflow,name,state,link --jq '.[] | [.bucket, .workflow, .name, .state, .link] | @tsv' 2>"${err}") || code=$?
  msg=$(cat "${err}")
  rm -f "${err}"
  gherr=
  nochecks=
  if [ "${code}" -ne 0 ] && [ -z "${rows}" ]; then
    case ${msg} in
      *'no checks reported'*) nochecks=1 ;;
      *) gherr=${msg:-gh exited ${code}} ;;
    esac
  fi
  rows=$(printf '%s\n' "${rows}" | awk -F '\t' '!($1 == "fail" && $2 == "" && $3 == "CodeQL")')
  buckets=$(printf '%s\n' "${rows}" | cut -f 1)
}

# Take $lock, a link to the owner's PID; a dead owner's is taken over. Sets held to 1 unless a live process holds it.
hold() {
  held=
  take() { if ln -s "$$" "${lock}" 2>/dev/null && l=$(readlink "${lock}") && [ "${l}" = "$$" ]; then held=1; fi; }
  take
  if [ -n "${held}" ]; then return; fi
  p=$(readlink "${lock}" 2>/dev/null) || p=
  case ${p} in
    0* | *[!0-9]*) ;;
    ?*) if kill -0 "${p}" 2>/dev/null; then return; fi ;;
    *) ;;
  esac
  q=$(readlink "${lock}" 2>/dev/null) || q=
  if [ -n "${p}" ] && [ "${q}" = "${p}" ]; then rm -f "${lock}"; fi
  take
}

# Run ci/setup.sh, if any, for every area, its output to setup.log; on failure print the log's path and last 20 lines.
setup() {
  if [ -f ci/setup.sh ]; then
    mkdir -p "${dir}"
    l=${PWD}/${dir}/setup.log
    if ! sh ci/setup.sh >"${l}" 2>&1; then
      echo "build: ci/setup.sh failed; the last 20 lines of ${l}:" >&2
      tail -n 20 "${l}" >&2
    fi
  fi
}

# Remove every copy recorded in $copies, then the record.
drop_copies() {
  if [ -f "${copies}" ]; then
    while IFS= read -r c; do
      if [ -d "${c}" ]; then rm -rf -- "${c}"; fi
    done <"${copies}"
    rm -f "${copies}"
  fi
}

if [ "$1" = start ]; then
  resume=
  if grep -q "^issue: $2 " "${state}" 2>/dev/null; then resume=1; else drop_copies; fi
  fetch_main
  open=$(blockers "$2")
  if [ -n "${open}" ]; then
    names=$(echo "${open}" | paste -sd' ' -)
    echo "build: #$2 is blocked by open ${names}" >&2
    exit 1
  fi
  building=$(gh issue view "$2" --json labels --jq 'any(.labels[]; .name == "building")')
  if [ "${building}" = true ] && [ -z "${resume}" ]; then
    echo "build: #$2 is labelled building; another build may be working on it" >&2
    exit 3
  fi
  if [ -z "${resume}" ]; then
    refuse_changes
    refuse_branches "$2"
    refuse_stale
    switch_to "$2"
  fi
  rm -f "${behind}" "${dir}/unneeded" "${reviewed}"
  mkdir -p "${dir}"
  : >"${unchecked}"
  main_ci
  setup
  exit 0
fi

if [ "$1" = ready ] || [ "$1" = next ]; then
  if [ "$1" = next ]; then
    drop_copies
    lock=$(git rev-parse --git-common-dir)/build-next
    hold
    until [ -n "${held}" ]; do
      sleep 1
      hold
    done
    trap 'rm -f "$lock"' EXIT
    fetch_main
    refuse_changes
    refuse_stale
  fi
  list=$(gh issue list --label build-ready --author @me --limit 1000 --json number,labels \
    --jq '.[] | "\(.number) \(any(.labels[]; .name == "building"))"')
  for n in $(printf '%s\n' "${list}" | sed -n 's/ false$//p' | sort -n); do
    open=$(blockers "${n}")
    if [ -z "${open}" ]; then
      if [ "$1" = next ]; then
        b=$(gh issue view "${n}" --json labels --jq 'any(.labels[]; .name == "building")')
        if [ "${b}" = true ]; then continue; fi
        refuse_branches "${n}"
        switch_to "${n}"
        gh issue edit "${n}" --add-label building >/dev/null
        rm -f "${behind}" "${dir}/unneeded" "${reviewed}"
        mkdir -p "${dir}"
        : >"${unchecked}"
        main_ci
        rm -f "${lock}"
        trap - EXIT
        setup
      fi
      echo "${n}"
      exit 0
    fi
  done
  echo 'build: no open build-ready issue is unblocked and not building' >&2
  exit 1
fi

if [ "$1" = merge ]; then
  pr=$(awk 'sub(/^pr: /, "") { print; exit }' "${state}" 2>/dev/null) || pr=
  if [ -z "${pr}" ]; then
    echo "build: no pr: line in ${state}" >&2
    exit 1
  fi
  if ! git fetch -q origin main </dev/null; then
    echo 'build: git fetch origin main failed; nothing merged' >&2
    exit 1
  fi
  h=$(git rev-parse HEAD)
  echo "${h}" >"${merged}"
  found=
  failed=
  # ok|no CONDITION TEXT: record one line for the condition.
  ok() { found="${found}$1: $(printf '%s' "$2" | tr '\n' ' ')
"; }
  no() { failed="${failed}$1: $(printf '%s' "$2" | tr '\n' ' ')
"; }
  view=$(gh pr view "${pr}" --json headRefOid,labels,body \
    --jq '.headRefOid, (.labels[] | "label: \(.name)"), "body:", .body') || view=
  head=$(printf '%s\n' "${view}" | sed -n 1p)
  labels=$(printf '%s\n' "${view}" | awk 'NR > 1 && /^body:$/ { b = 1 } NR > 1 && !b { sub(/^label: /, ""); print }')
  body=$(printf '%s\n' "${view}" | awk 'b; /^body:$/ { b = 1 }' | tr -d '\r')
  short=$(git rev-parse --short=7 HEAD)
  base=origin/main...HEAD

  paths=$(git -c core.quotePath=false diff --name-only --no-renames "${base}")
  # Refused: the gate, .claude/ but skills/NAME/SKILL.md and mods/ but typecheck.sh, tool configs, and quoted paths.
  bad=$(printf '%s\n' "${paths}" | awk '/^(CLAUDE\.md|(.*\/)?Cargo\.lock|LICENSE|(\.github|ci|supply-chain|LICENSES)\/.*|.*\.toml|\.claude\/mods\/typecheck\.sh|".*)$/ ||
    /^(website\/(package\.json|pnpm-lock\.yaml|pnpm-workspace\.yaml|wrangler\.jsonc|biome\.jsonc|CLAUDE\.md)|bindings\/(javascript\/package\.json|python\/requirements-dev\.txt)|\.mcp\.json|\.gitignore|\.claude-plugin\/marketplace\.json)$/ ||
    /^\.claude\// && !/^\.claude\/(skills\/[^\/]+\/SKILL\.md|mods\/.*)$/')
  if [ -n "${bad}" ]; then no paths "not allowed: ${bad}"; else ok paths "${paths}"; fi

  t=':(glob)**/tests/**'
  gone=$(git diff --name-only --no-renames --diff-filter=D "${base}" -- "${t}")
  less=$(git -c core.quotePath=false diff --numstat --no-renames --diff-filter=a "${base}" -- "${t}" ':(glob)**/*.test.*' ':(glob)**/test_*' |
    awk -F '\t' '$2 != 0 { print $3 }')
  unnamed=$(printf '%s\n' "${less}" | while IFS= read -r f; do
    case ${body} in
      (*"${f}"*) ;;
      (*) echo "${f}" ;;
    esac
  done)
  if [ -n "${gone}" ]; then
    no tests "deleted or renamed: ${gone}"
  elif [ -n "${unnamed}" ]; then
    no tests "losing lines, unnamed in the body: ${unnamed}"
  else
    ok tests "no file under tests/ deleted or renamed${less:+; losing lines: ${less}}"
  fi

  q="query(\$u: URI!, \$endCursor: String) { resource(url: \$u) { ... on PullRequest {
    reviewThreads(first: 100, after: \$endCursor) { nodes { isResolved } pageInfo { hasNextPage endCursor } } } } }"
  if ! th=$(gh api graphql --paginate -F u="${pr}" -f query="${q}" --jq '.data.resource.reviewThreads.nodes[].isResolved'); then
    no threads 'gh api graphql failed'
  elif u=$(printf '%s\n' "${th}" | grep -cx false); then
    no threads "${u} unresolved"
  else
    ok threads 'none unresolved'
  fi

  # The API line its labels call for: none without an api label, additive with api-additive alone, breaking, results only with api-breaking alone.
  api=$(printf '%s\n' "${labels}" | awk '$0 == "api-additive" { a = 1 } $0 == "api-breaking" { b = 1 }
    END { if (!(a && b)) print b ? "- **API:** breaking, results only" : a ? "- **API:** additive" : "- **API:** none" }')
  # One distinct line in the body starting $1.
  one() { printf '%s\n' "${body}" | K=$1 awk 'index($0, ENVIRON["K"]) == 1' | sort -u | awk '{ l = $0 } END { if (NR == 1) print l }'; }
  line=$(one '- **API:**')
  agree=
  case ${line} in
    ("${api}") agree=1 ;;
    ("${api}"?*) [ "${api}" = '- **API:** none' ] || agree=1 ;;
    (*) ;;
  esac
  if [ -z "${api}" ]; then agree=; fi
  deps='- **Dependencies:** none'
  if [ -z "${view}" ]; then
    no 'api and dependencies' 'gh pr view failed'
  elif printf '%s\n' "${labels}" | awk '$0 == "adds-dependency" { f = 1 } END { exit !f }'; then
    no 'api and dependencies' "labels: ${labels}"
  elif ! printf '%s\n' "${body}" | D=${deps} awk '$0 == ENVIRON["D"] { f = 1 } END { exit !f }'; then
    no 'api and dependencies' "body lacks '${deps}'"
  elif [ -z "${agree}" ]; then
    no 'api and dependencies' "labels: ${labels}; body: ${line:-no single API line}; wanted: ${api}"
  else
    ok 'api and dependencies' "labels: ${labels}; body: ${line}, ${deps}"
  fi

  key='- **Decisions made by the build:**'
  d=$(one "${key}")
  if [ -z "${d}" ]; then
    no decisions "body lacks a single '${key}' line"
  elif [ "${d}" = "${key} none" ]; then
    ok decisions "body: ${d}"
  else
    ok decisions "left to the verdict: ${d}"
  fi

  ci=$(gh pr checks "${pr}" --json name,bucket,link --jq '.[] | "\(.name) \(.bucket) \(.link)"') || true
  ci=$(printf '%s\n' "${ci}" | grep -E '^(All checks pass|CodeQL fail) ') || ci=
  if [ -n "${ci}" ] && printf '%s\n' "${ci}" | awk '!/^All checks pass pass / { f = 1 } END { exit f }'; then ok ci "${ci}"; else no ci "${ci:-no check named All checks pass}"; fi

  main=$(git rev-parse --short=7 origin/main) || true
  if git merge-base --is-ancestor origin/main HEAD; then
    ok 'up to date' "head ${short} contains main ${main}"
  elif both=$(git -c core.quotePath=false diff --name-only --no-renames HEAD...origin/main |
    P=${paths} awk 'BEGIN { n = split(ENVIRON["P"], a, "\n"); for (i = 1; i <= n; i++) p[a[i]] = 1 } $0 in p') && [ -z "${both}" ]; then
    ok 'up to date' "main ${main} changed no file head ${short} changes"
  else
    no 'up to date' "head ${short} lacks main ${main}, which also changed: ${both:-git diff failed}"
    grep -qxF "${h}" "${behind}" 2>/dev/null || echo "${h}" >>"${behind}"
  fi

  files=$(git rev-parse 'HEAD^{tree}')
  why=
  f=$(failing)
  w=$(tree)
  if [ -n "${f}" ]; then
    why="check not passing: ${f}"
  elif ! grep -qxF "tree ${files}" "${results}" 2>/dev/null; then
    why='last check run was not on the files of the head commit'
  elif [ "${w}" != "${files}" ]; then
    why='uncommitted changes'
  elif [ "${h}" != "${head}" ]; then
    why="local head ${short} is not the pull request's head ${head:-unknown}"
  fi
  if [ -n "${why}" ]; then no head "${why}"; else ok head "checks passed on the files of ${short}"; fi

  v=$(sed -n '/^verdict: /p' "${state}" | tail -n 1)
  case ${v} in
    "verdict: safe ${head} "?*) ok verdict "${v#"verdict: safe ${head} "}" ;;
    *) no verdict "no safe verdict for ${head:-the head}${v:+; last: ${v}}" ;;
  esac

  if [ -n "${failed}" ]; then
    printf 'build: not merged\n%s' "${failed}" >&2
    exit 1
  fi
  gh pr edit "${pr}" --add-label auto-merged >/dev/null
  if ! gh pr merge "${pr}" --squash --match-head-commit "${head}"; then
    gh pr edit "${pr}" --remove-label auto-merged >/dev/null || true
    echo 'build: GitHub refused the merge; label removed' >&2
    exit 1
  fi
  printf 'merged %s\n%s' "${pr}" "${found}"
  exit 0
fi

# Fill directory $1 with the current files, a repository whose index is the working tree's, and target/python and target/bin linked.
copy() {
  w=$(tree)
  a=$(mktemp)
  git archive -o "${a}" "${w}"
  tar -xf "${a}" -C "$1"
  rm -f "${a}"
  git init -q "$1"
  i=$(git rev-parse --git-path index)
  cp "${i}" "$1/.git/index"
  for t in python bin; do
    if [ -e "target/${t}" ]; then
      mkdir -p "$1/target"
      ln -s "${PWD}/target/${t}" "$1/target/${t}"
    fi
  done
}

if [ "$1" = copy ]; then
  if [ "${2:-}" = 'done' ]; then
    if grep -qxF -- "${3:-}" "${copies}" 2>/dev/null && [ -d "$3" ]; then
      rm -rf -- "$3"
      exit 0
    fi
    echo "build: not a copy hook.sh copy printed: ${3:-}" >&2
    exit 1
  fi
  # Without a template, macOS mktemp -d ignores TMPDIR.
  c=$(mktemp -d "${TMPDIR:-/tmp}/tmp.XXXXXXXX")
  mkdir -p "${dir}"
  echo "${c}" >>"${copies}"
  copy "${c}"
  echo "${c}"
  exit 0
fi

if [ "$1" = reviewed ]; then
  if [ -f "${unchecked}" ]; then
    echo 'build: after start or next, a check all must pass first: sh .claude/skills/build/hook.sh check all' >&2
    exit 1
  fi
  w=$(tree)
  echo "${w}" >"${reviewed}"
  exit 0
fi

if [ "$1" = tree ]; then
  tree
  exit 0
fi

if [ "$1" = ci ]; then
  pr=$(awk 'sub(/^pr: /, "") { print; exit }' "${state}" 2>/dev/null) || pr=
  if [ -z "${pr}" ]; then
    echo "build: no pr: line in ${state}" >&2
    exit 1
  fi
  end=$(($(date +%s) + ${CI_LIMIT:-510}))
  rerun=
  # Print failed and a line per row in bad: its name, conclusion and, for an Actions job, a command printing its log.
  failed() {
    echo failed
    printf '%s\n' "${bad}" | awk -F '\t' '{ c = tolower($4); gsub(/_/, " ", c); j = $5; printf "%s: %s", $3, c
      if (sub(/^.*\/actions\/runs\/[0-9]+\/job\//, "", j) && j ~ /^[0-9]+$/) printf ": gh api --allow-escape-sequences repos/{owner}/{repo}/actions/jobs/%s/logs", j
      print "" }'
    exit 1
  }
  while :; do
    ci_buckets
    if [ -n "${gherr}" ]; then
      echo "build: gh failed, retrying: ${gherr}" >&2
    elif [ -z "${nochecks}" ]; then
      # Failed or cancelled rows but those of jobs just rerun, which are pending; the aggregator only if no other.
      bad=$(printf '%s\n' "${rows}" | R=${rerun} awk -F '\t' 'BEGIN { split(ENVIRON["R"], r, "\n"); for (i in r) s[r[i]] }
        $1 ~ /^(fail|cancel)$/ { if ($3 == "All checks pass") a = $0; else { n++; if (!($5 in s)) print } }
        END { if (!n && a != "") print a }')
      if [ -n "${bad}" ]; then
        run=$(printf '%s\n' "${bad}" | awk -F '\t' '{ r = $5; if ($1 != "cancel" || !sub(/^.*\/actions\/runs\//, "", r) || !sub(/\/job\/[0-9]+$/, "", r)) x = 1; else s[r] }
          END { for (k in s) n++; if (!x && n == 1) print r }')
        a=
        if [ -n "${run}" ]; then a=$(gh api "repos/{owner}/{repo}/actions/runs/${run}" --jq '"\(.run_attempt) \(.status) \(.path)"' 2>/dev/null) || gherr="gh api on run ${run} failed"; fi
        case ${a} in
          '1 completed .github/workflows/ci.yml')
            if gh run rerun "${run}" --failed >/dev/null; then rerun=$(printf '%s\n' "${bad}" | cut -f 5); else gherr="gh run rerun ${run} failed"; fi
            ;;
          *' completed '*) failed ;;
          *' .github/workflows/ci.yml') ;;
          *) if [ -z "${gherr}" ]; then failed; fi ;;
        esac
      else
        case ${buckets} in
          *fail* | *cancel* | *pending*) ;;
          *)
            echo green
            exit 0
            ;;
        esac
      fi
    fi
    left=$((end - $(date +%s)))
    if [ "${left}" -le 0 ]; then
      if [ -n "${nochecks}" ]; then
        echo green
        exit 0
      fi
      echo "pending${gherr:+; last gh error: ${gherr}}"
      exit 1
    fi
    if [ "${left}" -gt 30 ]; then left=30; fi
    sleep "${left}"
  done
fi

if [ "$1" = unneeded ]; then
  if [ $# -lt 2 ]; then
    echo "build: usage: hook.sh unneeded 'CMD' [PATH...]" >&2
    exit 2
  fi
  cmd=$2
  shift 2
  tmp=$(mktemp -d)
  pid=
  record=${dir}/unneeded
  # On exit: end the test command (before setpgrp too) and its process group, then drop the copy; a second signal may cut the wait.
  trap 'if [ -n "${pid}" ]; then kill -s TERM -- "-${pid}" "${pid}" 2>/dev/null || true; wait "${pid}" || true
    kill -s KILL -- "-${pid}" 2>/dev/null || true; fi
    rm -rf "${tmp}" "${dir}/unneeded.pid"' EXIT
  trap 'exit 129' HUP
  trap 'exit 130' INT
  trap 'exit 143' TERM
  trap 'exit 141' PIPE
  mkdir -p "${dir}"
  echo "$$" >"${dir}/unneeded.pid"
  # Diffs against the merge base, to tmp/find for the selection and to tmp/no, a rename as a delete and an add, for the fingerprint.
  for r in find no; do
    git -c core.quotePath=false diff -U0 --no-color --no-ext-diff --no-textconv --"${r}"-renames --src-prefix=a/ --dst-prefix=b/ \
      --merge-base origin/main -- "$@" >"${tmp}/${r}"
  done
  # Added code lines as VERDICT, FILE, LINE (VERDICT: unneeded if so recorded, else -); each matching a removed one (moved)
  # or a needed record is left out, one per match.
  comment='function comment(t) { sub(/^[[:space:]]+/, "", t); return t ~ /^\/[\/*]/ || (t ~ /^#/ && t !~ /^#!?\[/) }'
  LC_ALL=C awk -v rec="${record}" "${comment}"'
    BEGIN {
      while ((getline r <rec) > 0) {
        i = index(r, "\t")
        v = substr(r, 1, i - 1)
        if (v == "needed") need[substr(r, i + 1)]++
        if (v == "unneeded") un[substr(r, i + 1)]++
      }
    }
    /^diff --git / { h = 1; f = ""; next }
    h && /^(--- a|\+\+\+ b)\// { f = substr($0, 7); sub(/\t$/, "", f); next }
    /^@@ / { h = 0; split($3, a, ","); n = substr(a[1], 2); next }
    h { next }
    NR == FNR {
      t = substr($0, 2)
      if (/^-/) gone[t]++
      next
    }
    /^\+/ {
      t = substr($0, 2)
      s = t
      sub(/^[[:space:]]+/, "", s)
      m = gone[t] > 0
      if (m) gone[t]--
      k = f "\t" t
      d = !m && need[k] > 0
      if (d) need[k]--
      if (s != "" && !comment(t) && !m && !d &&
        f !~ /(^|\/)(tests\/|supply-chain\/|LICENSES\/|test_[^\/]*$|Cargo\.lock$)|^core\/data\/|\.test\.[^\/]*$|\.(md|json|pyi)$/) {
        v = "-"
        if (un[k] > 0) { un[k]--; v = "unneeded" }
        print v "\t" f "\t" n
      }
      n++
    }' "${tmp}/find" "${tmp}/find" >"${tmp}/lines"
  # The fingerprint's lines outside Markdown, each after its file's diff --git line: mode and new or deleted file headers,
  # a binary file's blob hashes, and added or removed code lines (no comment but /// or //!); then each such file's code
  # lines in order, which a move changes.
  iscode="${comment}"' function code(t) { return !comment(t) || t ~ /^[[:space:]]*\/\/[\/!]/ }'
  : >"${tmp}/files"
  LC_ALL=C awk -v files="${tmp}/files" "${iscode}"'
    /^diff --git / { m = /\.md$/; d = $0 "\n"; i = ""; f = ""; h = 1; next }
    /^@@ / { h = 0; next }
    m { next }
    h && /^\+\+\+ b\// { f = substr($0, 7); sub(/\t$/, "", f) }
    h && /^index / { i = $0 "\n" }
    h && /^(old|new|(new|deleted) file) mode / || !h && /^[-+]/ && code(substr($0, 2)) {
      printf "%s%s\n", d, $0
      if (!h && f != "") print f >files
    }
    h && /^Binary files / { printf "%s%s%s\n", d, i, $0 }' "${tmp}/no" >"${tmp}/code"
  LC_ALL=C uniq "${tmp}/files" | while IFS= read -r f; do
    if [ -f "${f}" ] && [ ! -L "${f}" ]; then
      LC_ALL=C awk "${iscode}"'code($0) { print "\t" $0 }' "./${f}"
    fi
  done >>"${tmp}/code"
  # With the record's fingerprint, lines recorded unneeded are printed, not tried; else unneeded records are dropped.
  sum=$({ git merge-base HEAD origin/main && printf '%s\n' "${cmd}" && cat "${tmp}/code"; } | git hash-object --stdin)
  tab=$(printf '\t')
  same=
  if grep -qxF "code${tab}${sum}" "${record}" 2>/dev/null; then
    same=1
  else
    { grep "^needed${tab}" "${record}" 2>/dev/null || true; } >"${tmp}/record"
    echo "code${tab}${sum}" >>"${tmp}/record"
    cat "${tmp}/record" >"${record}"
  fi
  if [ -s "${tmp}/lines" ]; then
    mkdir "${tmp}/c"
    copy "${tmp}/c"
  fi
  export CARGO_TARGET_DIR="${tmp}/c/target"
  # trial LIMIT: run CMD in the copy, in its own process group, ended by SIGALRM after LIMIT seconds (0: never); r is its status.
  trial() {
    (cd "${tmp}/c" && exec perl -e 'setpgrp; alarm shift; exec @ARGV or die' "$1" sh -c "${cmd}") </dev/null >/dev/null 2>&1 &
    pid=$!
    r=0
    wait "${pid}" || r=$?
    kill -s KILL -- "-${pid}" 2>/dev/null || true
    pid=
  }
  found=
  ready=
  while IFS=${tab} read -r v f n; do
    c=${tmp}/c/${f}
    if [ ! -f "${c}" ] || [ -L "${c}" ]; then continue; fi
    line=$(LC_ALL=C sed -n "${n}p" "${c}")
    if [ -n "${same}" ] && [ "${v}" = unneeded ]; then
      printf '%s:%s: %s\n' "${f}" "${n}" "${line}"
      found=1
      continue
    fi
    if [ -z "${ready}" ]; then
      trial 0
      if [ "${r}" -ne 0 ]; then
        echo 'build: CMD fails on the unchanged files; nothing to compare' >&2
        exit 1
      fi
      ready=1
    fi
    cp "${c}" "${tmp}/b"
    LC_ALL=C sed "${n}d" "${tmp}/b" >"${c}"
    trial "${UNNEEDED_LIMIT:-300}"
    v=needed
    if [ "${r}" -eq 0 ]; then v=unneeded; fi
    cat "${tmp}/b" >"${c}"
    printf '%s\t%s\t%s\n' "${v}" "${f}" "${line}" >>"${record}"
    if [ "${v}" = unneeded ]; then
      printf '%s:%s: %s\n' "${f}" "${n}" "${line}"
      found=1
    fi
  done <"${tmp}/lines"
  if [ -z "${ready}${found}" ]; then echo 'build: no line to try' >&2; fi
  exit "${found:-0}"
fi

if [ "$1" = check ]; then
  if ! grep -q '^check: .' "${state}" 2>/dev/null; then
    echo 'build: no build in progress, or no check: lines' >&2
    exit 1
  fi
  hold
  if [ -z "${held}" ]; then
    echo 'build: a check is in progress; no checks run' >&2
    exit 1
  fi
  tmp=$(mktemp -d)
  trap 'rm -rf "$tmp"; rm -f "$lock"' EXIT
  # Signals exit, so dash too runs the EXIT trap; a copy a check makes lands in tmp.
  trap 'exit 129' HUP
  trap 'exit 130' INT
  trap 'exit 143' TERM
  export TMPDIR="${tmp}"
  if ! git fetch -q origin main </dev/null; then
    echo 'build: git fetch origin main failed; no checks run' >&2
    exit 1
  fi
  # Removals stay unstaged.
  git add -N --ignore-removal .
  rm -f "${count}"
  failures=
  all=
  if [ "${2:-}" = all ]; then all=1; fi
  : >"${results}.tmp"
  # A plain command shared by several checks before their first " | " runs once.
  shared() {
    case $1 in
      *' | '*)
        s=${1%% | *}
        t=$(printf '%s\n' "${s}" | LC_ALL=C sed 's/2>&1//g; s|[[:alnum:] ._/=:,+-]||g')
        case ${t} in
          '') printf '%s\n' "${s}" ;;
          *) ;;
        esac
        ;;
      *) ;;
    esac
  }
  # limited ERR CMD...: CMD in its own process group, its stderr to file ERR (this one's if empty). Past $CHECK_LIMIT
  # seconds (default 600) the group is ended, TERM then KILL, and the command named on stderr; on TERM, INT or HUP, with
  # KILL at once. r: 0 passed, 1 failed, 2 ended.
  limited() {
    r=0
    perl -MPOSIX=sigprocmask,SIG_BLOCK,SIG_UNBLOCK,SIGTERM,SIGINT,SIGHUP -e 'my ($s, $e) = splice @ARGV, 0, 2;
      my @g = qw(TERM INT HUP);
      my $m = POSIX::SigSet->new(SIGTERM, SIGINT, SIGHUP);
      $SIG{$_} = sub { kill KILL => -$p, $p if $p; $SIG{$_[0]} = "DEFAULT"; kill $_[0] => $$ } for @g;
      sigprocmask(SIG_BLOCK, $m);
      $p = fork // die "fork: $!";
      if (!$p) { $SIG{$_} = "DEFAULT" for @g; sigprocmask(SIG_UNBLOCK, $m); setpgrp; if ($e ne "") { open STDERR, ">", $e or die } exec @ARGV or die }
      sigprocmask(SIG_UNBLOCK, $m);
      sub end { kill TERM => -$p; eval { local $SIG{ALRM} = sub { die }; alarm 5; waitpid $p, 0; alarm 0 }; kill KILL => -$p }
      exit($? != 0) if eval { local $SIG{ALRM} = sub { die }; alarm $s; waitpid $p, 0; alarm 0; 1 };
      end();
      print STDERR "build: ended after $s s: $ARGV[-1]\n";
      exit 2' "${CHECK_LIMIT:-600}" "$@" || r=$?
  }
  # area CMD OUT: area check CMD, or its ci/check/AREA.sh traced ("+STATUS LINE: "), BASE set; output and errors to OUT.
  area() {
    a=${1#sh ci/check.sh }
    x=$1
    if [ -f "ci/check/${a}.sh" ]; then
      tracer='sh'
      # Debian's dash has no LINENO.
      if sh -c "[ -z \"\${LINENO-}\" ]" && command -v bash >/dev/null; then tracer='bash --posix'; fi
      x="PS4='+\$? \${LINENO-}: ' ${tracer} -x 'ci/check/${a}.sh'"
    fi
    # $0 there, the last argument, names a run ended at the limit.
    limited /dev/null env "BASE=${against}" sh -c "exec 2>&1; ${x}" "$1" >"$2"
  }
  # tests OUT: each test OUT fails, once: cargo's "test NAME ... FAILED", TAP's "not ok N - NAME", unittest's "FAIL: NAME"
  # or "ERROR: NAME", hook.test.sh's "FAIL NAME".
  tests() {
    awk '{ n = "" }
      /^test .* \.\.\. FAILED$/ { n = substr($0, 6, length($0) - 16) }
      match($0, /^ *not ok [0-9]+ - /) { n = substr($0, RLENGTH + 1) }
      /^(FAIL|ERROR): / { n = substr($0, index($0, ": ") + 2) }
      /^FAIL [^:]/ { n = substr($0, 6); sub(/: exit [0-9]+, stderr: .*/, "", n) }
      n != "" && !s[n]++ { print n }' "$1"
  }
  # step AREA OUT: "line N: TEXT", N the line of ci/check/AREA.sh, if any, with the lines it continues in TEXT, traced last
  # in OUT after a command that did not fail ("+0 LINE: "); an EXIT trap's first command follows one that did.
  step() {
    if [ -f "ci/check/$1.sh" ]; then
      F=ci/check/$1.sh awk 'BEGIN { while ((getline t <ENVIRON["F"]) > 0) l[++i] = t }
        /^\++0 [0-9]+: / { s = $2 + 0 }
        END { t = "line " s ": " l[s]; while (sub(/\\$/, "", t)) t = t l[++s]; gsub(/[[:space:]]+/, " ", t); print t }' "$2"
    fi
  }
  # minus A B: the lines of file A not in file B, joined by ", ".
  minus() {
    B=$2 awk 'BEGIN { while ((getline t <ENVIRON["B"]) > 0) b[t] = 1 } !($0 in b) { s = s (n++ ? ", " : "") $0 } END { print s }' "$1"
  }
  # on_main CMD: v and names, as the header says, for failing area check CMD with output tmp/run. CMD runs if the merge base's
  # ci/check.sh --list lists it, in a copy made once a run: its tracked files, a .git listing them, links to ignored paths.
  on_main() {
    a=${1#sh ci/check.sh }
    tests "${tmp}/run" >"${tmp}/tests"
    : >"${tmp}/tests.base"
    at=$(step "${a}" "${tmp}/run")
    if [ -n "${m}" ]; then
      c=${tmp}/base
      if [ ! -d "${c}" ]; then
        mkdir "${c}"
        git archive "${m}" | tar -xf - -C "${c}"
        git -C "${c}" init -q
        git rev-parse --path-format=absolute --git-path objects >"${c}/.git/objects/info/alternates"
        git -C "${c}" reset -q "${m}"
        git ls-files -o -i --exclude-standard --directory | while IFS= read -r p; do
          p=${p%/}
          mkdir -p "$(dirname "${c}/${p}")"
          if [ ! -e "${c}/${p}" ] && [ ! -L "${c}/${p}" ]; then ln -s "${PWD}/${p}" "${c}/${p}"; fi
        done
      fi
      d=${PWD}
      cd "${c}"
      limited /dev/null sh -c 'sh ci/check.sh --list' >"${tmp}/list"
      if [ "${r}" -eq 0 ] && A=${a%% *} awk '$1 == ENVIRON["A"] { f = 1 } END { exit !f }' "${tmp}/list"; then
        area "$1" "${tmp}/run.base"
        if [ "${r}" -eq 1 ]; then
          tests "${tmp}/run.base" >"${tmp}/tests.base"
          new=$(minus "${tmp}/tests" "${tmp}/tests.base")
          there=$(step "${a}" "${tmp}/run.base")
          if [ -s "${tmp}/tests" ]; then
            if [ -z "${new}" ]; then v='also fails on main:'; fi
          elif [ ! -s "${tmp}/tests.base" ] && [ "${there}" = "${at}" ]; then
            v='also fails on main:'
          fi
        fi
      fi
      cd "${d}"
    fi
    if [ "${v}" = fail ]; then
      names=$(minus "${tmp}/tests" "${tmp}/tests.base")
    elif [ -s "${tmp}/tests" ]; then
      names=$(minus "${tmp}/tests" /dev/null)
    else
      names=${at}
    fi
  }
  sed -n 's/^check: //p' "${state}" >"${tmp}/checks"
  m=$(git merge-base HEAD origin/main 2>/dev/null) || m=
  e=$(git hash-object -t tree /dev/null)
  # The mods type-check runs if .claude/mods differs from the merge base's, or there is none.
  w=$(tree)
  now=$(git rev-parse --verify -q "${w}:.claude/mods" 2>/dev/null || true)
  base=
  if [ -n "${m}" ]; then base=$(git rev-parse --verify -q "${m}:.claude/mods" 2>/dev/null) || base=; fi
  if [ "${now}" != "${base}" ]; then
    echo 'sh .claude/mods/typecheck.sh' >>"${tmp}/checks"
  fi
  changed=$(git -c core.quotePath=false diff --name-only --no-renames "${m:-${e}}" "${w}")
  # Where the areas are, the changed files' lints as the areas run them; a failing one's output goes to stderr.
  : >"${tmp}/lints"
  if [ -d ci/check ]; then
    printf '%s\n' "${changed}" | while IFS= read -r f; do
      if [ -f "${f}" ]; then printf '%s\n' "${f}"; fi
    done >"${tmp}/changed"
    # lint REGEX CMD: CMD and the changed files REGEX matches, quoted for sh, if any.
    lint() {
      f=$(grep -E "$1" "${tmp}/changed" | sed "s/'/'\\\\''/g; s/.*/'&'/" | paste -sd ' ' -) || f=
      if [ -n "${f}" ]; then printf '%s %s\n' "$2" "${f}"; fi
    }
    # mypy REGEX PATHS: mypy on the group PATHS of an area, if a changed file REGEX matches is in it.
    mypy() {
      if grep -qE "$1" "${tmp}/changed"; then printf 'sh ci/mypy.sh - %s\n' "$2"; fi
    }
    {
      lint '\.pyi?$' 'target/bin/ruff check --no-cache --config ruff.toml'
      lint '\.pyi?$' 'target/bin/ruff format --no-cache --config ruff.toml --check'
      # Shell files and ci/licenses.sh's Python as their areas check them; shellcheck follows only sources it is given.
      if grep -q '\.sh$' "${tmp}/changed"; then echo 'sh ci/check/shell.sh'; fi
      if grep -qx ci/licenses.sh "${tmp}/changed"; then echo 'sh ci/check/ruff.sh'; fi
      lint '^(bindings/javascript|\.claude/mods)/' 'npx --offline -y prettier@3.10.3 --check --ignore-unknown'
      mypy '^(ci/[^/]*\.py|tests/ci/.*\.pyi?)$' 'ci/*.py tests/ci'
      mypy '^tests/corpus-generators/.*\.pyi?$' tests/corpus-generators
      mypy '^bindings/python/(tests/.*\.pyi?|starlightpdf/__init__\.pyi|build_backend\.py)$' \
        '--warn-incomplete-stub bindings/python/tests bindings/python/starlightpdf/__init__.pyi bindings/python/build_backend.py'
      # A .rs file's crate is the [package] of the nearest Cargo.toml upward.
      sed -n '/\.rs$/p' "${tmp}/changed" | while IFS= read -r f; do
        d=$(dirname "${f}")
        while [ "${d}" != . ] && [ ! -f "${d}/Cargo.toml" ]; do d=$(dirname "${d}"); done
        n=$(awk '/^\[/ { p = $0 == "[package]" } p && sub(/^name *= *"/, "") { sub(/".*/, ""); print; exit }' "${d}/Cargo.toml" 2>/dev/null) || n=
        if [ -n "${n}" ]; then grep -hE "^cargo (fmt --check|clippy)( .*)? -p ${n}( .*)?\$" ci/check/*.sh || true; fi
      done | awk '!s[$0]++'
    } >"${tmp}/lints"
    cat "${tmp}/lints" >>"${tmp}/checks"
  fi
  # check all also runs each area ci/areas.sh selects for the build's diff, as CI does.
  : >"${tmp}/kept"
  : >"${tmp}/keep"
  if [ -n "${all}" ] && [ -f ci/areas.sh ]; then
    printf '%s\n' "${changed}" | sh ci/areas.sh >"${tmp}/areas"
    # An area recorded passing on tree T is kept while ci/areas.sh selects it for no path changed since T (none: no line, which selects all).
    : >"${tmp}/run.areas"
    while IFS= read -r a; do
      t=$(A=${a} awk '$1 ~ /^[0-9a-f]+$/ && substr($0, length($1) + 2) == ENVIRON["A"] { print $1; exit }' "${areas}" 2>/dev/null) || t=
      s=${tmp}/selects.${t}
      if [ -n "${t}" ] && [ ! -f "${s}" ] && d=$(git -c core.quotePath=false diff --name-only --no-renames "${t}" "${w}" 2>/dev/null); then
        if [ -z "${d}" ]; then
          : >"${s}"
        elif printf '%s\n' "${d}" | sh ci/areas.sh >"${s}.new"; then
          mv "${s}.new" "${s}"
        fi
      fi
      if [ -n "${t}" ] && [ -f "${s}" ] && ! grep -qxF -- "${a}" "${s}"; then
        printf '%s %s\n' "${t}" "${a}" >>"${tmp}/kept"
        echo "sh ci/check.sh ${a}" >>"${tmp}/keep"
        { echo "sh ci/check/${a}.sh"; cat "ci/check/${a}.sh" 2>/dev/null; } | grep -xFf "${tmp}/lints" >>"${tmp}/keep" || true
      else
        printf '%s\n' "${a}" >>"${tmp}/run.areas"
      fi
    done <"${tmp}/areas"
    if [ -s "${tmp}/run.areas" ]; then paste -s -d ' ' "${tmp}/run.areas" | sed 's|^|sh ci/setup.sh |' >>"${tmp}/checks"; fi
    sed 's|^|sh ci/check.sh |' "${tmp}/areas" >>"${tmp}/checks"
  fi
  while IFS= read -r cmd; do
    shared "${cmd}"
  done <"${tmp}/checks" >"${tmp}/suites"
  # stale CMD: print CMD and its shared command unless its recorded result still holds.
  stale() {
    if grep -qxF -- "$1" "${tmp}/keep"; then return; fi
    t=$(C=$1 awk '$1 != "all" && substr($0, length($1) + 2) == ENVIRON["C"] { print $1; exit }' "${ran}" 2>/dev/null) || t=
    if [ -z "${all}" ] && [ -n "${t}" ] && grep -qxF "pass $1" "${results}" 2>/dev/null; then
      case $1 in
        *'# inputs: '*)
          p=${1##*# inputs: }
          if printf '%s\n' "${p}" | xargs git diff --quiet "${t}" "${w}" -- 2>/dev/null &&
            ! printf '%s\n' "${p}" | xargs git diff --quiet "${e}" "${w}" -- 2>/dev/null; then return; fi
          ;;
        *) if [ "${t}" = "${w}" ]; then return; fi ;;
      esac
    fi
    printf '%s\n' "$1"
    shared "$1"
  }
  while IFS= read -r cmd; do
    stale "${cmd}"
  done <"${tmp}/checks" >"${tmp}/stale"
  while IFS= read -r cmd; do
    suite=$(shared "${cmd}")
    printf '%s %s\n' "${w}" "${cmd}" >>"${tmp}/ran"
    if ! grep -qxF -- "${cmd}" "${tmp}/stale" && { [ -z "${suite}" ] || ! grep -qxF -- "${suite}" "${tmp}/stale"; }; then
      printf 'pass %s\n' "${cmd}" >>"${results}.tmp"
      continue
    fi
    same=0
    if [ -n "${suite}" ]; then same=$(grep -cxF -- "${suite}" "${tmp}/suites" || true); fi
    if [ "${same}" -gt 1 ]; then
      n=$(grep -nxF -- "${suite}" "${tmp}/suites" | sed -n 1p | cut -d: -f1)
      in=${tmp}/${n}
      # A shared suite ended at the limit fails each check of its group.
      if [ ! -f "${in}" ]; then
        limited /dev/null sh -c "${suite}" </dev/null >"${in}"
        if [ "${r}" -eq 2 ]; then : >"${in}.ended"; fi
      fi
      run="${cmd#"${suite}" | }"
    else
      run=${cmd}
      in=/dev/null
    fi
    # An area's check gets the commit it is checked against, as in CI.
    against=
    case ${all}${cmd} in
      1'sh ci/check.sh '*) against=${m:-origin/main} ;;
      *) ;;
    esac
    if [ -f "${in}.ended" ]; then
      r=2
    elif grep -qxF -- "${cmd}" "${tmp}/lints"; then
      # Uncolored: Prettier colors its output where CI is set.
      limited '' env NO_COLOR=1 sh -c "${run}" </dev/null >"${tmp}/lint" 2>&1
      if [ "${r}" -ne 0 ]; then printf 'build: %s\n' "${cmd}" | cat - "${tmp}/lint" >&2; fi
    elif [ -n "${against}" ]; then
      area "${run}" "${tmp}/run" <"${in}"
    else
      limited /dev/null sh -c "${run}" <"${in}" >/dev/null
    fi
    v=pass
    names=
    if [ "${r}" -ne 0 ]; then
      v=fail
      if [ -n "${against}" ] && [ "${r}" -eq 1 ]; then on_main "${cmd}" </dev/null; fi
    fi
    if [ "${v}" = fail ]; then failures=1; fi
    printf '%s %s%s\n' "${v}" "${cmd}" "${names:+: ${names}}" >>"${results}.tmp"
  done <"${tmp}/checks"
  b=${m:-${e}}
  pre=${w}
  w=$(tree)
  git diff --name-only --no-renames "${b}" origin/main | LC_ALL=C sort >"${tmp}/main"
  git diff --name-only --no-renames "${b}" "${w}" | LC_ALL=C sort >"${tmp}/build"
  LC_ALL=C comm -12 "${tmp}/main" "${tmp}/build" | sed 's/^/fail merge origin\/main, which also changed /' >"${tmp}/both"
  if grep . "${tmp}/both" >>"${results}.tmp"; then failures=1; fi
  # all: check all passed on these files.
  if [ -z "${failures}" ] && { [ -n "${all}" ] || grep -qxF "all ${pre}" "${ran}" 2>/dev/null; }; then echo "all ${pre}" >>"${tmp}/ran"; fi
  if [ -z "${failures}" ] && [ -n "${all}" ]; then rm -f "${unchecked}"; fi
  # The tree each selected area passed on: a kept one's, else these files'.
  if [ -f "${tmp}/areas" ]; then
    W=${pre} awk 'FILENAME == ARGV[1] { k[substr($0, length($1) + 2)] = $1; next }
      FILENAME == ARGV[2] { if (sub(/^pass sh ci\/check\.sh /, "")) p[$0] = 1; next }
      $0 in k { print k[$0] " " $0; next }
      $0 in p { print ENVIRON["W"] " " $0 }' "${tmp}/kept" "${results}.tmp" "${tmp}/areas" >"${tmp}/passed"
    mv "${tmp}/passed" "${areas}"
  fi
  cat "${results}.tmp"
  echo "tree ${w}" >>"${results}.tmp"
  mv "${tmp}/ran" "${ran}"
  mv "${results}.tmp" "${results}"
  [ -z "${failures}" ]
  exit
fi

if [ "$1" = results ]; then
  shift
  bad=
  for f in "$@"; do
    if [ ! -f "${f}" ]; then printf 'build: no file: %s\n' "${f}" >&2; bad=1; fi
  done
  if [ -n "${bad}" ]; then exit 2; fi
  t=
  v=
  # Only the comparison exits 0 or 1 (v); any other failure exits over 2.
  trap 's=$?; rm -rf ${t:+"${t}"} || :; [ "${s}" = "${v}" ] || [ "${s}" -gt 2 ] || exit 3' EXIT
  m=$(git merge-base HEAD origin/main) || { echo 'build: no merge base with origin/main' >&2; exit 3; }
  w=$(tree)
  d=${PWD}/target/results
  mkdir -p "${d}"
  t=$(mktemp -d)
  # build TREE: set k to the key of TREE's code with the working tree's driver; build its binary unless cached.
  build() {
    k=$({
      git rev-parse "$1:core" "$1:Cargo.toml" "$1:Cargo.lock" "$1:rust-toolchain.toml" "${w}:core/examples/results.rs"
    } | git hash-object --stdin)
    if [ -x "${d}/${k}" ]; then return; fi
    mkdir "${t}/${k}"
    git archive "$1" | tar -xf - -C "${t}/${k}"
    mkdir -p "${t}/${k}/core/examples"
    cp core/examples/results.rs "${t}/${k}/core/examples/results.rs"
    # A private target, so no other build's library is linked.
    (cd "${t}/${k}" && CARGO_TARGET_DIR=${t}/${k}/target cargo build --quiet --release --locked --example results -p starlightpdf)
    cp "${t}/${k}/target/release/examples/results" "${d}/${k}.$$"
    mv "${d}/${k}.$$" "${d}/${k}"
  }
  # run FILE...: each file's path, then binary k's output and its status if not 0; cached per k and content where 0.
  run() {
    for f in "$@"; do
      echo "${f}"
      o=${d}/${k}-$(git hash-object "${f}")
      if [ -f "${o}" ]; then
        cat "${o}"
        continue
      fi
      s=0
      "${d}/${k}" "${f}" >"${o}.$$" || s=$?
      cat "${o}.$$"
      if [ "${s}" -eq 0 ]; then
        mv "${o}.$$" "${o}"
      else
        rm "${o}.$$"
        echo "exit ${s}"
      fi
    done
  }
  build "${m}"
  b=${k}
  run "$@" >"${t}/base"
  build "${w}"
  if [ "${k}" != "${b}" ]; then run "$@" >"${t}/tree"; fi
  if [ "${k}" = "${b}" ] || cmp -s "${t}/base" "${t}/tree"; then
    cat "${t}/base"
    v=0
  else
    l=$(cat "${t}/base" "${t}/tree" | wc -l)
    diff -U "$((l))" --label "merge base ${m}" --label 'working tree' "${t}/base" "${t}/tree" || [ $? -eq 1 ] || exit 3
    v=1
  fi
  exit "${v}"
fi

[ -f "${state}" ] || exit 0
# A finished build is kept for the pane; a new build's state differs from it.
if cmp -s "${state}" "${done}"; then exit 0; fi

if [ "$1" = prompt ]; then
  case $(cat) in
    *'<task-notification>'*) exit 0 ;;
    *) ;;
  esac
  now=$(date +%s)
  { echo "${now}" >"${clock}.$$" && mv "${clock}.$$" "${clock}"; } || true
  if grep -qx 'status: paused' "${state}"; then
    sed 's/^status: paused$/status: working/' "${state}" >"${state}.$$"
    mv "${state}.$$" "${state}"
  fi
  exit 0
fi

if grep -q '^status: blocked$' "${state}"; then
  if [ "$1" = stop ]; then rm -f "${clock}"; fi
  exit 0
fi

paused=
if grep -qx 'status: paused' "${state}"; then paused=1; fi
# Unless paused, the clock starts if it is not running.
if [ -z "${paused}" ]; then
  now=$(date +%s)
  started=$(cat "${clock}" 2>/dev/null || true)
  case ${started} in
    '' | *[!0-9]*)
      started=${now}
      { echo "${now}" >"${clock}.$$" && mv "${clock}.$$" "${clock}"; } || true
      ;;
    *) ;;
  esac
  if [ $((now - started)) -gt "${limit}" ]; then
    { echo 'status: paused' && grep -v '^status: ' "${state}"; } >"${state}.$$"
    mv "${state}.$$" "${state}"
    rm -f "${clock}"
    if [ "$1" = stop ]; then
      echo '{"systemMessage":"build: paused after 72 hours without the user"}'
      exit 0
    fi
    paused=1
  fi
fi
if [ -n "${paused}" ]; then
  if [ "$1" = tool ]; then
    echo 'build: paused after 72 hours without the user. Stop and ask whether to continue.' >&2
    exit 2
  fi
  exit 0
fi

input=
[ -t 0 ] || input=$(cat | LC_ALL=C tr '\n' ' ')

if [ "$1" = tool ]; then
  if printf '%s\n' "${input}" | LC_ALL=C awk '/"tool_name"[[:space:]]*:[[:space:]]*"(Agent|SendMessage)"/ { f = 1 } END { exit !f }'; then
    # Escaped backslashes and quotes are set aside, so lines split only on line breaks and string ends.
    l=$(printf '%s\n' "${input}" |
      LC_ALL=C awk '{ gsub(/\\\\/, "\003"); gsub(/\\"/, "\004"); n = split($0, a, /\\n|"/); for (i = 1; i <= n; i++) if (tolower(a[i]) ~ /co-authored-by:/) { print a[i]; break } }' |
      LC_ALL=C tr '\003\004' '\\"')
    if [ -n "${l}" ]; then
      printf 'build: no Co-Authored-By trailer in a brief or message; each agent adds its own: %s\n' "${l}" >&2
      exit 2
    fi
  fi
  printf '%s\n' "${input}" | LC_ALL=C awk '/"tool_name"[[:space:]]*:[[:space:]]*"Bash"/ { f = 1 } END { exit !f }' || exit 0
  # Flags: ok, then what the command runs: prompt, merge, create, rm. Outside a strict subset of shell, or when perl
  # fails, the plain match runs over the whole command; inside it, over all but text. rm is judged on any full parse.
  f=$(printf '%s\n' "${input}" | perl -MJSON::PP -e 'use strict; use warnings;
    my %allow = map { $_ => 1 } qw(cat echo grep printf tee);
    my %sub = (git => { map { $_ => 1 } qw(commit log) }, gh => { map { $_ => 1 } qw(pr issue) });
    my %read = map { $_ => 1 } qw(head tail grep wc sort uniq cut cat tee);
    # Keywords, and commands that redefine others.
    my %odd = map { $_ => 1 } qw(! if then else elif fi do done while until for in case esac select function coproc time
      repeat foreach end always nocorrect noglob eval alias hash trap);
    our ($s, $depth) = ("", 0);
    # ok: the command stays in the subset; open: heredocs whose body is unread.
    my ($ok, $open, $rm, $cd) = (1, 0);
    sub flags { my $t = shift; return ($t =~ /hook\.sh["\x27]? prompt/ ? "prompt" : (), $t =~ /gh pr merge/ ? "merge" : (), $t =~ /gh pr (?:create|new)/ ? "create" : ()) }
    # judge(WORDS, HEREDOCS): a simple command; returns its record. A word: value v, quoted ranges q, texts t of its
    # substitutions, expands x, holds $( sub, unquoted glob g, brace or tilde e.
    sub judge {
      my ($w, $h) = @_;
      my @c = @$w;
      shift @c while @c && $c[0]{v} =~ /^[A-Za-z_][A-Za-z0-9_]*\+?=/;
      my $n = @c ? $c[0]{v} : "";
      $ok = 0 if $odd{$n} || @c && ($c[0]{g} || $c[0]{e});
      my $k = $allow{$n} ? 1 : @c > 1 && $sub{$n} && $sub{$n}{ $c[1]{v} } ? 2 : 0;
      $k = 0 if $n eq "printf" && @c > 1 && $c[1]{v} =~ /^-v/;
      if ($k) { $_->{arg} = 1 for @c[$k .. $#c] }
      $ok = 0 if grep { $_->{sub} && !$_->{arg} } @$w;
      my $r = { allow => $k, read => $read{$n} && !($n eq "sort" && grep { $_->{v} =~ /^--c/ } @c),
        t => [map { @{ $_->{q} }, @{ $_->{t} } } grep { $_->{arg} } @c] };
      $_->{c} = $r for @$h;
      $rm ||= $n eq "rm" && ($cd || grep { $_->{x} || $_->{g} } @c[1 .. $#c]);
      $cd ||= $n eq "cd";
      return $r;
    }
    # expand(WORD, QUOTED): at $ or a backtick; true unless a plain $.
    sub expand {
      my ($x, $inq) = @_;
      if ($s =~ /\G`/gc) { $ok = 0; $s =~ /\G(?:[^`\\]|\\.)*+`/sgc or die; return 1 }
      $s =~ /\G\$/gc;
      if ($s =~ /\G\(/gc) {
        $ok = 0 if !$inq || $open || $s =~ /\G\(/;
        push @{ $x->{t} }, @{ script(")") };
        $x->{sub} = 1;
      }
      elsif ($s =~ /\G\{/gc) { $ok = 0 if $s !~ /\G[A-Za-z_][A-Za-z0-9_]*\}/; $s =~ /\G[^}]*\}/gc or die }
      elsif ($s =~ /\G[A-Za-z_][A-Za-z0-9_]*/gc) {}
      else { $ok = 0; return $s =~ /\G[0-9\@*#?\$!-]/gc }
      return 1;
    }
    # dq(WORD): the double-quoted text after its quote. Its ranges skip expansions.
    sub dq {
      my ($x) = @_;
      my $a = pos($s) - 1;
      while (1) {
        if ($s =~ /\G([^"\\\$`]+)/gc) { $x->{v} .= $1 }
        elsif ($s =~ /\G\\(.)/sgc) { $x->{v} .= $1 =~ /^[\$`"\\]$/ ? $1 : $1 eq "\n" ? "" : "\\$1" }
        elsif ($s =~ /\G"/gc) { push @{ $x->{q} }, [$a, pos $s]; return }
        elsif ($s =~ /\G(?=[\$`])/gc) { my $b = pos $s; if (expand($x, 1)) { push @{ $x->{q} }, [$a, $b]; $a = pos $s; $x->{x} = 1 } $x->{v} .= "\$" }
        else { die }
      }
    }
    sub word {
      my %x = (v => "", q => [], t => [], a => pos $s);
      while (1) {
        if ($s =~ /\G([^ \t\n;&|()<>\x27"\\\$`*?[{}~]+)/gc) { $x{v} .= $1 }
        elsif ($s =~ /\G([*?[])/gc) { $x{v} .= $1; $x{g} = 1 }
        elsif ($s =~ /\G([{}~])/gc) { $x{v} .= $1; $x{e} = 1 }
        elsif ($s =~ /\G\\(.?)/sgc) { $ok = 0; $x{v} .= $1 }
        elsif ($s =~ /\G\x27/gc) {
          my $a = pos($s) - 1;
          my $e = index $s, "\x27", $a + 1;
          die if $e < 0;
          $x{v} .= substr $s, $a + 1, $e - $a - 1;
          push @{ $x{q} }, [$a, $e + 1];
          pos($s) = $e + 1;
        }
        elsif ($s =~ /\G"/gc) { dq(\%x) }
        elsif ($s =~ /\G(?=[\$`])/gc) { $x{x} = 1 if expand(\%x, 0); $x{v} .= "\$" }
        else { return \%x }
      }
    }
    # body(HEREDOCS): read the bodies after a line break; each is text of its command.
    sub body {
      for my $d (@{ $_[0] }) {
        my ($a, $e) = (pos $s);
        while (!defined $e) {
          die if pos($s) >= length $s;
          my $b = pos $s;
          $s =~ /\G([^\n]*)\n?/gc;
          my $l = $1;
          $l =~ s/^\t+// if $d->{strip};
          if ($l eq $d->{d}) { $e = $b }
          elsif (index($l, $d->{d}) == 0) { $ok = 0 }
        }
        $open--;
        $ok = 0 if !$d->{quoted} && substr($s, $a, $e - $a) =~ /[`\\]|\$(?![A-Za-z_]|\{[A-Za-z_][A-Za-z0-9_]*\})/;
        push @{ $d->{c}{t} }, [$a, $e];
      }
    }
    # texts(PIPELINES): the texts of allowed commands piped into nothing but readers.
    sub texts {
      my @t;
      for my $p (@{ $_[0] }) {
        for my $i (0 .. $#$p) { push @t, @{ $p->[$i]{t} } if $p->[$i]{allow} && !grep { !$_->{read} } @$p[$i + 1 .. $#$p] }
      }
      return \@t;
    }
    # script(CLOSE): judge the commands up to an unmatched CLOSE, or the end; returns their texts.
    sub script {
      my ($close) = @_;
      local $depth = $depth + 1;
      die if $depth > 50;
      my (@w, @h, @here, @pipes, $join);
      my $paren = 0;
      my $cut = sub {
        if (@w || @h) {
          my $r = judge(\@w, \@h);
          if ($join) { push @{ $pipes[-1] }, $r } else { push @pipes, [$r] }
          push @here, @h;
          $join = ($_[0] // "") eq "|";
          @w = ();
          @h = ();
        }
      };
      while (1) {
        if ($s =~ /\G(?:[ \t]+|\\\n)/gc) {}
        elsif ($s =~ /\G#[^\n]*/gc) { $ok = 0 }
        elsif ($s =~ /\G\n/gc) { $cut->(); body(\@here); @here = () }
        elsif ($s =~ /\G[0-9]*(<<<|<<-?|[<>]&|<>|>>|>\||&>>?|[<>])[ \t]*/gc) {
          my ($op, $x) = ($1, word());
          $ok = 0 if $x->{v} eq "";
          if ($op =~ /^<<-?$/) {
            my $raw = substr $s, $x->{a}, pos($s) - $x->{a};
            $ok = 0 if $raw !~ /\A(["\x27]?)[\w.-]+\1\z/;
            $open++;
            push @h, { d => $x->{v}, quoted => scalar $raw =~ /["\x27\\]/, strip => $op eq "<<-" };
          }
        }
        elsif ($s =~ /\G(&&|\|\||;;|\|&|[;&|])/gc) { $ok = 0 if $1 eq ";;" || $1 eq "|&"; $cut->($1) }
        elsif ($s =~ /\G\(/gc) { $ok = 0; $cut->(); $paren++ }
        elsif ($s =~ /\G\)/gc) {
          $cut->();
          if ($paren) { $paren-- }
          elsif (defined $close) { die if @here; return texts(\@pipes) }
        }
        elsif ($s =~ /\G\z/gc) { last }
        else { push @w, word() }
      }
      $cut->();
      return texts(\@pipes);
    }
    my $c = eval { decode_json(<STDIN>)->{tool_input}{command} };
    exit 1 if !defined $c || ref $c;
    my @f = flags($c);
    if ((@f || $c =~ /\brm\b/) && length $c <= 65536) {
      $s = $c;
      if (my $t = eval { script() }) {
        my $live = $s;
        if ($ok) { substr($live, $_->[0], $_->[1] - $_->[0]) = "\n" x ($_->[1] - $_->[0]) for @$t }
        @f = (flags($live), $rm ? "rm" : ());
      }
    }
    print "ok @f\n";' 2>/dev/null) || f=
  case " ${f} " in
    *' ok '*) ;;
    *)
      case ${input} in
        *'hook.sh prompt'* | *'hook.sh\" prompt'* | *"hook.sh' prompt"*) f=prompt ;;
        *) ;;
      esac
      case ${input} in
        *'gh pr merge'*) f="${f} merge" ;;
        *) ;;
      esac
      case ${input} in
        *'gh pr create'* | *'gh pr new'*) f="${f} create" ;;
        *) ;;
      esac
      ;;
  esac
  f=" ${f} "
  case ${f} in
    *' prompt '*)
      echo 'build: only a user prompt restarts the clock' >&2
      exit 2
      ;;
    *' merge '*)
      echo "build: only the merge command merges during a build: ${merge}" >&2
      exit 2
      ;;
    *) ;;
  esac
  case ${f} in
    *' create '*)
      w=$(tree)
      if ! grep -qxF "all ${w}" "${ran}" 2>/dev/null; then
        echo 'build: every check and selected area must pass, or also fail on main, on the current files first: sh .claude/skills/build/hook.sh check all' >&2
        exit 2
      fi
      ;;
    *) ;;
  esac
  case ${f} in
    *' rm '*)
      echo 'build: rm prompts unless each path is literal: name it, with no variable, substitution, glob or earlier cd in the call' >&2
      exit 2
      ;;
    *) ;;
  esac
  exit 0
fi
# Each string's quotes become o and c (control characters never occur raw in JSON).
o=$(printf '\001')
c=$(printf '\002')
p=$(printf '%s\n' "${input}" | LC_ALL=C sed -E "s/\"(([^\"\\\\]|\\\\.)*)\"/${o}\\1${c}/g") || p=
case ${input} in
  *'"background_tasks"'*)
    # Keywords, ids and whether a command runs hook.sh check are kept and the rest blanked, so no text can split an entry.
    b=$(printf '%s\n' "${p}" | LC_ALL=C sed -E "
      s/${o}id${c}[[:space:]]*:[[:space:]]*${o}([A-Za-z0-9_-]+)${c}/@id@:%\\1%/g
      s/${o}command${c}[[:space:]]*:[[:space:]]*${o}[^${c}]*hook\\.sh(\\\\\"|')? check[^${c}]*${c}/@command@:@check@/g
      s/${o}(background_tasks|type|subagent|shell|status|running|pending)${c}/@\\1@/g
      s/${o}[^${c}]*${c}/\"\"/g") || b=
    case ${b} in
      *@background_tasks@*)
        b=${b#*@background_tasks@}
        e=$(printf '%s\n' "${b%%]*}" | tr '}' '\n')
        if [ "$1" = subagent ]; then
          a=$(printf '%s\n' "${p}" | LC_ALL=C sed -nE "s/.*${o}agent_id${c}[[:space:]]*:[[:space:]]*${o}([A-Za-z0-9_-]+)${c}.*/\\1/p")
          t=$(printf '%s\n' "${p}" | LC_ALL=C sed -nE "s/.*${o}agent_transcript_path${c}[[:space:]]*:[[:space:]]*${o}([^${c}\\\\]+)${c}.*/\\1/p")
          [ -n "${a}" ] || exit 0
          count=${dir}/refusals.${a}
          ids=$(printf '%s\n' "${e}" | sed -n '/@type@[[:space:]]*:[[:space:]]*@shell@/p' |
            sed -nE '/@status@[[:space:]]*:[[:space:]]*@(running|pending)@/s/.*@id@:%([A-Za-z0-9_-]*)%.*/\1/p' | tr '\n' ' ')
          i=
          if [ -n "${ids}" ]; then
            g=$(LC_ALL=C grep -oE 'Command running in background with ID: [A-Za-z0-9_-]+\.' -- "${t}" 2>/dev/null) || g=
            for k in ${ids}; do
              case ${g} in
                *"ID: ${k}."*)
                  i=${k}
                  break
                  ;;
                *) ;;
              esac
            done
          fi
          if [ -n "${i}" ]; then
            x=$(printf '%s\n' "${p}" |
              LC_ALL=C sed -nE "s/.*\\{(([^{}${o}]|${o}[^${c}]*${c})*${o}id${c}[[:space:]]*:[[:space:]]*${o}${i}${c}([^{}${o}]|${o}[^${c}]*${c})*)\\}.*/\\1/p" |
              LC_ALL=C sed -nE "s/.*${o}command${c}[[:space:]]*:[[:space:]]*${o}([^${c}]*)${c}.*/\\1/p")
            refuse "your background command ends when you stop; wait for it: ${x}"
          fi
          rm -f "${count}"
          exit 0
        fi
        if printf '%s\n' "${e}" |
          awk '/@type@[[:space:]]*:[[:space:]]*@subagent@/ && /@status@[[:space:]]*:[[:space:]]*@(running|pending)@/ { f = 1 } END { exit !f }'; then
          exit 0
        fi
        # The main session's background check, while a live process holds the check lock.
        l=$(readlink "${lock}" 2>/dev/null) || l=
        case ${l} in
          '' | 0* | *[!0-9]*) ;;
          *)
            if kill -0 "${l}" 2>/dev/null && printf '%s\n' "${e}" |
              awk '/@type@[[:space:]]*:[[:space:]]*@shell@/ && /@status@[[:space:]]*:[[:space:]]*@running@/ && /@command@:@check@/ { f = 1 } END { exit !f }'; then
              exit 0
            fi
            ;;
        esac
        # A running shell whose id a subagent's transcript holds.
        t=$(printf '%s\n' "${p}" | LC_ALL=C sed -nE "s/.*${o}transcript_path${c}[[:space:]]*:[[:space:]]*${o}([^${c}\\\\]+)${c}.*/\\1/p")
        ids=$(printf '%s\n' "${e}" | sed -n '/@type@[[:space:]]*:[[:space:]]*@shell@/p' |
          sed -n '/@status@[[:space:]]*:[[:space:]]*@running@/s/.*@id@:%\([A-Za-z0-9_-]*\)%.*/\1/p')
        if [ -n "${t}" ] && [ -n "${ids}" ] &&
          grep -qsF -e "${ids}" -- "${t%.jsonl}/subagents"/agent-*.jsonl; then
          exit 0
        fi
        ;;
      *) ;;
    esac
    ;;
  *) ;;
esac
[ "$1" = stop ] || exit 0

grep -q '^check: .' "${state}" || refuse "no check: lines in ${state}"
[ -f "${results}" ] || refuse "the checks have not run; ${again}"

f=$(failing)
if [ -n "${f}" ]; then refuse "check not passing: ${f}; delegate the fix, then ${again}"; fi

w=$(tree)
grep -qxF "tree ${w}" "${results}" || refuse "files changed since the checks ran; ${again}"
grep -qxF "${w}" "${reviewed}" 2>/dev/null ||
  refuse "checks pass; review the current files and, once clean, run: sh .claude/skills/build/hook.sh reviewed"

h=$(git rev-parse HEAD 2>/dev/null || true)
last=$(cat "${merged}" 2>/dev/null || true)
if [ "${last}" = "${h}" ] && grep -qxF "${h}" "${behind}" 2>/dev/null; then
  heads=$(wc -l <"${behind}")
  if [ "${heads}" -le 3 ]; then
    refuse "head is behind main; merge origin/main, run ${again#run: }, review the changed lines, run: sh .claude/skills/build/hook.sh reviewed, push, record a new verdict, then run ${merge}"
  fi
fi

if ! grep -q '^pr: .' "${state}"; then
  refuse "checks pass; open the pull request and add 'pr: <url>' to ${state}"
fi

pr=$(awk 'sub(/^pr: /, "") { print; exit }' "${state}")
# A code scanning alert alone is left to the merge command.
ci_buckets
if [ -n "${gherr}" ]; then refuse "gh failed: ${gherr}"; fi
case ${buckets} in
  *fail* | *cancel*) refuse "CI failing on ${pr}; delegate the fix, review the changed lines, run: sh .claude/skills/build/hook.sh reviewed, push, then follow the new run" ;;
  *pending*) refuse "CI pending on ${pr}; wait with: sh .claude/skills/build/hook.sh ci (Bash timeout 600000)" ;;
  *) ;;
esac

if ! grep -q '^comment: .' "${state}"; then
  refuse "CI is green; post the ideas and retro comment on ${pr} and add 'comment: <url>' to ${state}"
fi

last=$(cat "${merged}" 2>/dev/null || true)
if [ ! -f "${merged}" ] || [ "${last}" != "${h}" ]; then
  refuse "comment recorded; run the merge command on the current head: ${merge}"
fi

cp "${state}" "${done}"
rm -f "${count}" "${clock}" "${merged}"
drop_copies
