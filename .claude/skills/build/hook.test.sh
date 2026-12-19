#!/bin/sh
# Tests for hook.sh. Run: sh hook.test.sh [TEXT], TEXT to run only the cases whose name contains it.
set -eu -o pipefail
sel=${1-}

hook="$(cd "$(dirname "$0")" && pwd)/hook.sh"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
export TMPDIR="${tmp}"
proj="${tmp}/proj"
export CLAUDE_PROJECT_DIR="${proj}"

# Stub gh: logs its args to gh.log. Answers issue N's blocked_by
# query with gh.blocked.N (none if absent); the pull request's head,
# labels and body with gh.head, gh.labels and gh.body; its checks with
# gh.checks ("NAME BUCKET LINK" lines); a merge with gh.merge.err and
# exit gh.merge.code (default 0); a pr edit with nothing. issue edit N
# --add-label building claims N. With gh.issues ("NUMBER BUILDING" lines),
# issue list prints it after a delay (search lags); issue view N, whether N is claimed.
# api graphql: review threads' isResolved values, gh.threads.
# main's latest run of the ci workflow (api on actions runs): gh.main, a "CONCLUSION RUN_ID HEAD_SHA URL" line (none
# if absent); its failed jobs (api on runs/ID/jobs): gh.jobs, a name per line; api on a run: gh.run ("ATTEMPT STATUS PATH").
# issue view N --json title: gh.title (t).
# With gh.once, a call (only one whose args hold gh.when, if any) writes it to stderr, exits 1 and removes it: a transient error.
# Else prints gh.out (default pass), exits gh.code (default 0), writes gh.err to stderr; stop's
# pr checks rows come from here: "BUCKET<TAB>WORKFLOW<TAB>NAME<TAB>STATE<TAB>LINK" lines, or their first columns.
# run rerun: exits 1 with gh.rerun.fail; else attempt 2 in progress; the next
# pr checks still prints gh.out, then gh.rerun replaces it and the attempt completes.
mkdir "${tmp}/bin"
cat >"${tmp}/bin/gh" <<'END'
#!/bin/sh
t=$(dirname "$0")/..
echo "$*" >>"$t/gh.log"
w=$(cat "$t/gh.when" 2>/dev/null) || w=
if [ -f "$t/gh.once" ]; then
  case "$*" in
    *"${w}"*)
      cat "$t/gh.once" >&2
      rm -f "$t/gh.once"
      exit 1
      ;;
    *) ;;
  esac
fi
case "$*" in
  *actions/runs/[0-9]*)
    case "$*" in */jobs*) cat "$t/gh.jobs" ;; *) cat "$t/gh.run" ;; esac 2>/dev/null
    exit 0
    ;;
  'issue view '*' --json title '*)
    cat "$t/gh.title" 2>/dev/null || echo t
    exit 0
    ;;
  'run rerun '*)
    if [ -f "$t/gh.rerun.fail" ]; then exit 1; fi
    if [ -f "$t/gh.rerun" ]; then mv "$t/gh.rerun" "$t/gh.next"; fi
    echo '2 in_progress .github/workflows/ci.yml' >"$t/gh.run"
    exit 0
    ;;
  *actions/*runs*)
    cat "$t/gh.main" 2>/dev/null
    exit 0
    ;;
  *issues/*/dependencies/blocked_by*)
    n=$*
    n=${n#*issues/}
    cat "$t/gh.blocked.${n%%/*}" 2>/dev/null
    exit 0
    ;;
  'pr view '*' --json headRefOid,labels,body '*)
    cat "$t/gh.head"
    sed 's/^/label: /' "$t/gh.labels"
    echo body:
    exec cat "$t/gh.body"
    ;;
  'pr checks '*' --json name,bucket,link '*)
    if [ ! -s "$t/gh.checks" ]; then
      echo "no checks reported on the '81-x' branch" >&2
      exit 1
    fi
    cat "$t/gh.checks"
    if grep -Eq ' (fail|cancel) ' "$t/gh.checks"; then exit 1; fi
    if grep -q ' pending ' "$t/gh.checks"; then exit 8; fi
    exit 0
    ;;
  'issue list '*)
    if [ -f "$t/gh.issues" ]; then
      sleep 0.5
      exec cat "$t/gh.issues"
    fi
    ;;
  'issue view '*)
    if [ -f "$t/gh.issues" ]; then
      n=$*
      n=${n#issue view }
      if grep -qx "${n%% *}" "$t/gh.claimed" 2>/dev/null; then echo true; else echo false; fi
      exit 0
    fi
    ;;
  'issue edit '*' --add-label building')
    n=$*
    n=${n#issue edit }
    echo "${n%% *}" >>"$t/gh.claimed"
    exit 0
    ;;
  'api graphql '*)
    cat "$t/gh.threads" 2>/dev/null
    exit 0
    ;;
  'pr edit '*) exit 0 ;;
  'pr merge '*)
    if [ -f "$t/gh.merge.err" ]; then cat "$t/gh.merge.err" >&2; fi
    exit "$(cat "$t/gh.merge.code" 2>/dev/null || echo 0)"
    ;;
  *) ;;
esac
if [ -f "$t/gh.err" ]; then cat "$t/gh.err" >&2; fi
if [ -f "$t/gh.out" ]; then cat "$t/gh.out"; else echo pass; fi
if [ "$1" = pr ] && [ -f "$t/gh.next" ]; then
  mv "$t/gh.next" "$t/gh.out"
  echo '2 completed .github/workflows/ci.yml' >"$t/gh.run"
fi
if [ -f "$t/gh.code" ]; then exit "$(cat "$t/gh.code")"; fi
END
chmod +x "${tmp}/bin/gh"
PATH="${tmp}/bin:${PATH}"
export PATH

# gh_says OUTPUT_PRINTF CODE STDERR: what the stub gh does from now on.
gh_says() {
  printf %b "$1" >"${tmp}/gh.out"
  echo "$2" >"${tmp}/gh.code"
  printf %b "$3" >"${tmp}/gh.err"
}
dir="${proj}/.claude/build"
state="${dir}/state"
results="${dir}/results"
clock="${dir}/started"
failed=0
mode=stop
matched=0
nl='
'
listed=

# want NAME...: on=1 when no TEXT was given or a NAME contains it; the named cases of the block it guards.
want() {
  listed=${nl}
  on=0
  [ -n "${sel}" ] || on=1
  for case_name in "$@"; do
    listed="${listed}${case_name}${nl}"
    case ${case_name} in
      *"${sel}"*) on=1 ;;
      *) ;;
    esac
  done
}

# report NAME: reports "ok NAME" if TEXT selects it; a NAME its guard did not list fails.
report() {
  case ${listed} in
    *"${nl}$1${nl}"*) ;;
    *)
      echo "FAIL $1: not in its guard's names"
      failed=1
      return
      ;;
  esac
  case $1 in
    *"${sel}"*)
      echo "ok $1"
      matched=1
      ;;
    *) ;;
  esac
}

# run NAME WANT_EXIT WANT_OUTPUT_PATTERN: a passing case reports "ok NAME".
run() {
  code=0
  echo >"${tmp}/out"
  sh "${hook}" "${mode}" </dev/null >>"${tmp}/out" 2>"${tmp}/err" || code=$?
  if [ "${code}" -ne "$2" ] || ! grep -q "$3" "${tmp}/err" "${tmp}/out"; then
    msg=$(cat "${tmp}/err")
    echo "FAIL $1: exit ${code}, stderr: ${msg}"
    failed=1
    case $1 in
      *"${sel}"*) matched=1 ;;
      *) ;;
    esac
  else
    report "$1"
  fi
}

# expect [-n NAME] COMMAND...: with a name, the case reports "ok NAME".
expect() {
  label=
  if [ "$1" = -n ]; then
    label=$2
    shift 2
  fi
  if "$@"; then
    if [ -n "${label}" ]; then report "${label}"; fi
  else
    echo "FAIL ${label:-$*}"
    failed=1
    case ${label} in
      '') ;;
      *"${sel}"*) matched=1 ;;
      *) ;;
    esac
  fi
}

# One local origin with one commit, shared by every case.
origin="${tmp}/origin.git"
git init -q --bare -b main "${origin}"
root=$(git -C "${origin}" mktree </dev/null)
first=$(git -C "${origin}" -c user.name=t -c user.email=t@example.test commit-tree -m init "${root}")
git -C "${origin}" update-ref refs/heads/main "${first}"

# A repository on that origin, made once; no case writes to the origin.
mkdir -p "${dir}"
git init -q -b main "${proj}"
echo '.claude/build/' >"${proj}/.gitignore"
git -C "${proj}" remote add origin "${origin}"
git -C "${proj}" fetch -q origin main
git -C "${proj}" update-ref refs/heads/main origin/main
mv "${proj}" "${tmp}/fresh"

# reset STATE_TEXT: a copy of that repository, and that state file if given.
reset() {
  rm -rf "${proj}" "${tmp}"/gh.*
  cp -R "${tmp}/fresh" "${proj}"
  if [ $# -gt 0 ]; then printf %b "$1" >"${state}"; fi
}

check() {
  mode=check
  run "$@"
  mode=stop
}

# reviewed: finish an unneeded run, then record a clean review of the current files.
reviewed() {
  sh "${hook}" unneeded true </dev/null >/dev/null 2>&1 || true
  sh "${hook}" reviewed </dev/null >/dev/null 2>&1 || true
}

# stop_says WANT PATTERN: good=0 unless stop exits WANT with output matching PATTERN.
stop_says() {
  code=0
  echo >"${tmp}/out"
  sh "${hook}" stop </dev/null >>"${tmp}/out" 2>&1 || code=$?
  if [ "${code}" -ne "$1" ] || ! grep -q "$2" "${tmp}/out"; then good=0; fi
}

# Stop: inactive and blocked.
want "no state allows stop"
if [ "${on}" -eq 1 ]; then
  reset
  run "no state allows stop" 0 ''
fi

want "blocked allows stop"
if [ "${on}" -eq 1 ]; then
  reset 'status: blocked\ncheck: false\n'
  echo 0 >"${clock}"
  run "blocked allows stop" 0 ''
  expect test -f "${state}"
  expect test ! -e "${clock}"
fi

# Stop: checks must have passed on the files as they are now.
want "no checks refuses"
if [ "${on}" -eq 1 ]; then
  reset 'status: working\npr: https://example.test/1\n'
  run "no checks refuses" 2 'no check'
fi

want "checks never run refuses"
if [ "${on}" -eq 1 ]; then
  reset 'status: working\ncheck: true\npr: https://example.test/1\n'
  run "checks never run refuses" 2 'hook.sh check'
fi

want "check: fails when a check fails" "failing check refuses"
if [ "${on}" -eq 1 ]; then
  reset 'status: working\ncheck: true\ncheck: echo boom; false\npr: https://example.test/1\n'
  check "check: fails when a check fails" 1 'fail echo boom; false'
  run "failing check refuses" 2 'not passing: echo boom; false'
  expect test -f "${state}"
fi

want "check: passes without a pr" "missing pr refuses"
if [ "${on}" -eq 1 ]; then
  reset 'status: working\ncheck: true\n'
  check "check: passes without a pr" 0 'pass true'
  reviewed
  run "missing pr refuses" 2 'pr:'
fi

want "check: runs from the root"
if [ "${on}" -eq 1 ]; then
  reset 'status: working\ncheck: test -f marker\npr: https://example.test/1\ncomment: https://example.test/1#c\n'
  : >"${proj}/marker"
  check "check: runs from the root" 0 'pass test -f marker'
fi

want "check: passes" "files changed since the checks refuses"
if [ "${on}" -eq 1 ]; then
  reset 'status: working\ncheck: true\npr: https://example.test/1\n'
  check "check: passes" 0 'pass true'
  echo change >"${proj}/file"
  run "files changed since the checks refuses" 2 'changed'
fi

want "check: passes" "check added since the run refuses"
if [ "${on}" -eq 1 ]; then
  reset 'status: working\ncheck: true\npr: https://example.test/1\n'
  check "check: passes" 0 'pass true'
  echo 'check: false' >>"${state}"
  run "check added since the run refuses" 2 'not passing: false'
fi

# Stop: once the checks pass, a clean review of the current files must be recorded, then the pull request.
want "check: passes without a pr" "stop asks for the review"
if [ "${on}" -eq 1 ]; then
  reset 'status: working\ncheck: true\n'
  check "check: passes without a pr" 0 'pass true'
  run "stop asks for the review" 2 'hook.sh reviewed'
fi

want "check: passes without a pr" "reviewed stop asks for the pull request"
if [ "${on}" -eq 1 ]; then
  reset 'status: working\ncheck: true\n'
  check "check: passes without a pr" 0 'pass true'
  good=1
  stop_says 2 'hook.sh reviewed'
  reviewed
  stop_says 2 'pr:'
  ! grep -q 'hook.sh reviewed' "${tmp}/out" || good=0
  expect -n "reviewed stop asks for the pull request" test "${good}" -eq 1
fi

want "check: passes without a pr" "review before a file change does not count"
if [ "${on}" -eq 1 ]; then
  reset 'status: working\ncheck: true\n'
  echo a >"${proj}/file"
  git -C "${proj}" add file
  git -C "${proj}" -c user.name=t -c user.email=t@t commit -qm file
  check "check: passes without a pr" 0 'pass true'
  reviewed
  echo b >"${proj}/file"
  check "check: passes without a pr" 0 'pass true'
  run "review before a file change does not count" 2 'hook.sh reviewed'
fi

# Stop: CI on the pull request must be green (gh pr checks buckets).
pr_state='status: working\ncheck: true\npr: https://example.test/1\n'
commented="${pr_state}comment: https://example.test/1#c\n"

want "check: passes" "pending CI check refuses" "skipping CI check counts as green"
if [ "${on}" -eq 1 ]; then
  reset "${commented}"
  check "check: passes" 0 'pass true'
  reviewed
  gh_says 'pass\npending\n' 8 ''
  run "pending CI check refuses" 2 'pending'
  expect test ! -e "${dir}/done"
  expect grep -qxF 'pr checks https://example.test/1 --json bucket,workflow,name,state,link --jq .[] | [.bucket, .workflow, .name, .state, .link] | @tsv' "${tmp}/gh.log"
  gh_says 'pass\nskipping\n' 0 ''
  run "skipping CI check counts as green" 2 'hook.sh merge'
  expect test ! -e "${dir}/done"
fi

want "check: passes" "failing CI check refuses" "cancelled CI check refuses"
if [ "${on}" -eq 1 ]; then
  reset "${pr_state}"
  check "check: passes" 0 'pass true'
  reviewed
  gh_says 'pass\nfail\npending\n' 1 ''
  run "failing CI check refuses" 2 'failing'
  expect test ! -e "${dir}/done"
  gh_says 'pass\ncancel\n' 1 ''
  run "cancelled CI check refuses" 2 'failing'
  expect test ! -e "${dir}/done"
fi

want "check: passes" "no CI checks counts as green"
if [ "${on}" -eq 1 ]; then
  reset "${commented}"
  check "check: passes" 0 'pass true'
  reviewed
  gh_says '' 1 "no checks reported on the 'main' branch\n"
  run "no CI checks counts as green" 2 'hook.sh merge'
  expect test ! -e "${dir}/done"
fi

want "check: passes" "other gh failure refuses"
if [ "${on}" -eq 1 ]; then
  reset "${pr_state}"
  check "check: passes" 0 'pass true'
  reviewed
  gh_says '' 4 'gh: authentication required'
  run "other gh failure refuses" 2 '.'
  expect test ! -e "${dir}/done"
fi

# A gh warning on stderr is never read as a bucket.
want "check: passes" "gh warning on stderr counts as green"
if [ "${on}" -eq 1 ]; then
  reset "${commented}"
  check "check: passes" 0 'pass true'
  reviewed
  gh_says 'pass\n' 0 'warning: 1 check failed to load\n'
  run "gh warning on stderr counts as green" 2 'hook.sh merge'
  expect test ! -e "${dir}/done"
fi

want "check: passes" "pending CI names the wait command"
if [ "${on}" -eq 1 ]; then
  reset "${commented}"
  check "check: passes" 0 'pass true'
  reviewed
  gh_says 'pending\n' 8 ''
  run "pending CI names the wait command" 2 'hook.sh ci'
fi

# CI wait: hook.sh ci reads pr: from the state and the pull request's checks as stop does, polling until they are
# green or failed or its limit passes: CI_LIMIT seconds, by default 510. It prints green, failed or pending.
# sleep and date +%s are stubbed: time passes only by sleep, its total in slept, so no case really waits.
mkdir "${tmp}/clock"
cat >"${tmp}/clock/sleep" <<'END'
#!/bin/sh
f=$(dirname "$0")/../slept
awk -v a="$(cat "$f" 2>/dev/null || echo 0)" -v b="${1%s}" 'BEGIN { print a + b }' >"$f.new"
mv "$f.new" "$f"
END
cat >"${tmp}/clock/date" <<'END'
#!/bin/sh
if [ "$*" = +%s ]; then
  awk -v a="$(cat "$(dirname "$0")/../slept" 2>/dev/null || echo 0)" 'BEGIN { printf "%d\n", 2000000000 + a }'
  exit 0
fi
exec /bin/date "$@"
END
chmod +x "${tmp}/clock/sleep" "${tmp}/clock/date"
# ci_runs [LIMIT]: hook.sh ci on the stubbed clock, with CI_LIMIT=LIMIT if given; stdout in out; sets slept.
ci_runs() {
  rm -f "${tmp}/slept"
  code=0
  if [ $# -gt 0 ]; then
    CI_LIMIT=$1 PATH="${tmp}/clock:${PATH}" sh "${hook}" ci </dev/null >"${tmp}/out" 2>"${tmp}/err" || code=$?
  else
    PATH="${tmp}/clock:${PATH}" sh "${hook}" ci </dev/null >"${tmp}/out" 2>"${tmp}/err" || code=$?
  fi
  slept=$(cat "${tmp}/slept" 2>/dev/null) || slept=0
}
# waited MAX: good=0 unless ci slept more than 0 and at most MAX seconds.
waited() {
  awk -v s="${slept}" -v m="$1" 'BEGIN { exit !(s > 0 && s <= m) }' || good=0
}
want "ci: green"
if [ "${on}" -eq 1 ]; then
  reset "${pr_state}"
  gh_says 'pass\n' 0 ''
  ci_runs
  expect -n "ci: green" grep -qw green "${tmp}/out"
fi

want "ci: failed"
if [ "${on}" -eq 1 ]; then
  reset "${pr_state}"
  gh_says 'pass\nfail\n' 1 ''
  ci_runs
  expect -n "ci: failed" grep -qw failed "${tmp}/out"
fi

want "ci: pending at the limit"
if [ "${on}" -eq 1 ]; then
  reset "${pr_state}"
  gh_says 'pending\n' 8 ''
  ci_runs 30
  good=1
  grep -qw pending "${tmp}/out" || good=0
  waited 30
  expect -n "ci: pending at the limit" test "${good}" -eq 1
fi

want "ci: default limit within 9 minutes"
if [ "${on}" -eq 1 ]; then
  reset "${pr_state}"
  gh_says 'pending\n' 8 ''
  ci_runs
  good=1
  grep -qw pending "${tmp}/out" || good=0
  waited 540
  expect -n "ci: default limit within 9 minutes" test "${good}" -eq 1
fi

want "ci: retries a transient gh error"
if [ "${on}" -eq 1 ]; then
  reset "${pr_state}"
  echo 'HTTP 502: Bad Gateway (https://api.github.com/graphql)' >"${tmp}/gh.once"
  gh_says 'pass\n' 0 ''
  ci_runs
  expect -n "ci: retries a transient gh error" grep -qw green "${tmp}/out"
fi

# Right after the pull request opens, CI may report no checks yet.
want "ci: no checks reported is pending"
if [ "${on}" -eq 1 ]; then
  reset "${pr_state}"
  echo "no checks reported on the '81-x' branch" >"${tmp}/gh.once"
  gh_says 'pending\n' 8 ''
  ci_runs 30
  expect -n "ci: no checks reported is pending" grep -qw pending "${tmp}/out"
fi

# None by the limit counts as green, as in stop.
want "ci: no checks at the limit is green"
if [ "${on}" -eq 1 ]; then
  reset "${pr_state}"
  gh_says '' 1 "no checks reported on the '81-x' branch\n"
  ci_runs 30
  good=1
  grep -qw green "${tmp}/out" || good=0
  waited 30
  expect -n "ci: no checks at the limit is green" test "${good}" -eq 1
fi

want "ci: pending names the last gh error"
if [ "${on}" -eq 1 ]; then
  reset "${pr_state}"
  gh_says '' 4 'gh: authentication required'
  ci_runs 30
  good=1
  grep -qw pending "${tmp}/out" || good=0
  grep -q 'authentication required' "${tmp}/out" || good=0
  expect -n "ci: pending names the last gh error" test "${good}" -eq 1
fi

# row BUCKET STATE JOB NAME [WORKFLOW RUN]: a pr checks row of job JOB, by default of run 100 of Continuous integration.
row() {
  printf '%s\t%s\t%s\t%s\thttps://github.com/o/r/actions/runs/%s/job/%s\n' "$1" "${5:-Continuous integration}" "$4" "$2" "${6:-100}" "$3"
}
# job_line NAME CONCLUSION JOB: good=0 unless exactly one stdout line names NAME, with CONCLUSION and the command printing JOB's log.
job_line() {
  grep -F -- "$1" "${tmp}/out" >"${tmp}/line" || true
  n=$(wc -l <"${tmp}/line")
  [ "${n}" -eq 1 ] || good=0
  grep -qw "$2" "${tmp}/line" || good=0
  grep -qF "gh api --allow-escape-sequences repos/{owner}/{repo}/actions/jobs/$3/logs" "${tmp}/line" || good=0
}
# ci_ends LIMIT FIRST LINES: good=0 unless ci with limit LIMIT prints FIRST then LINES-1 lines, exiting 0 only on green.
ci_ends() {
  ci_runs "$1"
  if [ "$2" = green ]; then [ "${code}" -eq 0 ] || good=0; else [ "${code}" -ne 0 ] || good=0; fi
  IFS= read -r first <"${tmp}/out" || first=
  n=$(wc -l <"${tmp}/out")
  [ "${first}" = "$2" ] && [ "${n}" -eq "$3" ] || good=0
}
want "ci: failed names each failed job with its conclusion and log command"
if [ "${on}" -eq 1 ]; then
  good=1
  reset "${pr_state}"
  {
    row pass SUCCESS 9200 Changes
    row fail FAILURE 9201 'Check core on ubuntu-26.04'
    row cancel CANCELLED 9202 'Check fuzz-structure on macos-26'
    row fail TIMED_OUT 9203 'Check javascript-worker on windows-2025'
    row pending IN_PROGRESS 9204 'Check python on ubuntu-26.04'
    row fail FAILURE 9205 'All checks pass'
    printf 'fail\t\tCodeQL\tFAILURE\thttps://github.com/o/r/security/code-scanning/3\n'
  } >"${tmp}/gh.out"
  echo 1 >"${tmp}/gh.code"
  ci_ends 30 failed 4
  job_line 'Check core on ubuntu-26.04' failure 9201
  job_line 'Check fuzz-structure on macos-26' cancelled 9202
  job_line 'Check javascript-worker on windows-2025' 'timed out' 9203
  ! grep -qF -e 'All checks pass' -e CodeQL "${tmp}/out" || good=0
  ! grep -q '^run rerun ' "${tmp}/gh.log" || good=0
  # The aggregator failing alone is a failed job.
  reset "${pr_state}"
  {
    row pass SUCCESS 9200 Changes
    row fail FAILURE 9205 'All checks pass'
  } >"${tmp}/gh.out"
  echo 1 >"${tmp}/gh.code"
  ci_ends 30 failed 2
  job_line 'All checks pass' failure 9205
  expect -n "ci: failed names each failed job with its conclusion and log command" test "${good}" -eq 1
fi

# A completed first attempt of ci.yml whose only jobs not passing were cancelled is rerun once; its rows still listing the
# jobs rerun are pending. cancelled: such rows of run 100. reruns_are N: good=0 unless gh ran exactly N "run rerun 100 --failed".
cancelled() {
  row pass SUCCESS 9200 Changes
  row cancel CANCELLED 9202 'Check fuzz-structure on macos-26'
  row fail FAILURE 9205 'All checks pass'
}
reruns_are() {
  n=$(grep -c '^run rerun ' "${tmp}/gh.log") || true
  m=$(grep -cx 'run rerun 100 --failed' "${tmp}/gh.log") || true
  [ "${n}" -eq "$1" ] && [ "${m}" -eq "$1" ] || good=0
}
want "ci: reruns cancelled jobs once"
if [ "${on}" -eq 1 ]; then
  good=1
  for again in pass cancel; do
    reset "${pr_state}"
    cancelled >"${tmp}/gh.out"
    echo 1 >"${tmp}/gh.code"
    echo '1 completed .github/workflows/ci.yml' >"${tmp}/gh.run"
    if [ "${again}" = pass ]; then
      {
        row pass SUCCESS 9300 Changes
        row pass SUCCESS 9302 'Check fuzz-structure on macos-26'
        row pass SUCCESS 9305 'All checks pass'
      } >"${tmp}/gh.rerun"
      ci_ends 300 green 1
    else
      {
        row pass SUCCESS 9300 Changes
        row cancel CANCELLED 9302 'Check fuzz-structure on macos-26'
        row fail FAILURE 9305 'All checks pass'
      } >"${tmp}/gh.rerun"
      ci_ends 300 failed 2
      job_line 'Check fuzz-structure on macos-26' cancelled 9302
    fi
    reruns_are 1
  done
  # A transient gh error on the run query, then on the rerun: retried on the next poll.
  for when in 'actions/runs/100' 'run rerun'; do
    reset "${pr_state}"
    cancelled >"${tmp}/gh.out"
    echo 1 >"${tmp}/gh.code"
    echo '1 completed .github/workflows/ci.yml' >"${tmp}/gh.run"
    {
      row pass SUCCESS 9300 Changes
      row pass SUCCESS 9302 'Check fuzz-structure on macos-26'
      row pass SUCCESS 9305 'All checks pass'
    } >"${tmp}/gh.rerun"
    echo "${when}" >"${tmp}/gh.when"
    echo 'HTTP 502: Bad Gateway' >"${tmp}/gh.once"
    ci_ends 300 green 1
    if [ "${when}" = 'run rerun' ]; then reruns_are 2; else reruns_are 1; fi
  done
  # A rerun failing until the limit: pending naming its run.
  reset "${pr_state}"
  cancelled >"${tmp}/gh.out"
  echo 1 >"${tmp}/gh.code"
  echo '1 completed .github/workflows/ci.yml' >"${tmp}/gh.run"
  : >"${tmp}/gh.rerun.fail"
  ci_runs 30
  IFS= read -r first <"${tmp}/out" || first=
  case ${first} in pending*100*) ;; *) good=0 ;; esac
  [ "${code}" -eq 1 ] || good=0
  # Rerun before, a failed job beside, another workflow: failed at once. A run not completed: waits.
  for run in '2 completed .github/workflows/ci.yml' 'fail' '1 completed .github/workflows/codeql.yml' '1 in_progress .github/workflows/ci.yml'; do
    reset "${pr_state}"
    case ${run} in
      fail)
        run='1 completed .github/workflows/ci.yml'
        {
          cancelled
          row fail FAILURE 9201 'Check core on ubuntu-26.04'
        } >"${tmp}/gh.out"
        ;;
      *codeql*)
        {
          row pass SUCCESS 9200 Changes
          row cancel CANCELLED 9702 'Analyze (rust)' CodeQL 700
        } >"${tmp}/gh.out"
        ;;
      *) cancelled >"${tmp}/gh.out" ;;
    esac
    echo 1 >"${tmp}/gh.code"
    echo "${run}" >"${tmp}/gh.run"
    ci_runs 30
    IFS= read -r first <"${tmp}/out" || first=
    case ${run} in
      *in_progress*)
        case ${first} in pending*) ;; *) good=0 ;; esac
        waited 30
        ;;
      *) [ "${first}" = failed ] && [ "${slept}" = 0 ] || good=0 ;;
    esac
    reruns_are 0
  done
  expect -n "ci: reruns cancelled jobs once" test "${good}" -eq 1
fi

# Stop: the ideas and retro comment must be recorded once CI is green.
want "check: passes" "pending CI without a comment refuses for CI first" "green CI without a comment refuses" \
  "green CI with a comment asks for the merge"
if [ "${on}" -eq 1 ]; then
  reset "${pr_state}"
  check "check: passes" 0 'pass true'
  reviewed
  gh_says 'pending\n' 8 ''
  run "pending CI without a comment refuses for CI first" 2 'pending'
  gh_says 'pass\n' 0 ''
  run "green CI without a comment refuses" 2 'comment:'
  expect test ! -e "${dir}/done"
  echo 'comment: https://example.test/1#c' >>"${state}"
  run "green CI with a comment asks for the merge" 2 'hook.sh merge'
  expect test ! -e "${dir}/done"
fi

# gh is not asked before a pr is recorded.
want "check: passes without a pr" "missing pr refuses without asking gh"
if [ "${on}" -eq 1 ]; then
  reset 'status: working\ncheck: true\n'
  check "check: passes without a pr" 0 'pass true'
  reviewed
  run "missing pr refuses without asking gh" 2 'pr:'
  expect test ! -e "${tmp}/gh.log"
fi

# Stop while subagents run: the Stop hook input lists background_tasks.
shell='{"id":"b","type":"shell","status":"running"}'
# stop_is WANT INPUT: a refusable build; stop with that input exits WANT, else the case is bad.
good=1
stop_is() {
  code=0
  printf %s "$2" >"${tmp}/in"
  sh "${hook}" stop <"${tmp}/in" >/dev/null 2>&1 || code=$?
  [ "${code}" -eq "$1" ] || good=0
}
# stop_with WANT SESSION TASK...: stop_is on Stop hook input with those background
# tasks and transcript_path $transcript if set; a TASK is a subagent status, or a
# whole entry when it starts with "{".
transcript=
stop_with() {
  want=$1
  sid=$2
  shift 2
  list=
  for e in "$@"; do
    case ${e} in
      '{'*) item=${e} ;;
      *) item="{\"id\":\"a\",\"type\":\"subagent\",\"status\":\"${e}\"}" ;;
    esac
    list="${list:+${list},}${item}"
  done
  path=
  if [ -n "${transcript}" ]; then path="\"transcript_path\":\"${transcript}\","; fi
  stop_is "${want}" "{\"hook_event_name\":\"Stop\",\"session_id\":\"${sid}\",${path}\"stop_hook_active\":false,\"background_tasks\":[${list}]}"
}
failing='status: working\ncheck: false\n'

want "stop passes while a subagent runs"
if [ "${on}" -eq 1 ]; then
  reset "${failing}"
  echo 3 >"${dir}/refusals"
  good=1
  # Field order and whitespace vary.
  stop_is 0 '{ "background_tasks": [ { "status": "running", "type": "subagent", "id": "x" } ], "session_id": "s" }'
  expect grep -qx 3 "${dir}/refusals"
  stop_with 2 s "${shell}"
  # A brace inside a string is not the end of the entry.
  stop_with 0 s '{"id":"c","type":"subagent","description":"fix {x}","status":"running"}'
  # A string ending in a keyword after an escaped quote does not mispair quotes.
  stop_is 0 '{"last_assistant_message":"he said \"type","background_tasks":[{"type":"subagent","status":"running"}],"session_id":"s"}'
  expect -n "stop passes while a subagent runs" test "${good}" -eq 1
fi

want "stop refused only once every subagent ends"
if [ "${on}" -eq 1 ]; then
  reset "${failing}"
  good=1
  stop_with 0 s completed running
  stop_with 0 s completed pending
  stop_with 2 s completed failed killed
  expect -n "stop refused only once every subagent ends" test "${good}" -eq 1
fi

want "subagent from an ended session does not count"
if [ "${on}" -eq 1 ]; then
  reset "${failing}"
  good=1
  # The hook keeps nothing between stops.
  stop_with 0 s1 running
  stop_with 2 s2
  expect -n "subagent from an ended session does not count" test "${good}" -eq 1
fi

# Subagent transcripts, nested or not: <session>/subagents/agent-*.jsonl.
transcript="${tmp}/t/S.jsonl"
agents="${tmp}/t/S/subagents"
mkdir -p "${agents}"
# started ID: the line logged when background command ID starts.
started() {
  printf '{"type":"user","message":{"role":"user","content":[{"tool_use_id":"toolu_1","type":"tool_result","content":"Command running in background with ID: %s. Output is being written to: /private/tmp/x/S/tasks/%s.output. You will be notified when it completes"}]}}\n' "$1" "$1"
}
# entry STATUS: the recorded shell entry.
entry() {
  printf '{"id":"bm65ui4g5","type":"shell","status":"%s","description":"Sleep for 100 seconds in background","command":"sleep 100"}' "$1"
}
running=$(entry running)
started x7k2m9q1z >"${transcript}"
started bm65ui4g5 >"${agents}/agent-afaec8e9ec510e089.jsonl"

want "stop passes while a subagent command runs"
if [ "${on}" -eq 1 ]; then
  reset "${failing}"
  good=1
  stop_with 0 S "${running}"
  [ ! -e "${dir}/refusals" ] || good=0
  expect -n "stop passes while a subagent command runs" test "${good}" -eq 1
fi

# The parent's file sorts first.
rm "${agents}/agent-afaec8e9ec510e089.jsonl"
echo '{"type":"assistant"}' >"${agents}/agent-a0c1d2e3f4a5b6c7d.jsonl"
started bm65ui4g5 >"${agents}/agent-b8e9f0a1b2c3d4e5f.jsonl"
want "stop passes while a nested subagent command runs"
if [ "${on}" -eq 1 ]; then
  reset "${failing}"
  good=1
  stop_with 0 S "${running}"
  [ ! -e "${dir}/refusals" ] || good=0
  expect -n "stop passes while a nested subagent command runs" test "${good}" -eq 1
fi

started x7k2m9q1z >"${transcript}"
started bm65ui4g5 >>"${transcript}"
started p3n8v5r2w >"${agents}/agent-b8e9f0a1b2c3d4e5f.jsonl"
want "stop refused while only a main session command runs"
if [ "${on}" -eq 1 ]; then
  reset "${failing}"
  good=1
  stop_with 2 S "${running}"
  grep -qx 1 "${dir}/refusals" || good=0
  expect -n "stop refused while only a main session command runs" test "${good}" -eq 1
fi

started x7k2m9q1z >"${transcript}"
started bm65ui4g5 >"${agents}/agent-b8e9f0a1b2c3d4e5f.jsonl"
want "stop refused once a subagent command ends"
if [ "${on}" -eq 1 ]; then
  reset "${failing}"
  good=1
  stop_with 2 S
  for s in completed pending failed killed; do
    e=$(entry "${s}")
    stop_with 2 S "${e}"
  done
  grep -qx 5 "${dir}/refusals" || good=0
  expect -n "stop refused once a subagent command ends" test "${good}" -eq 1
fi
transcript=

# The main session's background check: its shell runs hook.sh check while a live process holds the check lock.
# checker STATUS COMMAND: such a shell entry.
checker() {
  printf '{"id":"bq7","type":"shell","status":"%s","description":"Run every check","command":"%s"}' "$1" "$2"
}
checking=$(checker running 'sh .claude/skills/build/hook.sh check all')
sh -c : &
dead=$!
wait "${dead}"

want "stop: passes uncounted while a background shell runs hook.sh check and the lock is held"
if [ "${on}" -eq 1 ]; then
  reset "${failing}"
  good=1
  ln -s "$$" "${dir}/lock"
  stop_with 0 S "${checking}"
  [ ! -e "${dir}/refusals" ] || good=0
  # Another running command, or a check no longer running, does not count.
  e=$(checker running 'sleep 100')
  stop_with 2 S "${e}"
  e=$(checker completed 'sh .claude/skills/build/hook.sh check all')
  stop_with 2 S "${e}"
  expect -n "stop: passes uncounted while a background shell runs hook.sh check and the lock is held" test "${good}" -eq 1
fi

want "stop: refuses a background shell that ran hook.sh check once the lock is free"
if [ "${on}" -eq 1 ]; then
  reset "${failing}"
  good=1
  stop_with 2 S "${checking}"
  ln -s "${dead}" "${dir}/lock"
  stop_with 2 S "${checking}"
  grep -qx 2 "${dir}/refusals" || good=0
  # A target that is no PID: kill -0 passes on 0 (own group) and -1 (every process).
  for p in 0 -1; do
    rm -f "${dir}/lock"
    ln -s -- "${p}" "${dir}/lock"
    stop_with 2 S "${checking}"
  done
  expect -n "stop: refuses a background shell that ran hook.sh check once the lock is free" test "${good}" -eq 1
fi

# SubagentStop: a subagent may not stop while a background command it started runs.
# The main session started bg35qmd2e; subagent own started bkrevwlo3, subagent other bp4t7x2nq.
subs="${tmp}/st/S/subagents"
mkdir -p "${subs}"
own=a4065bb979f3f92d1
other=a03014c374824af22
started bg35qmd2e >"${tmp}/st/S.jsonl"
started bkrevwlo3 >"${subs}/agent-${own}.jsonl"
started bp4t7x2nq >"${subs}/agent-${other}.jsonl"
# task ID STATUS COMMAND: a shell entry of background_tasks.
task() {
  printf '{"id":"%s","type":"shell","status":"%s","description":"Sleep in background","command":"%s"}' "$1" "$2" "$3"
}
mine=$(task bkrevwlo3 running 'sleep 75')
main_task=$(task bg35qmd2e running 'sleep 90')
theirs=$(task bp4t7x2nq running 'sleep 60')
# subagent_is WANT AGENT TASK...: good=0 unless the SubagentStop hook of subagent AGENT, with those tasks, exits WANT.
# Stdout in out, stderr in err.
subagent_is() {
  want=$1
  agent=$2
  shift 2
  list=
  for e in "$@"; do list="${list:+${list},}${e}"; done
  printf '{"session_id":"S","transcript_path":"%s","agent_id":"%s","agent_type":"general-purpose","hook_event_name":"SubagentStop","stop_hook_active":false,"agent_transcript_path":"%s","last_assistant_message":"STARTED","background_tasks":[%s],"session_crons":[]}' \
    "${tmp}/st/S.jsonl" "${agent}" "${subs}/agent-${agent}.jsonl" "${list}" >"${tmp}/in"
  code=0
  sh "${hook}" subagent <"${tmp}/in" >"${tmp}/out" 2>"${tmp}/err" || code=$?
  [ "${code}" -eq "${want}" ] || good=0
}
# edited_is WANT SED: as subagent_is, on the last input edited by SED.
edited_is() {
  sed "$2" "${tmp}/in" >"${tmp}/in2"
  code=0
  sh "${hook}" subagent <"${tmp}/in2" >/dev/null 2>&1 || code=$?
  [ "${code}" -eq "$1" ] || good=0
}

want "subagent stop refused while its own command runs"
if [ "${on}" -eq 1 ]; then
  reset "${failing}"
  good=1
  subagent_is 2 "${own}" "${main_task}" "${mine}"
  grep -qF 'sleep 75' "${tmp}/err" || good=0
  e=$(task bkrevwlo3 pending 'sleep 75')
  subagent_is 2 "${own}" "${e}"
  expect -n "subagent stop refused while its own command runs" test "${good}" -eq 1
fi

want "subagent stop passes with no build"
if [ "${on}" -eq 1 ]; then
  good=1
  reset
  subagent_is 0 "${own}" "${mine}"
  for s in blocked paused; do
    reset "status: ${s}\ncheck: false\n"
    subagent_is 0 "${own}" "${mine}"
  done
  reset "${failing}"
  subagent_is 2 "${own}" "${mine}"
  expect -n "subagent stop passes with no build" test "${good}" -eq 1
fi

want "subagent stop passes while only commands of others run"
if [ "${on}" -eq 1 ]; then
  reset "${failing}"
  good=1
  e=$(task bkrevwlo3 completed 'sleep 75')
  subagent_is 0 "${own}" "${main_task}" "${theirs}" "${e}"
  subagent_is 0 "${other}" "${main_task}" "${mine}"
  subagent_is 2 "${own}" "${main_task}" "${theirs}" "${mine}"
  edited_is 0 "s/agent-${own}\\.jsonl/agent-gone.jsonl/"
  edited_is 0 's/"background_tasks":\[[^]]*\],//'
  expect -n "subagent stop passes while only commands of others run" test "${good}" -eq 1
fi

want "subagent stop passes, uncounted, without a usable agent_id"
if [ "${on}" -eq 1 ]; then
  reset "${failing}"
  good=1
  subagent_is 2 "${own}" "${mine}"
  for k in '' '"agent_id":"..\/x",'; do edited_is 0 "s/\"agent_id\":\"${own}\",/${k}/"; done
  for f in "${dir}"/refusals*; do [ "${f}" = "${dir}/refusals.${own}" ] || good=0; done
  expect -n "subagent stop passes, uncounted, without a usable agent_id" test "${good}" -eq 1
fi

# Cap: own's 31st refusal in a row passes; a passed stop ends the row, other's refusals do not; then enforcement resumes.
want "subagent cap allows stop"
if [ "${on}" -eq 1 ]; then
  reset "${failing}"
  good=1
  for i in 1 2 3; do subagent_is 2 "${own}" "${mine}"; done
  subagent_is 0 "${own}"
  i=0
  while [ "${i}" -lt 29 ]; do
    subagent_is 2 "${own}" "${mine}"
    i=$((i + 1))
  done
  for i in 1 2 3 4 5; do subagent_is 2 "${other}" "${theirs}"; done
  subagent_is 2 "${own}" "${mine}"
  subagent_is 0 "${own}" "${mine}"
  subagent_is 2 "${own}" "${mine}"
  expect -n "subagent cap allows stop" test "${good}" -eq 1
fi

# Check mode.
want "check: records every result"
if [ "${on}" -eq 1 ]; then
  reset 'status: working\ncheck: true\ncheck: false\ncheck: test -f marker\n'
  : >"${proj}/marker"
  check "check: records every result" 1 'fail false'
  printf 'pass true\nfail false\npass test -f marker\n' >"${tmp}/want"
  grep -v '^tree ' "${results}" >"${tmp}/got"
  expect cmp -s "${tmp}/want" "${tmp}/got"
  expect test ! -e "${dir}/refusals"
fi

# A check's backslash is recorded as written.
want "check: records a backslash intact"
if [ "${on}" -eq 1 ]; then
  reset
  c="printf 'a\\n' | grep -qx a"
  printf '%s\n' 'status: working' "check: ${c}" >"${state}"
  good=1
  sh "${hook}" check >"${tmp}/out" 2>&1 || good=0
  grep -qxF "pass ${c}" "${tmp}/out" || good=0
  grep -qxF "pass ${c}" "${results}" || good=0
  reviewed
  code=0
  sh "${hook}" stop </dev/null >"${tmp}/out" 2>&1 || code=$?
  [ "${code}" -eq 2 ] && grep -q 'pr:' "${tmp}/out" || good=0
  expect -n "check: records a backslash intact" test "${good}" -eq 1
fi

# The main session learns which check failed, never its output.
want "check: hides a failing check's output"
if [ "${on}" -eq 1 ]; then
  reset 'status: working\ncheck: cat secret; false\n'
  echo leaked-output >"${proj}/secret"
  check "check: hides a failing check's output" 1 'fail cat secret; false'
  expect sh -c "! grep -q leaked-output \"\$1\" \"\$2\"" - "${tmp}/out" "${tmp}/err"
fi

want "check: commands get no stdin"
if [ "${on}" -eq 1 ]; then
  reset 'status: working\ncheck: read x\n'
  check "check: commands get no stdin" 1 'fail read x'
fi

want "check: no state fails"
if [ "${on}" -eq 1 ]; then
  reset
  check "check: no state fails" 1 'no build'
fi

# Checks on named tests of one suite run the suite once; each check is its own.
cat >"${tmp}/suite.sh" <<'END'
echo run >>"$(dirname "$0")/suite.count"
for t in p01 p02 p03 p04 p05 p06 p07 p08 p09; do echo "test $t ... ok"; done
for t in f01 f02 f03 f04; do echo "test $t ... FAILED"; done
exit 1
END
# add_check WANT COMMAND: a check and the result it must record.
add_check() {
  echo "check: $2" >>"${state}"
  echo "$1 $2" >>"${tmp}/want"
}
want "one suite run serves many checks" "results list every check"
if [ "${on}" -eq 1 ]; then
  reset
  rm -f "${tmp}/suite.count" "${tmp}/want"
  echo 'status: working' >"${state}"
  for t in p01 f01 p02 p03 f02 p04 p05 p06 f03 p07 p08 f04 p09; do
    case ${t} in
      p*) add_check pass "sh ${tmp}/suite.sh 2>&1 | grep -q '${t} ... ok'" ;;
      *) add_check fail "sh ${tmp}/suite.sh 2>&1 | grep -q '${t} ... ok'" ;;
    esac
  done
  add_check fail "false && sh ${tmp}/suite.sh | wc -l"
  add_check fail "false && sh ${tmp}/suite.sh | wc -c"
  code=0
  sh "${hook}" check >"${tmp}/out" 2>&1 || code=$?
  grep -v '^tree ' "${results}" >"${tmp}/got" || true
  good=1
  runs=$(wc -l <"${tmp}/suite.count")
  [ "${runs}" -eq 1 ] || good=0
  [ "${code}" -eq 1 ] || good=0
  expect -n "one suite run serves many checks" test "${good}" -eq 1
  expect -n "results list every check" cmp -s "${tmp}/want" "${tmp}/got"
fi

# Check fetches main from origin first; this case moves its own copy of origin.
want "check fetches main from origin"
if [ "${on}" -eq 1 ]; then
  reset 'status: working\ncheck: true\n'
  moved="${tmp}/moved.git"
  cp -R "${origin}" "${moved}"
  git -C "${proj}" remote set-url origin "${moved}"
  more=$(git -C "${moved}" -c user.name=t -c user.email=t@example.test commit-tree -m more -p main 'main^{tree}')
  git -C "${moved}" update-ref refs/heads/main "${more}"
  sh "${hook}" check >/dev/null 2>&1 || true
  fetched=$(git -C "${proj}" rev-parse origin/main 2>/dev/null) || fetched=
  expect -n "check fetches main from origin" test "${fetched}" = "${more}"
fi

want "check fails when the fetch fails"
if [ "${on}" -eq 1 ]; then
  reset 'status: working\ncheck: true\n'
  git -C "${proj}" remote set-url origin "${tmp}/missing.git"
  code=0
  sh "${hook}" check >"${tmp}/out" 2>&1 || code=$?
  good=1
  [ "${code}" -ne 0 ] || good=0
  grep -qi fetch "${tmp}/out" || good=0
  expect -n "check fails when the fetch fails" test "${good}" -eq 1
fi

# Input caching: a check ending "# inputs: PATHS" reruns only once those paths change; one without, once any file does.
k=${tmp}/k
mkdir "${k}"
# runs_are FILE N: good=0 unless FILE has N lines.
runs_are() {
  { n=$(wc -l <"$1"); } 2>/dev/null || n=0
  [ "${n}" -eq "$2" ] || good=0
}
want "check: unchanged declared inputs are not rerun and still listed"
if [ "${on}" -eq 1 ]; then
  c="echo >>${k}/in; test -f in.txt # inputs: in.txt"
  reset "status: working\ncheck: ${c}\n"
  echo a >"${proj}/in.txt"
  good=1
  sh "${hook}" check >/dev/null 2>&1 || good=0
  echo b >"${proj}/other.txt"
  sh "${hook}" check >/dev/null 2>&1 || good=0
  runs_are "${k}/in" 1
  grep -qxF "pass ${c}" "${results}" || good=0
  echo b >"${proj}/in.txt"
  sh "${hook}" check >/dev/null 2>&1 || good=0
  runs_are "${k}/in" 2
  echo "check: echo >>${k}/none # inputs: none.txt" >>"${state}"
  sh "${hook}" check >/dev/null 2>&1 || good=0
  sh "${hook}" check >/dev/null 2>&1 || good=0
  runs_are "${k}/none" 2
  # A group reruns whole when one of its checks is stale.
  echo 'echo x' >"${k}/s.sh"
  echo a >"${proj}/two.txt"
  printf 'check: sh %s/s.sh | cat >>%s/g%s # inputs: %s\n' "${k}" "${k}" 1 in.txt "${k}" "${k}" 2 two.txt >>"${state}"
  sh "${hook}" check >/dev/null 2>&1 || good=0
  sh "${hook}" check >/dev/null 2>&1 || good=0
  runs_are "${k}/g1" 1
  echo b >"${proj}/two.txt"
  sh "${hook}" check >/dev/null 2>&1 || good=0
  runs_are "${k}/g1" 2
  runs_are "${k}/g2" 2
  # A failed check stays a failure.
  f="test -f nope.txt # inputs: in.txt"
  echo "check: ${f}" >>"${state}"
  sh "${hook}" check >/dev/null 2>&1 && good=0
  sh "${hook}" check >/dev/null 2>&1 && good=0
  grep -qxF "fail ${f}" "${results}" || good=0
  expect -n "check: unchanged declared inputs are not rerun and still listed" test "${good}" -eq 1
fi

want "check: a check without declared inputs reruns on any change"
if [ "${on}" -eq 1 ]; then
  c="echo >>${k}/any"
  reset "status: working\ncheck: ${c}\n"
  good=1
  sh "${hook}" check >/dev/null 2>&1 || good=0
  sh "${hook}" check >/dev/null 2>&1 || good=0
  runs_are "${k}/any" 1
  echo b >"${proj}/other.txt"
  sh "${hook}" check >/dev/null 2>&1 || good=0
  runs_are "${k}/any" 2
  grep -qxF "pass ${c}" "${results}" || good=0
  expect -n "check: a check without declared inputs reruns on any change" test "${good}" -eq 1
fi

# Overlapping checks. block.sh logs its PID to b/runs, then waits for b/go.N, N its run number.
cat >"${tmp}/block.sh" <<'END'
b=$(dirname "$0")/b
echo "$$" >>"$b/runs"
n=$(($(wc -l <"$b/runs")))
w=0
while [ ! -e "$b/go.$n" ] && [ "$w" -lt 100 ]; do
  sleep 0.1
  w=$((w + 1))
done
END
# await COMMAND...: once COMMAND is true, polling for at most 10 seconds; else good=0.
await() {
  w=0
  until "$@"; do
    if [ "${w}" -ge 100 ]; then
      good=0
      return
    fi
    sleep 0.1
    w=$((w + 1))
  done
}
# fresh: a blocking build with no runs yet.
fresh() {
  reset "status: working\ncheck: true\ncheck: sh ${tmp}/block.sh\n"
  rm -rf "${tmp}/b"
  mkdir "${tmp}/b"
  : >"${tmp}/b/runs"
}
# bg NAME [MODE DIR]: MODE (default check) from DIR in the background; output in b/NAME.out, exit code in b/NAME.code once it ends.
bg() {
  (
    c=0
    CLAUDE_PROJECT_DIR=${3:-${proj}} sh "${hook}" "${2:-check}" >"${tmp}/b/$1.out" 2>&1 || c=$?
    echo "${c}" >"${tmp}/b/$1.code"
  ) &
}

want "overlapping check refuses" "overlapped check ends whole"
if [ "${on}" -eq 1 ]; then
  fresh
  good=1
  bg a
  a=$!
  await test -s "${tmp}/b/runs"
  bg b
  b=$!
  await sh -c "test -e \"\$1/b.code\" || [ \"\$(wc -l <\"\$1/runs\")\" -ge 2 ]" _ "${tmp}/b"
  sh "${hook}" check >/dev/null 2>&1 && good=0
  : >"${tmp}/b/go.1"
  wait "${a}"
  : >"${tmp}/b/go.2"
  wait "${b}"
  bcode=$(cat "${tmp}/b/b.code") || true
  [ "${bcode}" -ne 0 ] || good=0
  grep -qi 'progress' "${tmp}/b/b.out" || good=0
  runs=$(wc -l <"${tmp}/b/runs") || true
  [ "${runs}" -eq 1 ] || good=0
  expect -n "overlapping check refuses" test "${good}" -eq 1
  printf 'pass true\npass sh %s/block.sh\n' "${tmp}" >"${tmp}/want"
  good=1
  acode=$(cat "${tmp}/b/a.code") || true
  [ "${acode}" -eq 0 ] || good=0
  cmp -s "${tmp}/want" "${tmp}/b/a.out" || good=0
  grep -v '^tree ' "${results}" | cmp -s "${tmp}/want" - || good=0
  trees=$(grep -c '^tree [0-9a-f]' "${results}") || true
  [ "${trees}" -eq 1 ] || good=0
  expect -n "overlapped check ends whole" test "${good}" -eq 1
fi

want "check after killed run goes ahead"
if [ "${on}" -eq 1 ]; then
  fresh
  good=1
  sh "${hook}" check >/dev/null 2>&1 &
  k=$!
  await test -s "${tmp}/b/runs"
  read -r self <"${tmp}/b/runs" || true
  kill -9 "${k}" "${self}" 2>/dev/null || true
  wait "${k}" 2>/dev/null || true
  : >"${tmp}/b/go.2"
  code=0
  sh "${hook}" check >/dev/null 2>&1 || code=$?
  [ "${code}" -eq 0 ] || good=0
  expect -n "check after killed run goes ahead" test "${good}" -eq 1
fi

# The cap counts refusals since the checks last ran.
want "check: resets the refusal count"
if [ "${on}" -eq 1 ]; then
  reset 'status: working\ncheck: false\n'
  echo 29 >"${dir}/refusals"
  check "check: resets the refusal count" 1 'fail false'
  expect test ! -e "${dir}/refusals"
fi

# Check finds the repository root from a subdirectory by itself.
want
if [ "${on}" -eq 1 ]; then
  reset 'status: working\ncheck: test -f marker\n'
  : >"${proj}/marker"
  mkdir "${proj}/sub"
  code=0
  (cd "${proj}/sub" && unset CLAUDE_PROJECT_DIR && sh "${hook}" check >"${tmp}/out" 2>"${tmp}/err") || code=$?
  expect test "${code}" -eq 0
  expect grep -qx 'pass test -f marker' "${tmp}/out"
fi

# A file created since the last check is in git ls-files for the checks of the next one.
want "check: git ls-files lists a new file that git does not ignore"
if [ "${on}" -eq 1 ]; then
  reset "status: working\ncheck: git ls-files >${tmp}/listed\n"
  echo n >"${proj}/new.txt"
  good=1
  sh "${hook}" check </dev/null >/dev/null 2>&1 || good=0
  grep -qx new.txt "${tmp}/listed" || good=0
  expect -n "check: git ls-files lists a new file that git does not ignore" test "${good}" -eq 1
fi

# An ignored file stays untracked, and what is staged stays as it was, beside a new file, an unstaged change and an unstaged deletion.
want "check: leaves ignored files untracked and git diff --cached unchanged"
if [ "${on}" -eq 1 ]; then
  reset 'status: working\ncheck: true\n'
  echo ignored.txt >>"${proj}/.gitignore"
  echo a >"${proj}/t.txt"
  echo g >"${proj}/gone.txt"
  git -C "${proj}" add -A
  git -C "${proj}" -c user.name=t -c user.email=t@t commit -qm base
  echo i >"${proj}/ignored.txt"
  echo n >"${proj}/new.txt"
  echo b >"${proj}/t.txt"
  git -C "${proj}" add t.txt
  echo c >"${proj}/t.txt"
  rm "${proj}/gone.txt"
  git -C "${proj}" diff --cached >"${tmp}/before"
  good=1
  sh "${hook}" check </dev/null >/dev/null 2>&1 || good=0
  git -C "${proj}" diff --cached >"${tmp}/after"
  cmp -s "${tmp}/before" "${tmp}/after" || good=0
  ! git -C "${proj}" ls-files --error-unmatch ignored.txt >/dev/null 2>&1 || good=0
  expect -n "check: leaves ignored files untracked and git diff --cached unchanged" test "${good}" -eq 1
fi

# mods_base: commit a failing type-check stub and make it origin/main, on an origin of its own that check can fetch.
mods_base() {
  mkdir -p "${proj}/.claude/mods"
  echo 'exit 1' >"${proj}/.claude/mods/typecheck.sh"
  git -C "${proj}" add -A
  git -C "${proj}" -c user.name=t -c user.email=t@t commit -qm base
  rm -rf "${tmp}/mods.git"
  git init -q --bare -b main "${tmp}/mods.git"
  git -C "${proj}" push -q "${tmp}/mods.git" HEAD:main
  git -C "${proj}" remote set-url origin "${tmp}/mods.git"
  git -C "${proj}" fetch -q origin main
}

# Check: a build that changes .claude/mods fails while the type-check fails.
want "check: failing type-check fails a mods change" "stop refuses while the type-check fails"
if [ "${on}" -eq 1 ]; then
  reset 'status: working\ncheck: true\npr: https://example.test/1\ncomment: https://example.test/1#c\n'
  mods_base
  echo 'x' >"${proj}/.claude/mods/new.ts"
  check "check: failing type-check fails a mods change" 1 ''
  run "stop refuses while the type-check fails" 2 'not passing: sh .claude/mods/typecheck.sh'
fi

want "check: failing type-check fails with its own check line"
if [ "${on}" -eq 1 ]; then
  reset 'status: working\ncheck: true\ncheck: sh .claude/mods/typecheck.sh\n'
  mods_base
  echo 'x' >"${proj}/.claude/mods/new.ts"
  check "check: failing type-check fails with its own check line" 1 ''
fi

want "check: type-check skipped when mods are unchanged"
if [ "${on}" -eq 1 ]; then
  reset 'status: working\ncheck: true\n'
  mods_base
  echo 'x' >"${proj}/other"
  check "check: type-check skipped when mods are unchanged" 0 'pass true'
fi

# The hooks themselves never run a command from the state file.
want "stop does not run checks" "tool does not run checks"
if [ "${on}" -eq 1 ]; then
  reset 'status: working\ncheck: touch pwned\npr: https://example.test/1\n'
  run "stop does not run checks" 2 'hook.sh check'
  mode=tool
  run "tool does not run checks" 0 ''
  mode=stop
  expect test ! -e "${proj}/pwned"
fi

# Cap: the 31st refusal in a row lets one stop through, then enforcement resumes.
set --
i=0
while [ "${i}" -lt 30 ]; do
  set -- "$@" "refusal ${i}"
  i=$((i + 1))
done
want "$@" "cap allows stop" "refuses again after the cap"
if [ "${on}" -eq 1 ]; then
  reset 'status: working\ncheck: false\n'
  i=0
  while [ "${i}" -lt 30 ]; do
    run "refusal ${i}" 2 'hook.sh check'
    i=$((i + 1))
  done
  run "cap allows stop" 0 'gave up'
  expect grep -q '^status: working$' "${state}"
  run "refuses again after the cap" 2 'hook.sh check'
fi

# 72-hour limit. A clock of 0 is always over it; a far-future one never is.
want "stop allowed after limit"
if [ "${on}" -eq 1 ]; then
  reset 'status: working\ncheck: false\n'
  echo 0 >"${clock}"
  run "stop allowed after limit" 0 'without the user'
  expect test -f "${state}"
  expect test ! -e "${clock}"
fi

mode=tool
want "tool: no state allows"
if [ "${on}" -eq 1 ]; then
  reset
  run "tool: no state allows" 0 ''
fi

want "tool: refused after limit"
if [ "${on}" -eq 1 ]; then
  reset 'status: working\ncheck: false\n'
  echo 0 >"${clock}"
  run "tool: refused after limit" 2 'ask'
fi

want "tool: allowed within limit"
if [ "${on}" -eq 1 ]; then
  reset 'status: working\ncheck: false\n'
  echo 9999999999 >"${clock}"
  run "tool: allowed within limit" 0 ''
fi

want "tool: blocked allows"
if [ "${on}" -eq 1 ]; then
  reset 'status: blocked\ncheck: false\n'
  echo 0 >"${clock}"
  run "tool: blocked allows" 0 ''
fi

# The clock is the hook's own file: a tool call never writes the state file.
want "tool: stamps the clock"
if [ "${on}" -eq 1 ]; then
  reset 'status: working\ncheck: sh tests/run.sh'
  cp "${state}" "${tmp}/before"
  run "tool: stamps the clock" 0 ''
  expect grep -qx '[0-9][0-9]*' "${clock}"
  expect cmp -s "${tmp}/before" "${state}"
fi

# A clock two racing hooks or anything else left unreadable is restarted.
want "tool: bad clock restarts"
if [ "${on}" -eq 1 ]; then
  reset 'status: working\ncheck: false\n'
  printf '1\n2\n' >"${clock}"
  run "tool: bad clock restarts" 0 ''
  expect grep -qx '[0-9][0-9]*' "${clock}"
  stamps=$(wc -l <"${clock}") || true
  expect test "${stamps}" -eq 1
fi
mode=stop

# The user's prompt restarts the clock and ends a pause; a task notification, also a UserPromptSubmit, does neither.
# prompt TEXT: the UserPromptSubmit hook with that prompt; good=0 unless it exits 0.
prompt() {
  code=0
  printf '{"session_id":"s","hook_event_name":"UserPromptSubmit","prompt":"%s"}' "$1" >"${tmp}/in"
  sh "${hook}" prompt <"${tmp}/in" >/dev/null 2>&1 || code=$?
  [ "${code}" -eq 0 ] || good=0
}
# tool_is WANT: good=0 unless a tool call exits WANT.
tool_is() {
  code=0
  sh "${hook}" tool </dev/null >/dev/null 2>&1 || code=$?
  [ "${code}" -eq "$1" ] || good=0
}
want "prompt resets the clock"
if [ "${on}" -eq 1 ]; then
  reset 'status: working\ncheck: false\n'
  before=$(($(date +%s) - 3600))
  echo "${before}" >"${clock}"
  good=1
  prompt 'go on'
  c=$(cat "${clock}" 2>/dev/null) || c=0
  case ${c} in '' | *[!0-9]*) c=0 ;; *) ;; esac
  [ "${c}" -ge $((before + 3600)) ] || good=0
  expect -n "prompt resets the clock" test "${good}" -eq 1
fi

want "task notification does not reset the clock"
if [ "${on}" -eq 1 ]; then
  reset 'status: working\ncheck: false\n'
  echo 0 >"${clock}"
  good=1
  prompt '<task-notification><task-id>b1</task-id><status>completed</status></task-notification>'
  tool_is 2
  expect -n "task notification does not reset the clock" test "${good}" -eq 1
fi

want "stop after 72 hours writes paused and passes"
if [ "${on}" -eq 1 ]; then
  reset 'status: working\ncheck: false\n'
  echo 0 >"${clock}"
  good=1
  stop_says 0 ''
  grep -qx 'status: paused' "${state}" || good=0
  ! grep -qx 'status: working' "${state}" || good=0
  expect -n "stop after 72 hours writes paused and passes" test "${good}" -eq 1
fi

want "tool refused while paused"
if [ "${on}" -eq 1 ]; then
  reset 'status: paused\ncheck: false\n'
  echo 9999999999 >"${clock}"
  good=1
  tool_is 2
  expect -n "tool refused while paused" test "${good}" -eq 1
fi

want "paused hooks leave the clock stopped"
if [ "${on}" -eq 1 ]; then
  reset 'status: paused\ncheck: false\n'
  good=1
  tool_is 2
  stop_says 0 ''
  [ ! -e "${clock}" ] || good=0
  expect -n "paused hooks leave the clock stopped" test "${good}" -eq 1
fi

want "prompt ends the pause"
if [ "${on}" -eq 1 ]; then
  reset 'status: paused\ncheck: false\n'
  echo 0 >"${clock}"
  good=1
  prompt 'carry on'
  grep -qx 'status: working' "${state}" || good=0
  tool_is 0
  expect -n "prompt ends the pause" test "${good}" -eq 1
fi

# Next: the lowest build-ready issue blocked by no open issue.
# Candidates are "NUMBER BUILDING" lines in any order.
# blocked N 'NUMBER STATE'...: issue N's blockers.
blocked() {
  n=$1
  shift
  printf '%s\n' "$@" >"${tmp}/gh.blocked.${n}"
}
mode=next
want 'next: lowest eligible' 'next: only my issues' 'next: claims it' 'next: claim clears heads behind main' \
  'next: claim clears the review record'
if [ "${on}" -eq 1 ]; then
  reset
  gh_says '10 false\n2 true\n7 false\n3 false\n5 false\n' 0 ''
  blocked 3 '20 closed' '21 open'
  echo a >"${dir}/behind"
  echo a >"${dir}/unneeded"
  echo a >"${dir}/reviewed"
  run 'next: lowest eligible' 0 '^5$'
  expect -n 'next: only my issues' grep -q '^issue list .*--author @me' "${tmp}/gh.log"
  expect -n 'next: claims it' grep -qx 'issue edit 5 --add-label building' "${tmp}/gh.log"
  expect -n 'next: claim clears heads behind main' test ! -e "${dir}/behind"
  expect test ! -e "${dir}/unneeded"
  expect -n 'next: claim clears the review record' test ! -e "${dir}/reviewed"
fi

want 'next: closed blockers'
if [ "${on}" -eq 1 ]; then
  reset
  gh_says '8 false\n4 false\n' 0 ''
  blocked 4 '20 closed' '21 closed'
  run 'next: closed blockers' 0 '^4$'
fi

want 'next: none' 'next: none claims nothing'
if [ "${on}" -eq 1 ]; then
  reset
  gh_says '2 false\n6 true\n' 0 ''
  blocked 2 '20 closed' '21 open'
  run 'next: none' 1 '.'
  expect -n 'next: none claims nothing' sh -c "! grep -q '^issue edit' \"\$1\"" _ "${tmp}/gh.log"
fi

mode=ready
want 'ready: picks' 'ready: claims nothing'
if [ "${on}" -eq 1 ]; then
  reset
  gh_says '9 false
' 0 ''
  run 'ready: picks' 0 '^9$'
  expect -n 'ready: claims nothing' sh -c "! grep -q '^issue edit' \"\$1\"" _ "${tmp}/gh.log"
fi
mode=stop

# nexts ISSUE...: those issues eligible; next runs a from proj and b from a second worktree, together.
nexts() {
  reset
  printf '%s false\n' "$@" >"${tmp}/gh.issues"
  git -C "${proj}" -c user.name=t -c user.email=t@t commit -q --allow-empty -m base
  rm -rf "${tmp}/wt" "${tmp}/b"
  mkdir "${tmp}/b"
  git -C "${proj}" worktree add -q -b wt "${tmp}/wt"
  bg a next "${proj}"
  a=$!
  bg b next "${tmp}/wt"
  b=$!
  wait "${a}" "${b}"
}
want "next: concurrent runs pick different issues"
if [ "${on}" -eq 1 ]; then
  nexts 3 5
  good=1
  acode=$(cat "${tmp}/b/a.code") || true
  bcode=$(cat "${tmp}/b/b.code") || true
  [ "${acode} ${bcode}" = '0 0' ] || good=0
  outs=$(cat "${tmp}/b/a.out" "${tmp}/b/b.out" | sort | tr '\n' ' ')
  [ "${outs}" = '3 5 ' ] || good=0
  expect -n "next: concurrent runs pick different issues" test "${good}" -eq 1
fi

want "next: second run finds none eligible"
if [ "${on}" -eq 1 ]; then
  nexts 3
  good=1
  codes=$(sort "${tmp}/b/a.code" "${tmp}/b/b.code" | tr '\n' ' ')
  [ "${codes}" = '0 1 ' ] || good=0
  threes=$(cat "${tmp}/b/a.out" "${tmp}/b/b.out" | grep -cx 3) || true
  [ "${threes}" -eq 1 ] || good=0
  refusals=$(cat "${tmp}/b/a.out" "${tmp}/b/b.out" | grep -c '^build: ') || true
  [ "${refusals}" -eq 1 ] || good=0
  expect -n "next: second run finds none eligible" test "${good}" -eq 1
fi

# Start N: refuse an issue blocked by an open issue (exit 1), refuse
# one labelled building by another build (exit 3).
# The label query prints true or false.
snapshot() {
  git -C "${proj}" for-each-ref refs/heads
  git -C "${proj}" symbolic-ref HEAD
  ls -A "${dir}"
  cat "${dir}"/* 2>/dev/null || true
}
# start_is NAME WANT N [TEST...]: start N exits WANT, changes no build file but, exiting 0, adds unchecked,
# branch or HEAD, makes only gh reads, and each TEST (shell code) holds.
start_is() {
  name=$1
  want=$2
  snapshot >"${tmp}/before"
  code=0
  sh "${hook}" start "$3" </dev/null >"${tmp}/out" 2>"${tmp}/err" || code=$?
  shift 3
  good=1
  [ "${code}" -eq "${want}" ] || good=0
  if [ "${want}" -eq 0 ]; then rm "${dir}/unchecked" || good=0; fi
  snapshot >"${tmp}/after"
  cmp -s "${tmp}/before" "${tmp}/after" || good=0
  if grep -Eqv '^((api|issue view) |$)' "${tmp}/gh.log" 2>/dev/null ||
    grep -Eq -- ' (-X|--method|-f|-F|--field|--raw-field|--input)( |=|$)' "${tmp}/gh.log" 2>/dev/null; then
    good=0
  fi
  for t in "$@"; do eval "${t}" || good=0; done
  expect -n "${name}" test "${good}" -eq 1
}

want "start: open blocker names it and stops"
if [ "${on}" -eq 1 ]; then
  reset
  gh_says 'false\n' 0 ''
  blocked 40 '11 closed' '12 open' '13 open'
  start_is "start: open blocker names it and stops" 1 40 \
    "grep -qw 12 \"\${tmp}/err\"" "grep -qw 13 \"\${tmp}/err\"" "! grep -qw 11 \"\${tmp}/err\""
fi

# Another build's issue 77 is not issue 7.
want "start: building elsewhere refuses"
if [ "${on}" -eq 1 ]; then
  reset 'status: working\nissue: 77 t\n'
  gh_says 'true\n' 0 ''
  start_is "start: building elsewhere refuses" 3 7
fi

want "start: building here builds"
if [ "${on}" -eq 1 ]; then
  reset 'status: working\nissue: 7 t\n'
  gh_says 'true\n' 0 ''
  start_is "start: building here builds" 0 7
fi

want "start: blocked and building refuses"
if [ "${on}" -eq 1 ]; then
  reset 'status: working\nissue: 9 t\n'
  gh_says 'true\n' 0 ''
  blocked 40 '12 open'
  start_is "start: blocked and building refuses" 1 40
fi

want "start: closed blockers builds" 'start clears the review record'
if [ "${on}" -eq 1 ]; then
  reset
  gh_says 'false\n' 0 ''
  blocked 40 '11 closed' '12 closed'
  # The build files, once start has cleared these two and added unchecked, are as before them.
  {
    ls -A "${dir}"
    cat "${dir}"/* 2>/dev/null || true
  } >"${tmp}/before"
  echo a >"${dir}/unneeded"
  echo a >"${dir}/reviewed"
  code=0
  sh "${hook}" start 40 </dev/null >/dev/null 2>&1 || code=$?
  rm "${dir}/unchecked" || code=1
  {
    ls -A "${dir}"
    cat "${dir}"/* 2>/dev/null || true
  } >"${tmp}/after"
  expect -n "start: closed blockers builds" sh -c '[ "$1" -eq 0 ] && grep -q issues/40/dependencies/blocked_by "$2" &&
  ! grep -Eqv "^((api|issue view) |$)" "$2" && ! grep -Eq -- " (-X|--method|-f|-F|--field|--raw-field|--input)( |=|$)" "$2" &&
  cmp -s "$3" "$4"' _ "${code}" "${tmp}/gh.log" "${tmp}/before" "${tmp}/after"
  expect test ! -e "${dir}/unneeded"
  expect -n 'start clears the review record' test ! -e "${dir}/reviewed"
fi

# Start and next, where they exit 0, run ci/setup.sh with no argument; its output and failure change neither stdout
# nor exit code. setup_is CODE: a ci/setup.sh in proj that logs its arguments, and "locked" while next's lock is held,
# to setup.log, takes that lock as another worktree would, prints on stdout, names area area-x on stderr and exits CODE.
setup_is() {
  mkdir -p "${proj}/ci"
  printf '%s\n' "printf '%s\\n' \"\$# \$*\" >>'${tmp}/setup.log'" \
    "if [ -L .git/build-next ]; then echo locked >>'${tmp}/setup.log'; fi" 'ln -s 1 .git/build-next' 'echo set up' \
    'echo area area-x failed >&2' "exit $1" >"${proj}/ci/setup.sh"
  rm -f "${tmp}/setup.log"
}
# start_next CODE: start 40 then next, each with setup_is CODE; good=0 unless each exits 0, start prints nothing and
# next only 5 on stdout, each ran setup once with no argument, and next left setup's lock.
start_next() {
  for m in start next; do
    reset
    gh_says '5 false\n' 0 ''
    if [ "${m}" = start ]; then gh_says 'false\n' 0 ''; fi
    setup_is "$1"
    code=0
    if [ "${m}" = start ]; then
      sh "${hook}" start 40 </dev/null >"${tmp}/out" 2>/dev/null || code=$?
      [ ! -s "${tmp}/out" ] || good=0
    else
      sh "${hook}" next </dev/null >"${tmp}/out" 2>/dev/null || code=$?
      printf '5\n' | cmp -s - "${tmp}/out" || good=0
      [ -L "${proj}/.git/build-next" ] || good=0
    fi
    [ "${code}" -eq 0 ] || good=0
    printf '0 \n' | cmp -s - "${tmp}/setup.log" || good=0
  done
}
want "start, next: run ci/setup.sh for every area and still exit 0"
if [ "${on}" -eq 1 ]; then
  good=1
  start_next 0
  start_next 3
  expect -n "start, next: run ci/setup.sh for every area and still exit 0" test "${good}" -eq 1
fi

# begin: reset for start 40 (n=40) or next (n=5, the one eligible issue), as m says.
begin() {
  reset
  if [ "${m}" = start ]; then
    n=40
    gh_says 'false\n' 0 ''
  else
    n=5
    gh_says '5 false\n' 0 ''
  fi
}
# call: start 40 or next, as m says; exit code in code, stdout in out, stderr in err.
call() {
  code=0
  if [ "${m}" = start ]; then set -- start 40; else set -- next; fi
  sh "${hook}" "$@" </dev/null >"${tmp}/out" 2>"${tmp}/err" || code=$?
}
# passed: good=0 unless the call exited 0 and printed nothing (start) or 5 alone (next) on stdout.
passed() {
  [ "${code}" -eq 0 ] || good=0
  if [ "${m}" = start ]; then
    [ ! -s "${tmp}/out" ] || good=0
  else
    printf '5\n' | cmp -s - "${tmp}/out" || good=0
  fi
}
pg() { git -C "${proj}" -c user.name=t -c user.email=t@t "$@"; }
mg() { git -C "${tmp}/m" -c user.name=t -c user.email=t@t "$@"; }
# moved [SKILL]: proj's origin is moved.git, fetched at its commit c1; then its main moves on four commits to c5,
# which holds README and, if given, that text as .claude/skills/build/SKILL.md.
moved() {
  rm -rf "${tmp}/m" "${tmp}/moved.git"
  git init -q -b main "${tmp}/m"
  git init -q --bare -b main "${tmp}/moved.git"
  mg commit -q --allow-empty -m 1
  c1=$(mg rev-parse HEAD)
  mg push -q "${tmp}/moved.git" HEAD:main
  git -C "${proj}" remote set-url origin "${tmp}/moved.git"
  git -C "${proj}" fetch -q origin main
  for i in 2 3 4; do mg commit -q --allow-empty -m "${i}"; done
  echo main >"${tmp}/m/README"
  if [ $# -gt 0 ]; then
    mkdir -p "${tmp}/m/.claude/skills/build"
    echo "$1" >"${tmp}/m/.claude/skills/build/SKILL.md"
  fi
  mg add -A
  mg commit -q -m 5
  c5=$(mg rev-parse HEAD)
  mg push -q "${tmp}/moved.git" HEAD:main
}
# look: what start and next leave as it was when they refuse or resume.
look() {
  git -C "${proj}" for-each-ref refs/heads
  git -C "${proj}" symbolic-ref -q HEAD || true
  git -C "${proj}" rev-parse -q --verify HEAD || true
  ls -A "${dir}" || true
  cat "${dir}"/* 2>/dev/null || true
  git -C "${proj}" status --porcelain --ignored
  git -C "${proj}" diff
}

# Main green, green with no .claude/build yet, then failed: stderr is empty, then main's CI alone.
want "start, next: print none of a passing ci/setup.sh's output"
if [ "${on}" -eq 1 ]; then
  good=1
  for m in start next; do
    for conclusion in success fresh failure; do
      begin
      setup_is 0
      if [ "${conclusion}" = fresh ]; then
        rm -rf "${dir}"
        conclusion=success
      fi
      echo "${conclusion} 9 ${first} https://example.test/runs/9" >"${tmp}/gh.main"
      call
      passed
      printf '0 \n' | cmp -s - "${tmp}/setup.log" || good=0
      if grep -Eq 'set up|area-x' "${tmp}/err"; then good=0; fi
      if [ "${conclusion}" = success ]; then
        [ ! -s "${tmp}/err" ] || good=0
      else
        grep -qF https://example.test/runs/9 "${tmp}/err" || good=0
      fi
    done
  done
  expect -n "start, next: print none of a passing ci/setup.sh's output" test "${good}" -eq 1
fi

# A ci/setup.sh that prints line 1 to line 30, odd ones on stdout and even ones on stderr, then names area-x as
# ci/setup.sh does and exits 3: stderr holds area-x and line 30 but none of line 1 to line 11, in at most 22 lines,
# and a word that is the absolute path of a file holding all 31 lines.
want "start, next: a failing ci/setup.sh prints its area, last 20 lines and log path and changes no exit"
if [ "${on}" -eq 1 ]; then
  good=1
  for m in start next; do
    begin
    mkdir -p "${proj}/ci"
    cat >"${proj}/ci/setup.sh" <<'END'
i=1
while [ "${i}" -le 30 ]; do
  if [ $((i % 2)) -eq 1 ]; then echo "line ${i}"; else echo "line ${i}" >&2; fi
  i=$((i + 1))
done
echo 'setup failed: area-x' >&2
exit 3
END
    echo "success 9 ${first} https://example.test/runs/9" >"${tmp}/gh.main"
    call
    passed
    grep -q area-x "${tmp}/err" || good=0
    grep -qw 'line 30' "${tmp}/err" || good=0
    k=$(wc -l <"${tmp}/err") || true
    [ "${k}" -le 22 ] || good=0
    i=1
    while [ "${i}" -le 11 ]; do
      if grep -qw "line ${i}" "${tmp}/err"; then good=0; fi
      i=$((i + 1))
    done
    tr ' ' '\n' <"${tmp}/err" | sed -n "s/^[\"'(]*//; s/[\"'.,:;)]*\$//; /^\\//p" >"${tmp}/paths"
    logged=0
    while IFS= read -r p; do
      if [ -f "${p}" ] && grep -qx 'setup failed: area-x' "${p}"; then
        k=$(grep -c '^line [0-9]*$' "${p}") || true
        [ "${k}" -ne 30 ] || logged=1
      fi
    done <"${tmp}/paths"
    [ "${logged}" -eq 1 ] || good=0
  done
  expect -n "start, next: a failing ci/setup.sh prints its area, last 20 lines and log path and changes no exit" \
    test "${good}" -eq 1
fi

# Main's latest run failed thirteen jobs at c1, four commits behind origin's main, which proj has not fetched: stderr
# holds the conclusion, URL, ten of the jobs, the three more and the four commits, in at most 12 lines.
want "start, next: main's failed CI in at most 12 lines"
if [ "${on}" -eq 1 ]; then
  good=1
  for m in start next; do
    begin
    moved
    echo "failure 77 ${c1} https://example.test/runs/77" >"${tmp}/gh.main"
    printf 'Check %s\n' alpha bravo charlie delta echo foxtrot golf hotel india juliett kilo lima mike >"${tmp}/gh.jobs"
    call
    passed
    k=$(wc -l <"${tmp}/err") || true
    [ "${k}" -le 12 ] || good=0
    grep -qw failure "${tmp}/err" || good=0
    grep -qF https://example.test/runs/77 "${tmp}/err" || good=0
    grep -qF actions/runs/77/jobs "${tmp}/gh.log" || good=0
    grep -qw 3 "${tmp}/err" || good=0
    grep -qw 4 "${tmp}/err" || good=0
    k=0
    while IFS= read -r j; do
      if grep -qwF "${j}" "${tmp}/err"; then k=$((k + 1)); fi
    done <"${tmp}/gh.jobs"
    [ "${k}" -eq 10 ] || good=0
  done
  expect -n "start, next: main's failed CI in at most 12 lines" test "${good}" -eq 1
fi

# Origin's main moved; a title whose branch is cut mid-word (start) or just after a word (next); an untracked and an
# ignored file.
want "start, next: switch to a new branch at the fetched origin/main"
if [ "${on}" -eq 1 ]; then
  good=1
  for m in start next; do
    begin
    moved
    if [ "${m}" = start ]; then
      echo "[Fix] the PDF/A-3 writer's \"XMP\" packet -- keep its metadata stream & dates!" >"${tmp}/gh.title"
      want=40-fix-the-pdf-a-3-writer-s-xmp-packet-keep-its-metadata-str
    else
      echo 'Keep the outline when a document is split into several (as before)' >"${tmp}/gh.title"
      want=5-keep-the-outline-when-a-document-is-split-into-several-as
    fi
    echo u >"${proj}/untracked"
    mkdir -p "${proj}/scratch" "${proj}/.git/info"
    echo i >"${proj}/scratch/ignored"
    echo scratch/ >>"${proj}/.git/info/exclude"
    call
    passed
    h=$(git -C "${proj}" symbolic-ref -q --short HEAD) || true
    [ "${h}" = "${want}" ] || good=0
    h=$(git -C "${proj}" rev-parse -q --verify HEAD) || true
    [ "${h}" = "${c5}" ] || good=0
    h=$(git -C "${proj}" for-each-ref --format='%(upstream)' "refs/heads/${want}") || true
    [ -z "${h}" ] || good=0
    grep -sqx main "${proj}/README" || good=0
    grep -sqx u "${proj}/untracked" || good=0
    grep -sqx i "${proj}/scratch/ignored" || good=0
    git -C "${proj}" status --porcelain --ignored >"${tmp}/status" || true
    grep -qxF '?? untracked' "${tmp}/status" || good=0
    grep -qxF '!! scratch/' "${tmp}/status" || good=0
  done
  expect -n "start, next: switch to a new branch at the fetched origin/main" test "${good}" -eq 1
fi

# on_main: origin's main moved; proj's main holds t.txt and, as origin's main does, README.
on_main() {
  moved
  echo a >"${proj}/t.txt"
  echo main >"${proj}/README"
  pg add t.txt README
  pg commit -qm t
}
# refused WORD: good=0 unless the call exited non-zero naming WORD on stderr, labelled nothing, left next's lock free
# and look as in before.
refused() {
  [ "${code}" -ne 0 ] || good=0
  grep -qF -- "$1" "${tmp}/err" || good=0
  if grep -qs -- --add-label "${tmp}/gh.log"; then good=0; fi
  [ ! -L "${proj}/.git/build-next" ] || good=0
  look >"${tmp}/after"
  cmp -s "${tmp}/before" "${tmp}/after" || good=0
}
# A tracked change (git switch would carry over README's, unstaged or staged), a local or an origin branch of the issue
# refuses; N1- and x/N- branches do not.
want "start, next: tracked changes or an issue's branch refuse and change nothing"
if [ "${on}" -eq 1 ]; then
  good=1
  for m in start next; do
    begin
    on_main
    echo b >"${proj}/t.txt"
    look >"${tmp}/before"
    call
    refused t.txt
    for staged in no yes; do
      begin
      on_main
      echo b >"${proj}/README"
      if [ "${staged}" = yes ]; then pg add README; fi
      look >"${tmp}/before"
      call
      refused README
    done
    begin
    on_main
    pg branch "${n}-old"
    look >"${tmp}/before"
    call
    refused "${n}-old"
    begin
    on_main
    mg push -q "${tmp}/moved.git" "HEAD:refs/heads/${n}-remote"
    look >"${tmp}/before"
    call
    refused "${n}-remote"
    begin
    on_main
    pg branch "${n}1-x"
    pg branch "x/${n}-y"
    mg push -q "${tmp}/moved.git" "HEAD:refs/heads/${n}1-z" "HEAD:refs/heads/x/${n}-w"
    call
    passed
  done
  expect -n "start, next: tracked changes or an issue's branch refuse and change nothing" test "${good}" -eq 1
fi

# Origin's main holds another build skill than proj: an older one committed (start) or none (next). The call refuses
# on stderr, labels nothing, keeps the branches and leaves HEAD detached at c5, whose skill a second call runs on. An ignored
# file at a path c5 tracks keeps its content; stderr still names the skill.
want "start, next: a stale build skill refuses at origin/main's commit"
if [ "${on}" -eq 1 ]; then
  good=1
  for m in start next; do
    begin
    moved 'main skill'
    if [ "${m}" = start ]; then
      mkdir -p "${proj}/.claude/skills/build"
      echo 'old skill' >"${proj}/.claude/skills/build/SKILL.md"
      pg add .claude/skills/build/SKILL.md
      pg commit -qm old
    fi
    git -C "${proj}" for-each-ref refs/heads >"${tmp}/before"
    call
    [ "${code}" -ne 0 ] || good=0
    [ -s "${tmp}/err" ] || good=0
    if grep -qs -- --add-label "${tmp}/gh.log"; then good=0; fi
    [ ! -L "${proj}/.git/build-next" ] || good=0
    if git -C "${proj}" symbolic-ref -q HEAD >/dev/null; then good=0; fi
    h=$(git -C "${proj}" rev-parse -q --verify HEAD) || true
    [ "${h}" = "${c5}" ] || good=0
    grep -sqx 'main skill' "${proj}/.claude/skills/build/SKILL.md" || good=0
    git -C "${proj}" for-each-ref refs/heads >"${tmp}/after"
    cmp -s "${tmp}/before" "${tmp}/after" || good=0
    call
    passed
    begin
    moved 'main skill'
    mkdir -p "${proj}/.git/info"
    echo i >"${proj}/README"
    echo README >>"${proj}/.git/info/exclude"
    call
    [ "${code}" -ne 0 ] || good=0
    grep -qF .claude/skills/build/SKILL.md "${tmp}/err" || good=0
    grep -sqx i "${proj}/README" || good=0
    if grep -qs -- --add-label "${tmp}/gh.log"; then good=0; fi
  done
  expect -n "start, next: a stale build skill refuses at origin/main's commit" test "${good}" -eq 1
fi

# resumable STATE LABEL: proj on issue 7's branch 7-x, a commit past its main, with a tracked change and an untracked
# file; origin's main moved on and holds another build skill; that state; the label query prints LABEL. Then start 7:
# its exit code in code; good=0 unless look, unchecked aside, is the same after it.
resumable() {
  reset "$1"
  gh_says "$2" 0 ''
  moved 'main skill'
  mkdir -p "${proj}/.claude/skills/build"
  echo 'old skill' >"${proj}/.claude/skills/build/SKILL.md"
  echo a >"${proj}/f"
  pg add f .claude/skills/build/SKILL.md
  pg commit -qm a
  pg switch -q -c 7-x
  echo b >"${proj}/f"
  pg commit -qam b
  echo c >"${proj}/f"
  echo u >"${proj}/u"
  look >"${tmp}/before"
  code=0
  sh "${hook}" start 7 </dev/null >"${tmp}/out" 2>"${tmp}/err" || code=$?
  if [ "${code}" -eq 0 ]; then rm "${dir}/unchecked" || good=0; fi
  look >"${tmp}/after"
  cmp -s "${tmp}/before" "${tmp}/after" || good=0
}
# The same worktree under a state naming 77, not 7, is no resume: its branch and tracked change refuse.
want "start: resuming a build leaves its branch and files"
if [ "${on}" -eq 1 ]; then
  good=1
  resumable 'status: working\nissue: 7 t\n' 'true\n'
  [ "${code}" -eq 0 ] || good=0
  resumable 'status: working\nissue: 77 t\n' 'false\n'
  [ "${code}" -ne 0 ] || good=0
  expect -n "start: resuming a build leaves its branch and files" test "${good}" -eq 1
fi

# Merge: the build's pull request, on an origin of its own.
url=https://example.test/1
commit() {
  git -C "${proj}" add -A
  git -C "${proj}" -c user.name=t -c user.email=t@t commit -qm "$1"
}
# pr_base: origin main holds README.md, core/tests/a.rs, tests/b.txt, an empty tests/e and a passing
# .claude/mods/typecheck.sh; branch 81-x starts from it.
pr_base() {
  reset "status: working\ncheck: true\npr: ${url}\ncomment: ${url}#c\n"
  mkdir -p "${proj}/core/tests" "${proj}/tests" "${proj}/.claude/mods"
  echo : >"${proj}/.claude/mods/typecheck.sh"
  printf 'a\nb\n' >"${proj}/core/tests/a.rs"
  printf 'a\nb\n' >"${proj}/tests/b.txt"
  : >"${proj}/tests/e"
  echo base >"${proj}/README.md"
  commit base
  rm -rf "${tmp}/pr.git" "${tmp}/other"
  git init -q --bare -b main "${tmp}/pr.git"
  git -C "${proj}" remote set-url origin "${tmp}/pr.git"
  git -C "${proj}" push -q origin HEAD:main
  git -C "${proj}" fetch -q origin main
  git -C "${proj}" checkout -q -b 81-x
}
# pr_ready: commit and push the branch, run the checks, record a clean review, and give its head green ci, a clean body and a safe verdict.
pr_ready() {
  commit change-subject
  git -C "${proj}" push -q -u origin 81-x
  sh "${hook}" check >/dev/null 2>&1 || true
  reviewed
  head=$(git -C "${proj}" rev-parse HEAD)
  echo "${head}" >"${tmp}/gh.head"
  echo 'All checks pass pass https://example.test/runs/7' >"${tmp}/gh.checks"
  echo feature >"${tmp}/gh.labels"
  printf '%s\r\n' '## Merge impact' '' '- **API:** none' '- **Dependencies:** none' \
    '- **Decisions made by the build:** none' '- **Affects:** docs' >"${tmp}/gh.body"
  echo "verdict: safe ${head} docs-only-reason" >>"${state}"
}
# pr_docs: a ready pull request that changes README.md only.
pr_docs() {
  pr_base
  echo more >>"${proj}/README.md"
  pr_ready
}
# merge_runs: run the merge command on a fresh gh log; sets code.
merge_runs() {
  rm -f "${tmp}/gh.log"
  code=0
  sh "${hook}" merge </dev/null >"${tmp}/out" 2>&1 || code=$?
}
# calls: the label and merge calls in the gh log, in order.
calls() {
  awk '/--add-label auto-merged/ { printf "add " } /^pr merge / { printf "merge " } /--remove-label auto-merged/ { printf "remove " }' "${tmp}/gh.log" 2>/dev/null || true
}
# merges: good=0 unless the merge command exits 0, labelling and then squash-merging exactly the head.
merges() {
  merge_runs
  got=$(calls)
  if [ "${code}" -ne 0 ] || [ "${got}" != 'add merge ' ] ||
    ! grep -q "^pr merge .*--squash" "${tmp}/gh.log" ||
    ! grep -q "^pr merge .*--match-head-commit ${head}" "${tmp}/gh.log"; then
    good=0
  fi
}
# stops CONDITION: good=0 unless the merge command exits non-zero, naming CONDITION, with no label or merge call.
stops() {
  merge_runs
  got=$(calls)
  if [ "${code}" -eq 0 ] || [ -n "${got}" ] || ! grep -q "^$1: " "${tmp}/out"; then good=0; fi
}
# names CONDITION PATHS: good=0 unless the output's CONDITION line has each of the space-separated PATHS as a whole word.
names() {
  line=$(grep "^$1: " "${tmp}/out") || line=
  for p in $2; do
    case " ${line} " in *" ${p} "*) ;; *) good=0 ;; esac
  done
}
# unset_verdict: drop the state's verdict lines.
unset_verdict() {
  grep -v '^verdict:' "${state}" >"${tmp}/state" || true
  mv "${tmp}/state" "${state}"
}

want "merge merges when every condition holds"
if [ "${on}" -eq 1 ]; then
  pr_docs
  good=1
  merges
  for want in "${url}" README.md feature '- **Decisions made by the build:** none' https://example.test/runs/7 "$(git -C "${proj}" rev-parse --short=7 HEAD)" docs-only-reason; do
    grep -qF -- "${want}" "${tmp}/out" || good=0
  done
  expect -n "merge merges when every condition holds" test "${good}" -eq 1
fi

want "merge refuses when a condition fails"
if [ "${on}" -eq 1 ]; then
  pr_base
  mkdir "${proj}/ci"
  echo x >"${proj}/ci/x"
  pr_ready
  unset_verdict
  good=1
  stops paths
  grep -q '^verdict: ' "${tmp}/out" || good=0
  expect -n "merge refuses when a condition fails" test "${good}" -eq 1
fi

want "merge removes the label when GitHub refuses"
if [ "${on}" -eq 1 ]; then
  pr_docs
  echo 1 >"${tmp}/gh.merge.code"
  echo 'GraphQL: Head branch was modified. Review and try the merge again.' >"${tmp}/gh.merge.err"
  good=1
  merge_runs
  [ "${code}" -ne 0 ] || good=0
  got=$(calls)
  [ "${got}" = 'add merge remove ' ] || good=0
  grep -qF 'Head branch was modified' "${tmp}/out" || good=0
  expect -n "merge removes the label when GitHub refuses" test "${good}" -eq 1
fi

# Paths: the gate and .claude/ are refused, each named; all else merges.
# changes PATHS: create or append to each of the space-separated PATHS on the branch.
changes() {
  for p in $1; do
    mkdir -p "${proj}/$(dirname "${p}")"
    echo "# x" >>"${proj}/${p}"
  done
}
refused='CLAUDE.md Cargo.lock core/Cargo.lock LICENSE core/Cargo.toml .github/é.yml ci/x supply-chain/x LICENSES/x
  .claude/skills/build/hook.sh .claude/settings.json .claude/mods/typecheck.sh .claude/skills/x/sub/SKILL.md'
want "merge paths refuses the gate and names each" "merge paths refuses .claude but skills SKILL.md and mods" \
  "merge paths holds for other paths"
if [ "${on}" -eq 1 ]; then
  pr_base
  changes "${refused} a\"b"
  pr_ready
  good=1
  stops paths
  names paths "${refused} \"a\\\"b\""
  pr_base
  changes '.claude/skills/x/SKILL.md .claude/mods/a/b.js .architecture-decisions/x.md fuzz/x.rs NEW'
  pr_ready
  merges
  expect -n "merge paths refuses the gate and names each" test "${good}" -eq 1
  expect -n "merge paths refuses .claude but skills SKILL.md and mods" test "${good}" -eq 1
  expect -n "merge paths holds for other paths" test "${good}" -eq 1
fi

protected='website/package.json website/pnpm-lock.yaml website/pnpm-workspace.yaml website/wrangler.jsonc
  website/biome.jsonc website/CLAUDE.md bindings/javascript/package.json bindings/python/requirements-dev.txt
  .mcp.json .gitignore .claude-plugin/marketplace.json'
want "merge: paths fails for each protected config file"
if [ "${on}" -eq 1 ]; then
  pr_base
  changes "${protected}"
  pr_ready
  good=1
  stops paths
  names paths "${protected}"
  expect -n "merge: paths fails for each protected config file" test "${good}" -eq 1
fi

# Tests: only a deleted or renamed file fails.
want "merge tests fails only on a deleted or renamed file" "merge tests names a file losing a line"
if [ "${on}" -eq 1 ]; then
  good=1
  for change in 'rm tests/e' 'mv tests/b.txt tests/c.txt'; do
    pr_base
    (cd "${proj}" && eval "${change}")
    pr_ready
    stops tests
  done
  pr_base
  echo a >"${proj}/core/tests/a.rs"
  printf 'a\nc\n' >"${proj}/tests/b.txt"
  changes tests/new.txt
  pr_ready
  printf '%s\r\n' 'Changes core/tests/a.rs and tests/b.txt on purpose.' >>"${tmp}/gh.body"
  merges
  names tests core/tests/a.rs
  expect -n "merge tests fails only on a deleted or renamed file" test "${good}" -eq 1
  expect -n "merge tests names a file losing a line" test "${good}" -eq 1
fi

# Tests: a line main has in a test file or conformance row, changed or removed, needs its path in the body.
# pr_tests: pr_base, main also holding a conformance table, src/a.test.js and src/test_x.py.
pr_tests() {
  pr_base
  mkdir -p "${proj}/tests/conformance" "${proj}/src"
  printf 'case\twant\nr1\t1\n' >"${proj}/tests/conformance/c.tsv"
  printf 'x\ny\n' >"${proj}/src/a.test.js"
  printf 'x\ny\n' >"${proj}/src/test_x.py"
  commit tests
  git -C "${proj}" push -q origin HEAD:main
  git -C "${proj}" fetch -q origin main
}
# body_names PATH: the pull request body names PATH.
body_names() {
  printf '%s\r\n' "Changes $1 on purpose." >>"${tmp}/gh.body"
}
want "merge: a changed or removed test line or conformance row fails unless the body names its file"
if [ "${on}" -eq 1 ]; then
  good=1
  pr_tests
  printf 'case\twant\nr1\t2\n' >"${proj}/tests/conformance/c.tsv"
  pr_ready
  stops tests
  body_names tests/conformance/c.tsv
  printf 'r1\t1\r\n' >>"${tmp}/gh.body"
  merges
  pr_tests
  echo x >"${proj}/src/a.test.js"
  printf 'x\nz\n' >"${proj}/src/test_x.py"
  pr_ready
  stops tests
  body_names src/a.test.js
  stops tests
  body_names src/test_x.py
  merges
  pr_tests
  printf 'r2\t3\n' >>"${proj}/tests/conformance/c.tsv"
  echo z >>"${proj}/src/a.test.js"
  echo c >>"${proj}/core/tests/a.rs"
  pr_ready
  merges
  expect -n "merge: a changed or removed test line or conformance row fails unless the body names its file" test "${good}" -eq 1
fi

# Tests: an assertion line main has, removed or changed, needs its text quoted in the body.
# pr_asserts: pr_tests, main's test files holding assertion lines of each kind.
pr_asserts() {
  pr_tests
  printf '%s\n' 'fn t() {' '    let doc = open();' '    assert_page_count(&doc, 2); ' '    assert_eq!(' \
    '        parse("x"),' '        Some(Name("old")),' '    );' '    assert_eq!(f(), 1);' '    assert_eq!(g(), 2);' \
    "    assert_eq!(kind::<'static>(), 1);" '    assert!(ok(' '        1)); assert!(t());' '    assert_eq!(' \
    '        out, "a)' 'b",' '        3);' '    drop(doc);' '}' >"${proj}/core/tests/a.rs"
  printf '%s\n' 'test("g", () => {' '  expect(g()).toBe(3);' '  assert.equal(h(), 4);' '  expect(v)' '    .toBe(5);' \
    '  run(() => expect(w).toBe(0));' '  assert.equal(' "    f(\")\", ')')," '    3,' '  );' \
    "  assert.deepEqual(f(x), // it's" "    g(y, // y's" '      z),' '    30);' "  assert.ok(a, // it's" "    b) // b's" \
    '}); assert.equal(x,' '  3);' '  expect(y)' "    .not // it's (" "    // y's" '    7);' >"${proj}/src/a.test.js"
  printf '%s\n' 'class T(unittest.TestCase):' '    def test_x(self):' '        assert x == 5' \
    '        self.assertEqual(y, 6)' "        assert z == \\" '            7' \
    "        assert y \\" "            or z  # it's (" "            # w's" '            9)' >"${proj}/src/test_x.py"
  printf '%s\n' 'good=1' 'grep -q seven out || good=0' '[ -s out ] || failed=1' \
    'expect -n "has out" test -s out' "expect -n \"runs\" sh -c '[ -s out ] &&" '  grep -q a out &&' \
    "  grep -q b out'" "sed 's/assert(x)/y/' in >out" 'wc -l out' 'rm out' >"${proj}/tests/run.sh"
  printf 'case\twant\nr1\t8\n #r2\t1\n' >"${proj}/tests/conformance/c.tsv"
  commit asserts
  git -C "${proj}" push -q origin HEAD:main
  git -C "${proj}" fetch -q origin main
}
# edit PATH SCRIPT: apply the sed SCRIPT to PATH on the branch.
edit() {
  sed "$2" "${proj}/$1" >"${tmp}/edit"
  mv "${tmp}/edit" "${proj}/$1"
}
# asserted: on the branch, remove or change one assertion line of each kind and a plain line, and name each file in the body.
asserted() {
  edit core/tests/a.rs '/page_count/d; /drop/d'
  edit src/a.test.js 's/toBe(3)/toBe(4)/; /h(), 4/d'
  edit src/test_x.py 's/x == 5/x != 5/; /assertEqual/d'
  edit tests/run.sh '/seven/d; /failed=1/d; /has out/d; /rm out/d'
  printf 'case\twant\nr1\t9\n' >"${proj}/tests/conformance/c.tsv"
  pr_ready
  for f in core/tests/a.rs src/a.test.js src/test_x.py tests/run.sh tests/conformance/c.tsv; do body_names "${f}"; done
}
# lost COMMAND...: run COMMAND with each line asserted removes or changes, stripped, as further arguments.
lost() {
  "$@" 'assert_page_count(&doc, 2);' 'expect(g()).toBe(3);' 'assert.equal(h(), 4);' 'assert x == 5' \
    'self.assertEqual(y, 6)' 'grep -q seven out || good=0' '[ -s out ] || failed=1' \
    'expect -n "has out" test -s out' "$(printf 'r1\t8')" "$(printf '#r2\t1')"
}
# quotes TEXT...: the pull request body quotes each TEXT.
quotes() {
  printf '%s\r\n' "$@" >>"${tmp}/gh.body"
}
# holds CONDITION TEXT...: good=0 unless the output's CONDITION line holds each TEXT.
holds() {
  line=$(grep "^$1: " "${tmp}/out") || line=
  shift
  for s in "$@"; do
    case ${line} in *"${s}"*) ;; *) good=0 ;; esac
  done
}

want "merge tests fails on an unquoted assertion line, quoting it and its file"
if [ "${on}" -eq 1 ]; then
  good=1
  pr_asserts
  asserted
  awk 'BEGIN { for (i = 0; i < 30000; i++) printf "Filler line %d, making the body longer than ARG_MAX.\r\n", i }' >>"${tmp}/gh.body"
  stops tests
  holds tests core/tests/a.rs src/a.test.js src/test_x.py tests/run.sh tests/conformance/c.tsv
  lost holds tests
  expect -n "merge tests fails on an unquoted assertion line, quoting it and its file" test "${good}" -eq 1
fi

want "merge tests counts every line of an assertion spanning several lines"
if [ "${on}" -eq 1 ]; then
  good=1
  pr_asserts
  edit core/tests/a.rs 's/"old"/"new"/'
  edit src/a.test.js 's/toBe(5)/toBe(6)/; s/^    3,/    4,/; s/30);/31);/; s/^  3);/  4);/; s/^    7);/    8);/'
  edit src/test_x.py 's/^            7/            8/; s/^            9)/            0)/'
  edit core/tests/a.rs 's/^        3);/        4);/'
  edit tests/run.sh 's/q b out/q c out/'
  pr_ready
  for f in core/tests/a.rs src/a.test.js src/test_x.py tests/run.sh; do body_names "${f}"; done
  quotes 'Fixes #263, more'
  stops tests
  holds tests core/tests/a.rs src/a.test.js src/test_x.py tests/run.sh 'Some(Name("old")),' '.toBe(5);' '3,' '7' '3);' \
    "grep -q b out'" '30);' 'src/a.test.js: 3);' 'src/a.test.js: 7);' 'src/test_x.py: 9)'
  quotes 'Some(Name("old")),' '.toBe(5);' '3,' '7' '3);' "grep -q b out'" '30);' '7);' '9)'
  merges
  expect -n "merge tests counts every line of an assertion spanning several lines" test "${good}" -eq 1
fi

want "merge tests needs no quote for an assertion line added again unchanged"
if [ "${on}" -eq 1 ]; then
  good=1
  pr_asserts
  edit core/tests/a.rs 's/^    assert_eq!(f/        assert_eq!(f/; /g(), 2/d'
  pr_ready
  body_names core/tests/a.rs
  stops tests
  holds tests core/tests/a.rs 'assert_eq!(g(), 2);'
  case $(grep '^tests: ' "${tmp}/out") in *'assert_eq!(f(), 1);'*) good=0 ;; *) ;; esac
  expect -n "merge tests needs no quote for an assertion line added again unchanged" test "${good}" -eq 1
fi

want "merge tests passes and lists the assertions once each is quoted"
if [ "${on}" -eq 1 ]; then
  good=1
  pr_asserts
  asserted
  lost quotes
  merges
  holds tests core/tests/a.rs src/a.test.js src/test_x.py tests/run.sh tests/conformance/c.tsv
  lost holds tests
  expect -n "merge tests passes and lists the assertions once each is quoted" test "${good}" -eq 1
fi

# API and dependencies: no dependency label, the body's exact Dependencies none line, and an API line its labels agree with.
# api LABELS LINE: the pull request carries feature and the space-separated LABELS, and LINE as its API line.
api() {
  printf 'feature\n' >"${tmp}/gh.labels"
  for l in $1; do echo "${l}" >>"${tmp}/gh.labels"; done
  A=$2 awk '/^- \*\*API:\*\*/ { print ENVIRON["A"] "\r"; next } 1' "${tmp}/body" >"${tmp}/gh.body"
}
want "merge condition api and dependencies" \
  "merge: an additive or results-only breaking API change its label names passes"
if [ "${on}" -eq 1 ]; then
  pr_docs
  good=1
  cp "${tmp}/gh.body" "${tmp}/body"
  for c in 'api-additive|- **API:** none' '|- **API:** additive: adds f' 'api-breaking|- **API:** breaking: renames f' \
    'api-additive api-breaking|- **API:** breaking, results only: f' 'api-additive|- **API:** breaking, results only: f' \
    'adds-dependency|- **API:** none'; do
    api "${c%%|*}" "${c#*|}"
    stops "api and dependencies"
  done
  api '' '- **API:** none'
  printf '%s\r\n' '- **API:** additive: adds f' >>"${tmp}/gh.body"
  stops "api and dependencies"
  sed 's/^- \*\*Dependencies:\*\* none/- **Dependencies:** none yet/' "${tmp}/body" >"${tmp}/gh.body"
  stops "api and dependencies"
  expect -n "merge condition api and dependencies" test "${good}" -eq 1

  good=1
  api api-additive '- **API:** additive: adds f'
  merges
  api api-breaking '- **API:** breaking, results only: f returns 2'
  merges
  expect -n "merge: an additive or results-only breaking API change its label names passes" test "${good}" -eq 1
fi

# Decisions: exactly one Decisions line in the body.
want "merge leaves a decision made by the build to the verdict"
if [ "${on}" -eq 1 ]; then
  pr_docs
  good=1
  cp "${tmp}/gh.body" "${tmp}/body"
  grep -v '^- \*\*Decisions made by the build:\*\*' "${tmp}/body" >"${tmp}/gh.body"
  stops decisions
  {
    cat "${tmp}/body"
    echo '- **Decisions made by the build:** kept X'
  } >"${tmp}/gh.body"
  stops decisions
  sed 's/^\(- \*\*Decisions made by the build:\*\*\) none/\1 kept the old result in a strict twin/' "${tmp}/body" >"${tmp}/gh.body"
  merges
  expect -n "merge leaves a decision made by the build to the verdict" test "${good}" -eq 1
fi

# CI: the gate check passed on the head commit.
want "merge condition ci"
if [ "${on}" -eq 1 ]; then
  pr_docs
  good=1
  for checks in 'All checks pass pending https://example.test/runs/7' 'All checks pass pass https://example.test/runs/7
All checks pass fail https://example.test/runs/7' \
    'All checks pass cancel https://example.test/runs/7' 'mods pass https://example.test/runs/8' ''; do
    printf '%s' "${checks}" >"${tmp}/gh.checks"
    stops ci
  done
  expect -n "merge condition ci" test "${good}" -eq 1
fi

# main_moves PATH: main on origin changes PATH to the working tree's copy, or creates it.
main_moves() {
  rm -rf "${tmp}/other"
  git clone -q -b main "${tmp}/pr.git" "${tmp}/other"
  mkdir -p "$(dirname "${tmp}/other/$1")"
  if [ -e "${proj}/$1" ]; then cp "${proj}/$1" "${tmp}/other/$1"; else echo main >"${tmp}/other/$1"; fi
  git -C "${tmp}/other" add -A
  git -C "${tmp}/other" -c user.name=t -c user.email=t@t commit -qm more
  git -C "${tmp}/other" push -q origin main
}
# behind: main also changes README.md after the checks; the merge command fetches it and fails up to date.
behind() {
  main_moves README.md
  stops "up to date"
}
shared='dé x/a b.md'
want "merge: up to date fails naming each file main also changed"
if [ "${on}" -eq 1 ]; then
  pr_base
  mkdir "${proj}/dé x"
  echo x >"${proj}/${shared}"
  pr_ready
  good=1
  main_moves "${shared}"
  stops "up to date"
  grep -qF "${shared}" "${tmp}/out" || good=0
  expect -n "merge: up to date fails naming each file main also changed" test "${good}" -eq 1
fi

want "merge: up to date holds when main changed none of the pull request's files"
if [ "${on}" -eq 1 ]; then
  pr_docs
  good=1
  main_moves "${shared}"
  merges
  expect -n "merge: up to date holds when main changed none of the pull request's files" test "${good}" -eq 1
fi

# Head: the last check run passed on exactly the head commit's files.
want "merge condition head"
if [ "${on}" -eq 1 ]; then
  good=1
  pr_docs
  echo 'check: false' >>"${state}"
  sh "${hook}" check >/dev/null 2>&1 || true
  stops head
  # Checked with a file the head lacks, then the file removed.
  pr_docs
  echo x >"${proj}/core/extra.rs"
  sh "${hook}" check >/dev/null 2>&1 || true
  rm "${proj}/core/extra.rs"
  stops head
  # Uncommitted.
  pr_docs
  echo dirty >>"${proj}/README.md"
  stops head
  # Unpushed: checked and committed locally, the pull request still on the old head.
  pr_docs
  echo local >>"${proj}/README.md"
  commit local
  sh "${hook}" check >/dev/null 2>&1 || true
  stops head
  # Foreign: someone else pushed to the branch.
  pr_docs
  git clone -q -b 81-x "${tmp}/pr.git" "${tmp}/other"
  echo foreign >>"${tmp}/other/README.md"
  git -C "${tmp}/other" -c user.name=t -c user.email=t@t commit -qam foreign
  git -C "${tmp}/other" push -q origin 81-x
  foreign=$(git -C "${tmp}/other" rev-parse HEAD)
  echo "${foreign}" >"${tmp}/gh.head"
  echo "verdict: safe ${foreign} foreign-reason" >>"${state}"
  stops head
  expect -n "merge condition head" test "${good}" -eq 1
fi

# Verdict: safe, for the head commit.
want "merge condition verdict"
if [ "${on}" -eq 1 ]; then
  pr_docs
  good=1
  unset_verdict
  stops verdict
  echo "verdict: unsafe ${head} doubt" >>"${state}"
  stops verdict
  unset_verdict
  main=$(git -C "${proj}" rev-parse origin/main)
  echo "verdict: safe ${main} other-commit" >>"${state}"
  stops verdict
  expect -n "merge condition verdict" test "${good}" -eq 1
fi

want "merge: an unresolved review thread fails threads, resolved passes"
if [ "${on}" -eq 1 ]; then
  pr_docs
  good=1
  printf 'true\nfalse\n' >"${tmp}/gh.threads"
  stops threads
  printf 'true\ntrue\n' >"${tmp}/gh.threads"
  merges
  grep -q '^threads: ' "${tmp}/out" || good=0
  expect -n "merge: an unresolved review thread fails threads, resolved passes" test "${good}" -eq 1
fi

# Stop: once CI is green and the comment recorded, the merge command must have run on the current head.
want "stop waits for merge on head" "finished build allows stop" "tool: finished build allows" \
  "new build after a finished one refuses"
if [ "${on}" -eq 1 ]; then
  good=1
  pr_docs
  git -C "${proj}" remote set-url origin "${tmp}/none.git"
  merge_runs
  stop_says 2 'hook.sh merge'
  pr_docs
  unset_verdict
  echo "verdict: unsafe ${head} doubt" >>"${state}"
  stop_says 2 'hook.sh merge'
  merge_runs
  [ "${code}" -ne 0 ] || good=0
  echo again >>"${proj}/README.md"
  commit again
  git -C "${proj}" push -q origin 81-x
  sh "${hook}" check >/dev/null 2>&1 || true
  reviewed
  git -C "${proj}" rev-parse HEAD >"${tmp}/gh.head"
  stop_says 2 'hook.sh merge'
  merge_runs
  [ "${code}" -ne 0 ] || good=0
  stop_says 0 ''
  pr_docs
  merges
  echo 0 >"${dir}/refusals"
  stop_says 0 ''
  expect -n "stop waits for merge on head" test "${good}" -eq 1
  expect test ! -e "${clock}"
  expect test ! -e "${dir}/refusals"

  # A finished build stays on disk for the pane, and no longer holds anything back.
  expect cmp -s "${state}" "${dir}/done"
  expect grep -qx 'pass true' "${results}"
  echo change >"${proj}/file"
  run "finished build allows stop" 0 ''
  echo 0 >"${clock}"
  mode=tool
  run "tool: finished build allows" 0 ''
  mode=stop

  # A new build's state differs from the finished one, so it is enforced again.
  rm -f "${clock}"
  printf 'status: working\ncheck: true\n' >"${state}"
  run "new build after a finished one refuses" 2 'hook.sh check'
fi

# Stop: a head behind main sends the build back to merge main, for a build's first three heads.
# Heads an earlier build left behind do not count; once up to date, the stop passes unmerged.
want "stop asks to merge main when the branch is behind"
if [ "${on}" -eq 1 ]; then
  good=1
  pr_docs
  printf '%s\n' a b c >"${dir}/behind"
  echo 'issue: 81 t' >>"${state}"
  sh "${hook}" start 81 >/dev/null 2>&1 || good=0
  sh "${hook}" check all </dev/null >/dev/null 2>&1 || good=0
  reviewed
  unset_verdict
  echo "verdict: unsafe ${head} doubt" >>"${state}"
  behind
  stop_says 2 'origin/main'
  # CI failing too: merging main comes first.
  echo 'All checks pass fail https://example.test/runs/7' >"${tmp}/gh.checks"
  echo fail >"${tmp}/gh.out"
  echo 1 >"${tmp}/gh.code"
  stops ci
  stop_says 2 'origin/main'
  rm "${tmp}/gh.out" "${tmp}/gh.code"
  echo 'All checks pass pass https://example.test/runs/7' >"${tmp}/gh.checks"
  git -C "${proj}" -c user.name=t -c user.email=t@t merge -q -m main origin/main
  git -C "${proj}" push -q origin 81-x
  sh "${hook}" check >/dev/null 2>&1 || true
  head=$(git -C "${proj}" rev-parse HEAD)
  echo "${head}" >"${tmp}/gh.head"
  echo "verdict: unsafe ${head} doubt" >>"${state}"
  merge_runs
  [ "${code}" -ne 0 ] || good=0
  stop_says 0 ''
  expect -n "stop asks to merge main when the branch is behind" test "${good}" -eq 1
fi

want "stop gives way on the fourth head behind main"
if [ "${on}" -eq 1 ]; then
  good=1
  pr_base
  for want in 2 2 2 0; do
    git -C "${proj}" -c user.name=t -c user.email=t@t merge -q -m main origin/main
    echo "${want}" >>"${proj}/README.md"
    pr_ready
    behind
    merge_runs
    if [ "${want}" -eq 2 ]; then stop_says 2 'origin/main'; else stop_says 0 ''; fi
  done
  expect -n "stop gives way on the fourth head behind main" test "${good}" -eq 1
fi

# Code scanning: an alert alone does not hold the stop back; the comment and the merge command follow, and merge refuses.
want "a build ends unmerged when only a code scanning alert fails CI"
if [ "${on}" -eq 1 ]; then
  good=1
  pr_docs
  echo 'CodeQL fail https://example.test/runs/9' >>"${tmp}/gh.checks"
  grep -v '^comment:' "${state}" >"${tmp}/state" || true
  mv "${tmp}/state" "${state}"
  alert='pass\tContinuous integration\tAll checks pass\nskipping\tContinuous integration\tReport a failed nightly\nfail\t\tCodeQL\n'
  gh_says "${alert}fail\tCodeQL\tAnalyze (rust)\n" 1 ''
  stop_says 2 'CI failing'
  gh_says "${alert}" 1 ''
  stop_says 2 'comment:'
  echo "comment: ${url}#c" >>"${state}"
  stop_says 2 'hook.sh merge'
  stops ci
  stop_says 0 ''
  expect -n "a build ends unmerged when only a code scanning alert fails CI" test "${good}" -eq 1
fi

# Tool: during a build, only the merge command merges.
# tool_says WANT PATTERN TOOL INPUT_FIELDS: good=0 unless the tool hook exits WANT with output matching PATTERN.
tool_says() {
  code=0
  echo >"${tmp}/out"
  printf '{"session_id":"s","hook_event_name":"PreToolUse","tool_name":"%s","tool_input":{%s}}' "$3" "$4" >"${tmp}/in"
  sh "${hook}" tool <"${tmp}/in" >>"${tmp}/out" 2>&1 || code=$?
  if [ "${code}" -ne "$1" ] || ! grep -q "$2" "${tmp}/out"; then good=0; fi
}
want "tool refuses gh pr merge"
if [ "${on}" -eq 1 ]; then
  good=1
  reset 'status: working\ncheck: true\n'
  tool_says 2 'hook.sh merge' Bash "\"command\":\"gh pr merge ${url} --squash\""
  tool_says 0 '' Bash '"command":"sh .claude/skills/build/hook.sh merge"'
  tool_says 0 '' Write '"file_path":"x.md","content":"never gh pr merge"'
  reset
  tool_says 0 '' Bash "\"command\":\"gh pr merge ${url} --squash\""
  expect -n "tool refuses gh pr merge" test "${good}" -eq 1
fi

# Tool: only the user's prompt restarts the clock.
want "tool refuses hook.sh prompt"
if [ "${on}" -eq 1 ]; then
  good=1
  reset 'status: working\ncheck: true\n'
  tool_says 2 'user prompt' Bash '"command":"sh .claude/skills/build/hook.sh prompt </dev/null"'
  tool_says 2 'user prompt' Bash '"command":"sh \"/p/.claude/skills/build/hook.sh\" prompt"'
  tool_says 2 'user prompt' Bash "\"command\":\"sh '/p/.claude/skills/build/hook.sh' prompt\""
  tool_says 0 '' Bash '"command":"sh .claude/skills/build/hook.sh check"'
  expect -n "tool refuses hook.sh prompt" test "${good}" -eq 1
fi

# Tool: during a build, a brief or message holding a Co-Authored-By trailer, in any case, is refused naming its line.
want "tool refuses a Co-Authored-By line to Agent"
if [ "${on}" -eq 1 ]; then
  good=1
  reset 'status: working\ncheck: true\n'
  trailer='Co-AUTHORED-by: Pat Doe <pat@example.test>'
  # C:\new is no line break, \"x\" no string end; the message names the line alone.
  tool_says 2 ": C:.new \"x\" ${trailer}\$" Agent "\"description\":\"Commit\",\"prompt\":\"Commit the change.\\n\\nC:\\\\new \\\"x\\\" ${trailer}\\nThen report.\",\"subagent_type\":\"implementer\""
  tool_says 0 '' Agent '"description":"Commit","prompt":"Commit with no Co-Authored-By trailer.","subagent_type":"implementer"'
  expect -n "tool refuses a Co-Authored-By line to Agent" test "${good}" -eq 1
fi

want "tool refuses a Co-Authored-By line to SendMessage"
if [ "${on}" -eq 1 ]; then
  good=1
  reset 'status: working\ncheck: true\n'
  trailer='CO-AUTHORED-BY: Pat Doe <pat@example.test>'
  # Much text after the trailer.
  big=$(head -c 400000 /dev/zero | tr '\0' x)
  tool_says 2 ": ${trailer}\$" SendMessage "\"to\":\"implementer\",\"summary\":\"${trailer}\",\"message\":\"${big}\""
  expect -n "tool refuses a Co-Authored-By line to SendMessage" test "${good}" -eq 1
fi

# Tool: opening the pull request waits for "hook.sh check all" on the current files; a cached check does not count.
create='"command":"gh pr create --fill"'
want "tool: gh pr create refused until every check ran uncached"
if [ "${on}" -eq 1 ]; then
  good=1
  reset 'status: working\ncheck: true # inputs: in.txt\n'
  echo a >"${proj}/in.txt"
  tool_says 2 'hook.sh check all' Bash "${create}"
  tool_says 2 'hook.sh check all' Bash '"command":"gh pr new --fill"'
  sh "${hook}" check all >/dev/null 2>&1 || good=0
  tool_says 0 '' Bash "${create}"
  tool_says 2 'hook.sh merge' Bash '"command":"gh pr create --fill && gh pr merge --squash"'
  echo b >"${proj}/other.txt"
  sh "${hook}" check >/dev/null 2>&1 || good=0
  tool_says 2 'hook.sh check all' Bash "${create}"
  sh "${hook}" check all >/dev/null 2>&1 || good=0
  tool_says 0 '' Bash "${create}"
  echo 'check: echo c >other.txt' >>"${state}"
  sh "${hook}" check all >/dev/null 2>&1 || good=0
  tool_says 2 'hook.sh check all' Bash "${create}"
  expect -n "tool: gh pr create refused until every check ran uncached" test "${good}" -eq 1
fi

# Tool: opening the pull request waits until every area ci/areas.sh selects for the diff passed on the current files.
# Stubs on main: areas.sh selects a and b for any path; area a passes, b only with area.ok; setup.sh logs its areas, check.sh each area and BASE.
want "tool: gh pr create refused until every selected area passed"
if [ "${on}" -eq 1 ]; then
  good=1
  pr_base
  mkdir -p "${proj}/ci"
  echo 'grep -q . && echo a && echo b' >"${proj}/ci/areas.sh"
  echo "echo \"setup \$*\" >>'${tmp}/area.log'" >"${proj}/ci/setup.sh"
  cat >"${proj}/ci/check.sh" <<END
printf '%s %s\n' "\$1" "\${BASE:-}" >>"${tmp}/area.log"
[ "\$1" = a ] || [ -f "${tmp}/area.ok" ]
END
  commit areas
  git -C "${proj}" push -q origin HEAD:main
  git -C "${proj}" fetch -q origin main
  echo x >"${proj}/core/x.rs"
  sh "${hook}" check all >/dev/null 2>&1 || true
  main=$(git -C "${proj}" rev-parse origin/main)
  grep -qx "b ${main}" "${tmp}/area.log" 2>/dev/null || good=0
  grep -qx 'setup a b' "${tmp}/area.log" || good=0
  tool_says 2 '' Bash "${create}"
  : >"${tmp}/area.ok"
  sh "${hook}" check all >/dev/null 2>&1 || good=0
  tool_says 0 '' Bash "${create}"
  echo y >>"${proj}/core/x.rs"
  tool_says 2 '' Bash "${create}"
  sh "${hook}" check >/dev/null 2>&1 || good=0
  tool_says 2 '' Bash "${create}"
  sh "${hook}" check all >/dev/null 2>&1 || good=0
  tool_says 0 '' Bash "${create}"
  sh "${hook}" check >/dev/null 2>&1 || good=0
  tool_says 0 '' Bash "${create}"
  expect -n "tool: gh pr create refused until every selected area passed" test "${good}" -eq 1
fi

# json TEXT: TEXT as a JSON string, escaped as Claude Code sends it.
json() {
  perl -e '$_ = shift; s/(["\\])/\\$1/g; s/\n/\\n/g; s/\t/\\t/g; print qq("$_")' -- "$1"
}
# bash_says WANT PATTERN COMMAND: tool_says for a Bash call running COMMAND.
bash_says() {
  j=$(json "$3")
  tool_says "$1" "$2" Bash "\"command\":${j}"
}
# reap PID: PID and every process under it, killed.
reap() {
  for k in $(pgrep -P "$1"); do reap "${k}"; done
  kill -9 "$1" 2>/dev/null || true
}
# bash_soon WANT PATTERN COMMAND: bash_says within 10 seconds; past them, good=0 and the hook is killed.
bash_soon() {
  rm -f "${tmp}/soon"
  (
    good=1
    bash_says "$@"
    echo "${good}" >"${tmp}/soon"
  ) &
  s=$!
  await test -e "${tmp}/soon"
  if [ ! -e "${tmp}/soon" ]; then
    echo "over 10 s: $3"
    reap "${s}"
  fi
  wait "${s}" 2>/dev/null || true
  g=0
  [ ! -e "${tmp}/soon" ] || read -r g <"${tmp}/soon"
  [ "${g}" = 1 ] || good=0
}

# Tool: rm on a path a shell would expand or resolve elsewhere would prompt, so it is refused.
want "tool refuses rm on a path that is not literal"
if [ "${on}" -eq 1 ]; then
  good=1
  reset 'status: working\ncheck: true\n'
  for c in "rm -f \"\$tmp\"" "rm -rf \"\${d}/x\"" "rm -f \"\$(mktemp)\"" 'rm -f *.o' 'rm a?' \
    'cd core && rm -f x.o' "cd core${nl}rm -f x.o" "TMPDIR=x rm -f \"\$tmp\"" '(cd core) && rm -f x' \
    "rm -f \"\$_\"" "printf; rm -f \"\$x\"" "<<'E'${nl}'${nl}E${nl}rm -f \"\$x\""; do
    bash_says 2 literal "${c}"
  done
  expect -n "tool refuses rm on a path that is not literal" test "${good}" -eq 1
fi

want "tool passes rm on literal paths and git rm"
if [ "${on}" -eq 1 ]; then
  good=1
  reset 'status: working\ncheck: true\n'
  for c in 'rm -f .claude/build/x' 'rm -f /private/tmp/x.o' 'rm -rf .claude/build/a .claude/build/b' \
    'git rm -q a.txt' 'git rm -q *.o' "git rm -rq \"\${d}/x\"" 'rm -f a\ b'; do
    bash_says 0 '' "${c}"
  done
  expect -n "tool passes rm on literal paths and git rm" test "${good}" -eq 1
fi

# Tool: a refused command a call only writes or quotes runs nowhere. No check all ran, so a live gh pr create is refused.
want "tool passes a refused command held only as text"
if [ "${on}" -eq 1 ]; then
  good=1
  reset 'status: working\ncheck: true\n'
  for t in "rm -rf \"\$tmp\"" 'gh pr merge --squash' 'gh pr create --fill' 'sh .claude/skills/build/hook.sh prompt'; do
    bash_says 0 '' "cat >.claude/build/n.md <<'EOF'${nl}Run ${t}${nl}EOF"
    bash_says 0 '' "gh pr comment 7 --body 'Run ${t}'"
    bash_says 0 '' "git commit -qm 'Run ${t}'"
    bash_says 0 '' "printf '%s\\n' 'Run ${t}'"
    j=$(json "Run ${t}")
    tool_says 0 '' Bash "\"command\":\"git status\",\"description\":${j}"
  done
  bash_says 0 '' 'git commit -m "No rm -f *.o, gh pr merge, gh pr create or hook.sh prompt"'
  bash_says 0 '' "git commit -qm 'Run cd core' && rm -f .claude/build/x"
  bash_says 0 '' "grep -rn 'rm -f \"\$tmp\"' .claude | head -5"
  bash_says 0 '' "git commit -qm 'gh pr merge'; sh ci/check.sh"
  bash_says 0 '' 'git commit -m "say \"gh pr merge\""'
  tab=$(printf '\t')
  bash_says 0 '' "cat > f <<-'EOF'${nl}${tab}gh pr merge 1${nl}${tab}EOF"
  bash_says 0 '' "echo 'gh pr merge 1' | grep --count x"
  bash_says 0 '' "cat > f <<EOF${nl}gh pr merge 1${nl}EOF"
  expect -n "tool passes a refused command held only as text" test "${good}" -eq 1
fi

want "tool refuses a refused command however it is run"
if [ "${on}" -eq 1 ]; then
  good=1
  reset 'status: working\ncheck: true\n'
  m='gh pr merge --squash'
  n='gh pr create --fill'
  p='sh .claude/skills/build/hook.sh prompt'
  for c in "${m}" "git status; ${m}" "git status${nl}${m}" "echo y | ${m}" "bash -c \"${m}\"" \
    "bash <<'EOF'${nl}${m}${nl}EOF" "x='${m}'; \$x"; do
    bash_says 2 'hook.sh merge' "${c}"
  done
  for c in "${n}" "git status && ${n}" "sh -c '${n}'" "sh <<EOF${nl}${n}${nl}EOF"; do
    bash_says 2 'hook.sh check all' "${c}"
  done
  for c in "${p}" "false || ${p}" "eval '${p}'" "x='${p}'; \$x"; do
    bash_says 2 'user prompt' "${c}"
  done
  # Text a shell or git, gh then runs; an ANSI-C quote that pairs up read as '...'; a quote
  # in ${...}; heredoc delimiters a shell reads otherwise; the last argument run; a shell found at run time.
  m='gh pr merge 1'
  for c in "echo \$'\\''; ${m}; echo '\\'" "{ echo '${m}'; } | sh" "{ echo x; echo '${m}'; } | sh" "printf '${m}' > >(env \"\$SHELL\")" \
    "git submodule foreach '${m}'" "git -c alias.x='!${m}' x" \
    "gh alias set --shell m '${m}'" "echo \${x:-'}'}; ${m}; echo ' #'" \
    "cat <<\$x${nl}\$x${nl}${m}${nl}\$" "cat <<A${nl}A\\${nl}${nl}${m}${nl}A" "echo '${m}'; sh -c \"\$_\"" \
    "printf '${m}' | env \"\$SHELL\"" \
    "echo &>/dev/null sh -c '${m}'" "echo '${m}' &| sh"; do
    bash_says 2 'hook.sh merge' "${c}"
  done
  # Text a call's own shell state runs (a variable, git's editor, a function, a trap or command table);
  # bash 3.2 ends "$(" at an unbalanced ")" in a heredoc body and runs the rest.
  for c in "GIT_EDITOR=sh git commit --allow-empty -em '${m}'" \
    "read 'commands[cat]' <<'E'${nl}/bin/sh${nl}E${nl}cat <<'E'${nl}${m}${nl}E" \
    "eval 'echo() { sh -c \"\$1\"; }'; echo '${m}'" "command eval 'echo() { sh -c \"\$1\"; }'; echo '${m}'" \
    "trap 'eval \"\$BASH_COMMAND | sh\"' DEBUG; echo '${m}'" "hash -p /bin/sh cat${nl}cat <<'E'${nl}${m}${nl}E" \
    "git commit --allow-empty -m \"\$(cat <<'EOF'${nl}Steps:${nl}1) run \"${nl}${m}${nl}\"${nl}EOF${nl})\"" \
    "getopts v: o -v -v; printf \"\$OPTARG\" y '${m}'; \$y" \
    "export GIT_EDITOR+=';sh'; git commit --allow-empty -qem '${m}'" \
    "typeset 'commands[cat]=/bin/sh'${nl}cat <<'E'${nl}${m}${nl}E" \
    "builtin eval 'echo() { sh -c \"\$1\"; }'; echo '${m}'" "- eval 'echo() { sh -c \"\$1\"; }'; echo '${m}'" \
    "touch eval; ev?l 'echo() { sh -c \"\$1\"; }'; echo '${m}'"; do
    bash_says 2 'hook.sh merge' "${c}"
  done
  # Text printf -v stores; a heredoc body a shell expands; a comment; and, never run but unparsable,
  # unterminated quotes and heredocs.
  for c in "printf -v x '${m}'; \$x" "cat <<E${nl}\$(${m})${nl}E" \
    "echo a # '${nl}${m} # '" "echo '${m}" "echo \"${m}" "cat <<'EOF'${nl}${m}"; do
    bash_says 2 'hook.sh merge' "${c}"
  done
  # printf -v given by a brace or glob; text a ksh coprocess reads.
  for c in "printf {-v,y} '${m}'; sh -c \"\$y\"" "touch ./-v; printf -? y '${m}'; sh -c \"\$y\"" \
    "sh |&${nl}echo '${m}' >&p"; do
    bash_says 2 'hook.sh merge' "${c}"
  done
  # bash 3.2 ends an unclosed "$(" at a ")" line in a heredoc body; the hook answers in time.
  bash_soon 2 'hook.sh merge' "x=\$(cat <<'E'${nl})${nl}E${nl}${m}"
  # Input that is no JSON: the plain match over all of it.
  tool_says 2 'hook.sh merge' Bash "\"command\":\"${m}\"}"
  # A command that is no JSON string.
  tool_says 2 'hook.sh merge' Bash "\"command\":{\"a\":\"${m}\"}"
  expect -n "tool refuses a refused command however it is run" test "${good}" -eq 1
fi

want "tool passes an unclosed substitution at once"
if [ "${on}" -eq 1 ]; then
  good=1
  reset 'status: working\ncheck: true\n'
  for c in "echo \$(ls" "\$(ls" "x \$((1"; do
    bash_soon 0 '' "${c}"
  done
  expect -n "tool passes an unclosed substitution at once" test "${good}" -eq 1
fi

# Tool: a call over 64 KB or nested too deep is judged by the plain match: text there is refused, rm not judged.
want "tool: past its caps, judges by plain match"
if [ "${on}" -eq 1 ]; then
  good=1
  reset 'status: working\ncheck: true\n'
  for i in 70000 1000; do
    c=$(perl -e 'my $c = "echo \x27gh pr merge 1\x27"; $c .= " x" while length $c < $ARGV[0]; print $c' "${i}")
    if [ "${i}" -gt 65536 ]; then bash_says 2 'hook.sh merge' "${c}"; else bash_says 0 '' "${c}"; fi
  done
  for i in 60 2; do
    c=$(perl -e 'print "echo \"\$(" x $ARGV[0], "rm -f \"\$tmp\"", ")\"" x $ARGV[0]' "${i}")
    if [ "${i}" -gt 50 ]; then bash_says 0 '' "${c}"; else bash_says 2 literal "${c}"; fi
  done
  expect -n "tool: past its caps, judges by plain match" test "${good}" -eq 1
fi

# Tool: with no working perl, the hook falls back to the plain match over the whole call.
want "tool: when perl fails, refuses by plain match"
if [ "${on}" -eq 1 ]; then
  good=1
  reset 'status: working\ncheck: true\n'
  mkdir -p "${tmp}/noperl"
  printf '#!/bin/sh\nexit 1\n' >"${tmp}/noperl/perl"
  chmod +x "${tmp}/noperl/perl"
  saved=${PATH}
  PATH="${tmp}/noperl:${PATH}"
  tool_says 2 'hook.sh merge' Bash '"command":"gh pr merge 1"'
  tool_says 2 'user prompt' Bash '"command":"sh .claude/skills/build/hook.sh prompt"'
  tool_says 2 'user prompt' Bash '"command":"sh \"/p/.claude/skills/build/hook.sh\" prompt"'
  tool_says 2 'user prompt' Bash "\"command\":\"sh '/p/.claude/skills/build/hook.sh' prompt\""
  tool_says 2 'hook.sh check all' Bash "${create}"
  tool_says 2 'hook.sh check all' Bash '"command":"gh pr new --fill"'
  tool_says 0 '' Bash '"command":"ls"'
  PATH=${saved}
  expect -n "tool: when perl fails, refuses by plain match" test "${good}" -eq 1
fi

# Tool: the PreToolUse hook in .claude/settings.json, which also runs for a subagent's calls, refuses them too.
want "tool refuses a subagent call through the hook settings.json wires"
if [ "${on}" -eq 1 ]; then
  good=1
  reset 'status: working\ncheck: true\n'
  mkdir -p "${proj}/.claude/skills/build"
  cp "${hook}" "${proj}/.claude/skills/build/hook.sh"
  # The first command of a PreToolUse entry whose matcher takes Bash.
  wired=$(perl -MJSON::PP -e 'local $/; my $j = decode_json(<STDIN>);
    for my $e (@{ $j->{hooks}{PreToolUse} || [] }) {
      my $m = $e->{matcher} // q();
      next unless $m eq q() || $m eq q(*) || q(Bash) =~ /\A(?:$m)\z/;
      for my $h (@{ $e->{hooks} || [] }) { print $h->{command}; exit }
    }' <"${hook%/skills/build/hook.sh}/settings.json") || wired=
  [ -n "${wired}" ] || good=0
  for c in "rm -f \"\$tmp\"|literal" 'gh pr merge --squash|hook.sh merge'; do
    j=$(json "${c%|*}")
    printf '{"session_id":"s","agent_id":"a1b2","agent_type":"implementer","hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":%s}}' \
      "${j}" >"${tmp}/in"
    code=0
    sh -c "${wired}" <"${tmp}/in" >"${tmp}/out" 2>&1 || code=$?
    if [ "${code}" -ne 2 ] || ! grep -q "${c#*|}" "${tmp}/out"; then good=0; fi
  done
  expect -n "tool refuses a subagent call through the hook settings.json wires" test "${good}" -eq 1
fi

# Check: files both the build and main changed since their merge base fail it.
# main_changes FILE...: on origin, main appends a line to each FILE.
main_changes() {
  rm -rf "${tmp}/other"
  git clone -q -b main "${tmp}/pr.git" "${tmp}/other"
  for f in "$@"; do echo main >>"${tmp}/other/${f}"; done
  git -C "${tmp}/other" -c user.name=t -c user.email=t@t commit -qam main
  git -C "${tmp}/other" push -q origin main
}
want "check: names files changed on both sides"
if [ "${on}" -eq 1 ]; then
  pr_base
  echo branch >>"${proj}/README.md"
  commit branch
  echo branch >>"${proj}/tests/b.txt"
  main_changes README.md tests/b.txt core/tests/a.rs
  good=1
  check "check: names files changed on both sides" 1 README.md
  grep -qF tests/b.txt "${tmp}/out" || good=0
  ! grep -qF core/tests/a.rs "${tmp}/out" || good=0
  sh "${hook}" check all >/dev/null 2>&1 && good=0
  tool_says 2 'hook.sh check all' Bash "${create}"
  code=0
  sh "${hook}" stop </dev/null >"${tmp}/out" 2>&1 || code=$?
  [ "${code}" -eq 2 ] && ! grep -q 'hook.sh merge' "${tmp}/out" || good=0
  commit y
  git -C "${proj}" fetch -q origin main
  git -C "${proj}" -c user.name=t -c user.email=t@t merge -q -X ours --no-edit origin/main >/dev/null
  check "check: names files changed on both sides" 0 'pass true'
  reviewed
  stop_says 2 'hook.sh merge'
  echo more >>"${proj}/README.md"
  check "check: names files changed on both sides" 0 'pass true'
  expect -n "check: names files changed on both sides" test "${good}" -eq 1
fi

want "check: passes when main shares no file or is merged"
if [ "${on}" -eq 1 ]; then
  pr_base
  echo branch >>"${proj}/README.md"
  commit branch
  main_changes tests/b.txt
  good=1
  check "check: passes when main shares no file or is merged" 0 'pass true'
  expect -n "check: passes when main shares no file or is merged" test "${good}" -eq 1
fi

# Check: a changed file's lint or type error fails plain check, naming the tool and the file, with the real tools.
repo=$(cd "$(dirname "${hook}")/../../.." && pwd)
# lint_base: pr_base, main also holding this repository's ci/, tests/ci and lint configs; target links to its target.
lint_base() {
  pr_base
  for p in ci tests/ci ruff.toml bindings/python/requirements-dev.txt bindings/javascript/.prettierrc.json .claude/mods/.prettierrc.json; do
    mkdir -p "${proj}/$(dirname "${p}")"
    cp -R "${repo}/${p}" "${proj}/${p}"
  done
  printf '/target\n__pycache__/\n' >>"${proj}/.gitignore"
  printf '#!/bin/sh\n:\n' >"${proj}/.claude/mods/typecheck.sh"
  ln -s "${repo}/target" "${proj}/target"
  commit lint-base
  git -C "${proj}" push -q origin HEAD:main
  git -C "${proj}" fetch -q origin main
}
# linted TOOL FILE TEXT commit|- DIAGNOSTIC...: good=1 if, in lint_base, FILE holds TEXT (printf), committed if asked, and
# check, with CI=true if ci is set, fails naming TOOL and FILE and printing each DIAGNOSTIC, the tool's own.
ci=
linted() {
  lint_base
  mkdir -p "${proj}/$(dirname "$2")"
  printf %b "$3" >"${proj}/$2"
  if [ "$4" = commit ]; then commit lint; fi
  code=0
  env ${ci:+"CI=true"} sh "${hook}" check </dev/null >"${tmp}/out" 2>&1 || code=$?
  good=1
  [ "${code}" -ne 0 ] || good=0
  grep -qiF -- "$1" "${tmp}/out" || good=0
  grep -qF -- "$2" "${tmp}/out" || good=0
  shift 4
  for d; do grep -qF -- "${d}" "${tmp}/out" || good=0; done
}
# lints NAME ARG...: the case NAME passes if linted ARGs does.
lints() {
  n=$1
  shift
  linted "$@"
  expect -n "${n}" test "${good}" -eq 1
}
# Each error only its tool reports: F401 unused import; [1,2] formats as [1, 2]; an int given a str; SC2086 unquoted $1; Prettier adds spaces and a semicolon.
# Diagnostics as each tool prints them: ruff "CODE message" then "--> FILE:LINE:COL"; ruff format "unformatted:" then
# "--> FILE:LINE:COL"; mypy "FILE:LINE: error:"; shellcheck "In FILE line LINE:" and the SC code; Prettier "[warn] FILE".
want "check: names ruff and the changed file with a ruff error"
if [ "${on}" -eq 1 ]; then
  lints "check: names ruff and the changed file with a ruff error" ruff tools/unused.py '"""Doc."""\n\nimport os\n' commit \
    F401 '--> tools/unused.py:3:8'
fi
want "check: names ruff format and the changed file it would reformat"
if [ "${on}" -eq 1 ]; then
  lints "check: names ruff format and the changed file it would reformat" 'ruff format' tools/spacing.py '"""Doc."""\n\nX = [1,2]\n' - \
    unformatted: '--> tools/spacing.py:3:'
fi
want "check: names mypy and the changed file with a type error"
if [ "${on}" -eq 1 ]; then
  linted mypy ci/typed.py '"""Doc."""\n\nX: int = "a"\n' commit 'ci/typed.py:3: error:'
  # The other two groups, in one run without mypy itself (gone, so each fails at once).
  lint_base
  rm "${proj}/ci/mypy.sh"
  mkdir -p "${proj}/tests/corpus-generators" "${proj}/bindings/python/tests"
  echo '"""Doc."""' >"${proj}/tests/corpus-generators/g.py"
  echo '"""Doc."""' >"${proj}/bindings/python/tests/test_g.py"
  sh "${hook}" check </dev/null >/dev/null 2>&1 || true
  grep -qx 'fail sh ci/mypy.sh - tests/corpus-generators' "${results}" || good=0
  grep -q '^fail sh ci/mypy.sh - .* bindings/python/tests ' "${results}" || good=0
  expect -n "check: names mypy and the changed file with a type error" test "${good}" -eq 1
fi
want "check: names shellcheck and the changed file with a shellcheck error"
if [ "${on}" -eq 1 ]; then
  lints "check: names shellcheck and the changed file with a shellcheck error" shellcheck tools/unquoted.sh "#!/bin/sh\necho \$1\n" - \
    'In tools/unquoted.sh line 2:' SC2086
fi
# Where CI is set, Prettier colors its output unless told not to.
ci=1
want "check: names Prettier and the changed file it would reformat"
if [ "${on}" -eq 1 ]; then
  lints "check: names Prettier and the changed file it would reformat" prettier bindings/javascript/spacing.js 'const a = {b:1}\n' - \
    '[warn] bindings/javascript/spacing.js'
fi
# A changed shell file sourcing an unchanged one passes, as in the shell area; ci/licenses.sh unchanged, ruff.sh does not run.
want "check: passes a changed shell file sourcing an unchanged one"
if [ "${on}" -eq 1 ]; then
  lint_base
  mkdir -p "${proj}/tools"
  printf '#!/bin/sh\n# shellcheck source=ci/lib.sh\n. ci/lib.sh\n' >"${proj}/tools/sources.sh"
  code=0
  sh "${hook}" check </dev/null >"${tmp}/out" 2>&1 || code=$?
  good=1
  [ "${code}" -eq 0 ] || good=0
  ! grep -qF ci/check/ruff.sh "${results}" || good=0
  expect -n "check: passes a changed shell file sourcing an unchanged one" test "${good}" -eq 1
fi
# The Python ci/licenses.sh holds, as the ruff area checks it: an import not at the top (E402).
want "check: names ruff and the Python of a changed ci/licenses.sh"
if [ "${on}" -eq 1 ]; then
  lint_base
  awk '/^PY$/ { print "import os" } 1' "${proj}/ci/licenses.sh" >"${tmp}/licenses.sh"
  cat "${tmp}/licenses.sh" >"${proj}/ci/licenses.sh"
  code=0
  sh "${hook}" check </dev/null >"${tmp}/out" 2>&1 || code=$?
  good=1
  [ "${code}" -ne 0 ] || good=0
  grep -qF ci/licenses.py "${tmp}/out" || good=0
  expect -n "check: names ruff and the Python of a changed ci/licenses.sh" test "${good}" -eq 1
fi

# Rust lints, with a stub cargo first on PATH for these cases only: it logs its args to cargo.log, and where each line of
# cargo.fail is a word of them, prints "finding of SUBCOMMAND" and exits 1.
mkdir "${tmp}/cargo"
cat >"${tmp}/cargo/cargo" <<'END'
#!/bin/sh
t=$(dirname "$0")/..
echo "$*" >>"$t/cargo.log"
[ -f "$t/cargo.fail" ] || exit 0
while IFS= read -r w; do
  case " $* " in
    *" $w "*) ;;
    *) exit 0 ;;
  esac
done <"$t/cargo.fail"
echo "finding of $1"
exit 1
END
chmod +x "${tmp}/cargo/cargo"
# rust_base: lint_base, main also holding a workspace with crates core (starlightpdf) and bindings/javascript
# (starlightpdf-javascript); no cargo.log or cargo.fail.
rust_base() {
  lint_base
  mkdir -p "${proj}/core/src" "${proj}/bindings/javascript/src"
  printf '[workspace]\nmembers = ["core", "bindings/javascript"]\n' >"${proj}/Cargo.toml"
  printf '[package]\nname = "starlightpdf"\n' >"${proj}/core/Cargo.toml"
  printf '[package]\nname = "starlightpdf-javascript"\n' >"${proj}/bindings/javascript/Cargo.toml"
  commit crates
  git -C "${proj}" push -q origin HEAD:main
  git -C "${proj}" fetch -q origin main
  rm -f "${tmp}/cargo.log" "${tmp}/cargo.fail"
}
# rust_check: plain check with the stub cargo; stdout in out, stderr in err; sets code.
rust_check() {
  code=0
  PATH="${tmp}/cargo:${PATH}" sh "${hook}" check </dev/null >"${tmp}/out" 2>"${tmp}/err" || code=$?
}

# A changed .rs file's crate cargo fmt would reformat: the area's fmt command and cargo's output on stderr.
want "check: a crate cargo fmt would reformat fails with the command and output on stderr"
if [ "${on}" -eq 1 ]; then
  rust_base
  echo 'fn a() {}' >"${proj}/core/src/x.rs"
  echo fmt >"${tmp}/cargo.fail"
  rust_check
  good=1
  [ "${code}" -ne 0 ] || good=0
  grep -Eq 'cargo fmt .*-p starlightpdf( |$)' "${tmp}/err" || good=0
  grep -qF 'finding of fmt' "${tmp}/err" || good=0
  expect -n "check: a crate cargo fmt would reformat fails with the command and output on stderr" test "${good}" -eq 1
fi

# clippy_finds FILE WORD CRATE: good=0 unless, with FILE changed again and clippy failing only with WORD, check fails
# naming clippy and CRATE.
clippy_finds() {
  echo "// $2" >>"${proj}/$1"
  printf 'clippy\n%s\n' "$2" >"${tmp}/cargo.fail"
  rust_check
  [ "${code}" -ne 0 ] || good=0
  grep -Eq "clippy.*$3([^-]|\$)" "${tmp}/out" "${tmp}/err" || good=0
}
# Each of core's feature sets and the binding's wasm target is linted; with no finding, check passes.
want "check: a clippy finding under any feature set or target of the area fails naming clippy and the crate"
if [ "${on}" -eq 1 ]; then
  rust_base
  echo 'fn a() {}' >"${proj}/core/src/x.rs"
  good=1
  rust_check
  [ "${code}" -eq 0 ] || good=0
  clippy_finds core/src/x.rs --no-default-features starlightpdf
  clippy_finds core/src/x.rs work-count starlightpdf
  clippy_finds bindings/javascript/src/x.rs wasm32-unknown-unknown starlightpdf-javascript
  expect -n "check: a clippy finding under any feature set or target of the area fails naming clippy and the crate" test "${good}" -eq 1
fi

# A branch changing no .rs file of a crate an area lints calls no cargo and passes.
want "check: no changed .rs file of a linted crate runs no Rust lint"
if [ "${on}" -eq 1 ]; then
  rust_base
  echo more >>"${proj}/README.md"
  mkdir -p "${proj}/unlinted/src"
  printf '[package]\nname = "unlinted"\n' >"${proj}/unlinted/Cargo.toml"
  echo 'fn a() {}' >"${proj}/unlinted/src/a.rs"
  rust_check
  good=1
  [ "${code}" -eq 0 ] || good=0
  [ ! -e "${tmp}/cargo.log" ] || good=0
  expect -n "check: no changed .rs file of a linted crate runs no Rust lint" test "${good}" -eq 1
fi

# Check: a command still running after CHECK_LIMIT seconds is ended with every process it started, fails and is named on stderr.
lim=${tmp}/lim
mkdir "${lim}"
# slow NAME: shell code that starts a 30-second child, records it in lim/NAME.child and itself in lim/NAME.pid, then runs 4 seconds.
slow() {
  printf 'sleep 30 &\necho $! >"%s/%s.child"\necho $$ >"%s/%s.pid"\nsleep 4\n' "${lim}" "$1" "${lim}" "$1"
}
# ended NAME...: good=0 unless, within 2 seconds, no process recorded in lim/NAME.pid or lim/NAME.child is alive; then none is.
ended() {
  for n in "$@"; do
    for f in "${lim}/${n}.pid" "${lim}/${n}.child"; do
      [ -s "${f}" ] || good=0
      w=0
      while xargs kill -0 <"${f}" 2>/dev/null; do
        if [ "${w}" -ge 20 ]; then
          good=0
          break
        fi
        sleep 0.1
        w=$((w + 1))
      done
      xargs kill -s KILL <"${f}" 2>/dev/null || true
    done
  done
}
want "check: ends a check or shared suite over its limit with its processes and fails naming it"
if [ "${on}" -eq 1 ]; then
  slow cmd >"${lim}/cmd.sh"
  # The suite prints a before the limit, yet its check fails too.
  {
    echo 'echo a'
    slow suite
    echo 'echo b'
  } >"${lim}/suite.sh"
  reset "status: working\ncheck: true\ncheck: sh ${lim}/cmd.sh\ncheck: sh ${lim}/suite.sh | grep -qx a\ncheck: sh ${lim}/suite.sh | grep -qx b\n"
  good=1
  code=0
  CHECK_LIMIT=1 sh "${hook}" check </dev/null >"${tmp}/out" 2>"${tmp}/err" || code=$?
  [ "${code}" -ne 0 ] || good=0
  for r in 'pass true' "fail sh ${lim}/cmd.sh" "fail sh ${lim}/suite.sh | grep -qx a" "fail sh ${lim}/suite.sh | grep -qx b"; do
    grep -qxF -- "${r}" "${results}" || good=0
  done
  grep -qF "${lim}/cmd.sh" "${tmp}/err" || good=0
  grep -qF "${lim}/suite.sh" "${tmp}/err" || good=0
  ended cmd suite
  expect -n "check: ends a check or shared suite over its limit with its processes and fails naming it" test "${good}" -eq 1
fi

# TERM to check's process group, as an outer limit sends it, ends the running command's processes too, at once even
# when they ignore TERM (deaf).
want "check: a signal ending it ends the running command's processes"
if [ "${on}" -eq 1 ]; then
  slow term >"${lim}/term.sh"
  {
    echo "trap '' TERM"
    slow deaf
  } >"${lim}/deaf.sh"
  good=1
  for n in term deaf; do
    reset "status: working\ncheck: sh ${lim}/${n}.sh\n"
    perl -e 'setpgrp(0, 0); exec @ARGV or die' sh "${hook}" check </dev/null >/dev/null 2>&1 &
    k=$!
    await test -s "${lim}/${n}.pid"
    kill -s TERM -- "-${k}" || good=0
    wait "${k}" 2>/dev/null || true
    ended "${n}"
  done
  expect -n "check: a signal ending it ends the running command's processes" test "${good}" -eq 1
fi

# check all: ci/setup.sh over its limit with slow-setup, area slow with slow-area, area late without; neither file is on
# the merge base. slow and late fail otherwise: an area ended at the limit is not rerun, and a rerun ended there fails.
want "check all: ends ci/setup.sh or an area over its limit and fails naming it"
if [ "${on}" -eq 1 ]; then
  pr_base
  mkdir -p "${proj}/ci"
  echo 'grep -q . && echo quick && echo slow && echo late' >"${proj}/ci/areas.sh"
  {
    echo 'if [ -f slow-setup ]; then'
    slow setup
    echo 'fi'
  } >"${proj}/ci/setup.sh"
  {
    printf '%s\n' "if [ \"\$1\" = --list ]; then printf '%s linux\n' quick slow late; exit 0; fi"
    echo "if [ \"\$1\" = slow ]; then"
    echo 'if [ -f slow-area ]; then'
    slow area
    echo 'fi'
    echo 'exit 1'
    echo 'fi'
    echo "if [ \"\$1\" = late ]; then"
    echo 'if [ ! -f slow-area ]; then'
    slow late
    echo 'fi'
    echo 'exit 1'
    echo 'fi'
  } >"${proj}/ci/check.sh"
  commit areas
  git -C "${proj}" push -q origin HEAD:main
  git -C "${proj}" fetch -q origin main
  : >"${proj}/slow-setup"
  : >"${proj}/slow-area"
  commit slow
  good=1
  code=0
  CHECK_LIMIT=1 sh "${hook}" check all </dev/null >"${tmp}/out" 2>"${tmp}/err" || code=$?
  [ "${code}" -ne 0 ] || good=0
  grep -q '^fail .*ci/setup\.sh' "${results}" || good=0
  grep -qx 'fail sh ci/check.sh slow' "${results}" || good=0
  grep -qx 'pass sh ci/check.sh quick' "${results}" || good=0
  grep -qx 'fail sh ci/check.sh late' "${results}" || good=0
  ! grep -q 'also fails on main' "${tmp}/out" || good=0
  grep -qF 'ci/setup.sh' "${tmp}/err" || good=0
  grep -qF 'ci/check.sh slow' "${tmp}/err" || good=0
  ended setup area late
  expect -n "check all: ends ci/setup.sh or an area over its limit and fails naming it" test "${good}" -eq 1
fi

# check all: a failing area runs once more on the merge base's files. side.txt is main there and build in the working tree.
# area_base AREAS CHECK: pr_base, main also holding stubs ci/areas.sh AREAS, ci/check.sh CHECK, a passing ci/setup.sh and side.txt;
# the build changes side.txt. A stub area logs "AREA SIDE" to area.log.
area_base() {
  pr_base
  mkdir -p "${proj}/ci"
  printf '%s\n' "$1" >"${proj}/ci/areas.sh"
  echo : >"${proj}/ci/setup.sh"
  printf '%s\n' "$2" >"${proj}/ci/check.sh"
  echo main >"${proj}/side.txt"
  commit areas
  git -C "${proj}" push -q origin HEAD:main
  git -C "${proj}" fetch -q origin main
  echo build >"${proj}/side.txt"
  rm -f "${tmp}/area.log"
}
logs="printf '%s %s\n' \"\$1\" \"\$(cat side.txt)\" >>'${tmp}/area.log'"
# main_fails: area broken fails on any files; on main's side.txt it lists git ls-files in base.ls and prints
# target/bin/tool and web/node_modules/x to base.ignored.
main_fails() {
  area_base 'grep -q . && echo broken' "if [ \"\$1\" = --list ]; then echo 'broken linux'; exit 0; fi
${logs}
if [ \"\$(cat side.txt)\" = main ]; then
  git ls-files >'${tmp}/base.ls'
  cat target/bin/tool web/node_modules/x >'${tmp}/base.ignored'
fi
exit 1"
}
want "check all: reruns a failing area once on the merge base and prints also fails on main"
if [ "${on}" -eq 1 ]; then
  main_fails
  # Ignored files, one in a directory main lacks, and a file new in the build.
  printf 'target/\nnode_modules/\n' >>"${proj}/.gitignore"
  mkdir -p "${proj}/target/bin" "${proj}/web/node_modules"
  echo tool >"${proj}/target/bin/tool"
  echo x >"${proj}/web/node_modules/x"
  echo a >"${proj}/web/a.js"
  good=1
  code=0
  sh "${hook}" check all </dev/null >"${tmp}/out" 2>&1 || code=$?
  [ "${code}" -eq 0 ] || good=0
  printf 'broken build\nbroken main\n' | cmp -s - "${tmp}/area.log" || good=0
  git -C "${proj}" ls-tree -r --name-only origin/main | cmp -s - "${tmp}/base.ls" || good=0
  printf 'tool\nx\n' | cmp -s - "${tmp}/base.ignored" || good=0
  grep 'also fails on main' "${tmp}/out" | grep -w broken >/dev/null || good=0
  ! grep -h '^fail ' "${tmp}/out" "${results}" | grep -w broken >/dev/null || good=0
  expect -n "check all: reruns a failing area once on the merge base and prints also fails on main" test "${good}" -eq 1
fi

# old passes on main's side.txt; new, though selected, is not in main's list.
want "check all: an area that passes on the merge base or is new there still fails"
if [ "${on}" -eq 1 ]; then
  area_base 'grep -q . && echo old && echo new' "if [ \"\$1\" = --list ]; then echo 'old linux'; exit 0; fi
${logs}
[ \"\$(cat side.txt)\" = main ]"
  good=1
  code=0
  sh "${hook}" check all </dev/null >"${tmp}/out" 2>&1 || code=$?
  [ "${code}" -ne 0 ] || good=0
  printf 'new build\nold build\nold main\n' >"${tmp}/want"
  LC_ALL=C sort "${tmp}/area.log" | cmp -s "${tmp}/want" - || good=0
  grep -qx 'fail sh ci/check.sh old' "${results}" || good=0
  grep -qx 'fail sh ci/check.sh new' "${results}" || good=0
  ! grep -q 'also fails on main' "${tmp}/out" || good=0
  # With no merge base, nothing reruns.
  main_fails
  git -C "${proj}" checkout -q --orphan alone
  commit alone
  sh "${hook}" check all </dev/null >"${tmp}/out" 2>&1 || true
  grep -qx 'fail sh ci/check.sh broken' "${results}" || good=0
  expect -n "check all: an area that passes on the merge base or is new there still fails" test "${good}" -eq 1
fi

# An area that also fails on main is CI's to judge on the pull request: the gate and stop move on to the review.
want "tool, stop: an area that also fails on main blocks neither a pull request nor a stop"
if [ "${on}" -eq 1 ]; then
  main_fails
  good=1
  sh "${hook}" check all </dev/null >/dev/null 2>&1 || true
  tool_says 0 '' Bash "${create}"
  stop_says 2 'review the current files'
  ! grep -q 'not passing' "${tmp}/out" || good=0
  expect -n "tool, stop: an area that also fails on main blocks neither a pull request nor a stop" test "${good}" -eq 1
fi

# script_base AREA...: pr_base, main also holding ci/check/AREA.sh copied from scripts/AREA.sh for each AREA, an areas.sh
# selecting each for any change, a check.sh listing them and running the script, a passing setup.sh and side.txt; the
# build changes side.txt.
scripts=${tmp}/scripts
mkdir "${scripts}"
script_base() {
  pr_base
  mkdir -p "${proj}/ci/check"
  for a in "$@"; do cp "${scripts}/${a}.sh" "${proj}/ci/check/${a}.sh"; done
  printf '%s\n' "grep -q . && printf '%s\\n' $*" >"${proj}/ci/areas.sh"
  echo : >"${proj}/ci/setup.sh"
  printf '%s\n' "if [ \"\$1\" = --list ]; then printf '%s linux\\n' $*; exit 0; fi" \
    "exec sh \"ci/check/\$1.sh\"" >"${proj}/ci/check.sh"
  echo main >"${proj}/side.txt"
  commit areas
  git -C "${proj}" push -q origin HEAD:main
  git -C "${proj}" fetch -q origin main
  echo build >"${proj}/side.txt"
}

# The same failing tests, one in each output format (hook.test.sh's with another reason), or with none the same failing line
# (continued, starting with a variable), also fail on main; another line (in a loop, under an EXIT trap, with the same text)
# fails, as does the same line where only main fails a test.
cat >"${scripts}/same-tests.sh" <<'END'
#!/bin/sh
# os: linux macos
set -eu
echo 'test core::same_case ... FAILED'
echo '    not ok 3 - node same case'
echo 'FAIL: test_same (tests.test_x.T.test_same)' >&2
echo "FAIL hook same case: exit 1, stderr: $(cat side.txt)"
exit 1
END
cat >"${scripts}/same-step.sh" <<'END'
#!/bin/sh
# os: linux macos
set -eu
g=grep
grep -q . side.txt
"${g}" -q never \
  side.txt
END
cat >"${scripts}/other-step.sh" <<'END'
#!/bin/sh
# os: linux macos
set -eu
trap : EXIT
for f in side.txt; do
  grep -q main "${f}"
  grep -q build "${f}"
done
END
cat >"${scripts}/base-tests.sh" <<'END'
#!/bin/sh
# os: linux macos
set -eu
if grep -q main side.txt; then echo 'test base_only ... FAILED'; fi
grep -q never side.txt
END
cat >"${scripts}/same-text.sh" <<'END'
#!/bin/sh
# os: linux macos
set -eu
if grep -q build side.txt; then
  echo build
  exit 1
fi
if grep -q main side.txt; then
  echo main
  exit 1
fi
END
want "check all: also fails on main only for the same tests or step, and names them"
if [ "${on}" -eq 1 ]; then
  script_base same-tests same-step other-step base-tests same-text
  good=1
  code=0
  sh "${hook}" check all </dev/null >"${tmp}/out" 2>"${tmp}/err" || code=$?
  [ "${code}" -ne 0 ] || good=0
  line=$(grep -E '^also fails on main: sh ci/check\.sh same-tests(: |$)' "${results}") || good=0
  for t in core::same_case 'node same case' test_same 'hook same case'; do
    case ${line} in *"${t}"*) ;; *) good=0 ;; esac
  done
  line=$(grep -E '^also fails on main: sh ci/check\.sh same-step(: |$)' "${results}") || good=0
  case ${line} in *'-q never side.txt'*) ;; *) good=0 ;; esac
  for a in other-step base-tests same-text; do
    grep -Eq "^fail sh ci/check\\.sh ${a}(: |\$)" "${results}" || good=0
    ! grep -q "also fails on main: sh ci/check.sh ${a}" "${tmp}/out" "${results}" || good=0
  done
  expect -n "check all: also fails on main only for the same tests or step, and names them" test "${good}" -eq 1
fi

# A test the branch fails and the merge base does not fails the area, named, though the base fails other tests.
cat >"${scripts}/new-test.sh" <<'END'
#!/bin/sh
# os: linux macos
set -eu
echo 'test case_x ... FAILED'
if grep -q build side.txt; then echo 'test case_y ... FAILED'; else echo 'test case_z ... FAILED'; fi
exit 1
END
want "check all: a test failing only on the branch fails the area and is named"
if [ "${on}" -eq 1 ]; then
  script_base new-test
  good=1
  code=0
  sh "${hook}" check all </dev/null >"${tmp}/out" 2>"${tmp}/err" || code=$?
  [ "${code}" -ne 0 ] || good=0
  line=$(grep -E '^fail sh ci/check\.sh new-test(: |$)' "${results}") || good=0
  case ${line} in *case_y*) ;; *) good=0 ;; esac
  ! grep -q 'also fails on main' "${tmp}/out" "${results}" || good=0
  expect -n "check all: a test failing only on the branch fails the area and is named" test "${good}" -eq 1
fi

# A failed check, with and without declared inputs, and a failed area run again once something outside the tree fixes them.
want "check: a check or area that did not pass runs again with no file changed"
if [ "${on}" -eq 1 ]; then
  area_base 'grep -q . && echo again' "if [ \"\$1\" = --list ]; then echo 'again linux'; exit 0; fi
${logs}
[ -f '${tmp}/again.ok' ]"
  c="test -f ${tmp}/again.flag"
  printf 'check: %s\ncheck: %s # inputs: in.txt\n' "${c}" "${c}" >>"${state}"
  echo a >"${proj}/in.txt"
  good=1
  sh "${hook}" check </dev/null >/dev/null 2>&1 && good=0
  : >"${tmp}/again.flag"
  sh "${hook}" check </dev/null >/dev/null 2>&1 || good=0
  grep -qxF "pass ${c}" "${results}" || good=0
  grep -qxF "pass ${c} # inputs: in.txt" "${results}" || good=0
  sh "${hook}" check all </dev/null >/dev/null 2>&1 || true
  ! grep -qx 'pass sh ci/check.sh again' "${results}" || good=0
  : >"${tmp}/again.ok"
  sh "${hook}" check all </dev/null >/dev/null 2>&1 || good=0
  grep -qx 'pass sh ci/check.sh again' "${results}" || good=0
  expect -n "check: a check or area that did not pass runs again with no file changed" test "${good}" -eq 1
fi

# An area that passed in check all is not run or set up again, nor its script as a lint,
# while no file changed since selects it; its pass counts.
want "check all: keeps the pass of an area no changed file selects and allows the pull request"
if [ "${on}" -eq 1 ]; then
  pr_base
  mkdir -p "${proj}/ci/check" "${proj}/a" "${proj}/b"
  cat >"${proj}/ci/areas.sh" <<'END'
while IFS= read -r p; do
  case ${p} in
    a/*) echo a ;;
    b/*) echo b ;;
    *.sh) echo shell ;;
    *) printf 'a\nb\n' ;;
  esac
done | sort -u
END
  echo "echo \"setup \$*\" >>'${tmp}/area.log'" >"${proj}/ci/setup.sh"
  printf '%s\n' "if [ \"\$1\" = --list ]; then printf '%s linux\\n' a b shell; exit 0; fi" \
    "echo \"\$1\" >>'${tmp}/area.log'" >"${proj}/ci/check.sh"
  echo "echo shell >>'${tmp}/area.log'" >"${proj}/ci/check/shell.sh"
  commit areas
  git -C "${proj}" push -q origin HEAD:main
  git -C "${proj}" fetch -q origin main
  echo 1 >"${proj}/a/f"
  echo 1 >"${proj}/b/f"
  mkdir "${proj}/s"
  echo : >"${proj}/s/x.sh"
  rm -f "${tmp}/area.log"
  good=1
  sh "${hook}" check all </dev/null >/dev/null 2>&1 || good=0
  grep -qx a "${tmp}/area.log" || good=0
  grep -qx shell "${tmp}/area.log" || good=0
  echo 2 >>"${proj}/b/f"
  rm -f "${tmp}/area.log"
  sh "${hook}" check all </dev/null >/dev/null 2>&1 || good=0
  ! grep -qw a "${tmp}/area.log" || good=0
  grep -qx b "${tmp}/area.log" || good=0
  ! grep -qx shell "${tmp}/area.log" || good=0
  grep -qx 'pass sh ci/check.sh a' "${results}" || good=0
  grep -qx 'pass sh ci/check.sh b' "${results}" || good=0
  grep -qx 'pass sh ci/check/shell.sh' "${results}" || good=0
  tool_says 0 '' Bash "${create}"
  expect -n "check all: keeps the pass of an area no changed file selects and allows the pull request" test "${good}" -eq 1
fi

# reviewed after start or next: refused, naming check all, until a check all fails nothing but an area failing on main.
# review_refused: good=0 unless reviewed exits non-zero naming check all and records no review.
review_refused() {
  code=0
  sh "${hook}" reviewed </dev/null >"${tmp}/out" 2>&1 || code=$?
  [ "${code}" -ne 0 ] || good=0
  grep -q 'check all' "${tmp}/out" || good=0
  [ ! -e "${dir}/reviewed" ] || good=0
}
# review_taken: good=0 unless reviewed, after a finished unneeded run, exits 0 and records the current files.
review_taken() {
  sh "${hook}" unneeded true </dev/null >/dev/null 2>&1 || true
  code=0
  sh "${hook}" reviewed </dev/null >/dev/null 2>&1 || code=$?
  [ "${code}" -eq 0 ] || good=0
  sh "${hook}" tree </dev/null | cmp -s - "${dir}/reviewed" || good=0
}
# Start and next need no tracked change and switch to main's commit; the build then changes side.txt.
want "reviewed: refuses naming check all after start or next until a check all passes"
if [ "${on}" -eq 1 ]; then
  main_fails
  pg commit -qam build
  printf 'check: test -f %s\n' "${tmp}/review.ok" >>"${state}"
  gh_says 'false\n' 0 ''
  good=1
  sh "${hook}" start 82 </dev/null >/dev/null 2>&1 || good=0
  echo build >"${proj}/side.txt"
  review_refused
  sh "${hook}" check all </dev/null >/dev/null 2>&1 && good=0
  review_refused
  : >"${tmp}/review.ok"
  sh "${hook}" check all </dev/null >/dev/null 2>&1 || good=0
  review_taken
  gh_says '5 false\n' 0 ''
  pg commit -qam build
  sh "${hook}" next </dev/null >/dev/null 2>&1 || good=0
  echo build >"${proj}/side.txt"
  review_refused
  sh "${hook}" check all </dev/null >/dev/null 2>&1 || good=0
  review_taken
  expect -n "reviewed: refuses naming check all after start or next until a check all passes" test "${good}" -eq 1
fi

# Unneeded: lines the branch adds that the tests pass without.
u=${tmp}/u
mkdir "${u}"
# unneeded ARG...: run unneeded with ARGs; stdout in out, stderr in err; sets code.
unneeded() {
  code=0
  sh "${hook}" unneeded "$@" </dev/null >"${tmp}/out" 2>"${tmp}/err" || code=$?
}
# printed WANT_PRINTF: good=0 unless stdout holds exactly those lines, in any order.
printed() {
  printf %b "$1" >"${tmp}/want"
  LC_ALL=C sort "${tmp}/out" | cmp -s "${tmp}/want" - || good=0
}
# worktree: index, status, every file but the build's own and its content and execute bit.
worktree() {
  git -C "${proj}" ls-files -s
  git -C "${proj}" status --porcelain -uall
  (
    cd "${proj}"
    find . \( -path ./.git -o -path ./.claude/build \) -prune -o -type f -exec cksum {} + | LC_ALL=C sort
    find . \( -path ./.git -o -path ./.claude/build \) -prune -o -type f -perm -100 -print | LC_ALL=C sort
  )
}

# Committed, uncommitted and untracked lines count.
want "unneeded prints each line the tests pass without and fails"
if [ "${on}" -eq 1 ]; then
  pr_base
  printf 'keep1\nextra1\n' >"${proj}/lib.txt"
  commit lib
  printf 'keep2\nextra2\n' >>"${proj}/lib.txt"
  echo extra >"${proj}/new.txt"
  rm -rf "${dir}"
  # A mkdir succeeding on an existing directory (uutils can) must not let two workers judge one line.
  mkdir -p "${u}/lax"
  m=$(command -v mkdir)
  printf '#!/bin/sh\nexec '\''%s'\'' -p "$@"\n' "${m}" >"${u}/lax/mkdir"
  chmod +x "${u}/lax/mkdir"
  code=0
  PATH="${u}/lax:${PATH}" sh "${hook}" unneeded "[ \"\${CARGO_TARGET_DIR}\" = \"\${PWD}/target\" ] && mkdir -p \"\${CARGO_TARGET_DIR}\" && test -d target && grep -qx keep1 lib.txt && grep -qx keep2 lib.txt" \
    </dev/null >"${tmp}/out" 2>"${tmp}/err" || code=$?
  good=1
  [ "${code}" -ne 0 ] || good=0
  printed 'lib.txt:2: extra1\nlib.txt:4: extra2\nnew.txt:1: extra\n'
  expect -n "unneeded prints each line the tests pass without and fails" test "${good}" -eq 1
fi

want "unneeded passes when every line is needed"
if [ "${on}" -eq 1 ]; then
  pr_base
  printf 'keep1\nkeep2\n' >"${proj}/lib.txt"
  commit lib
  : >"${u}/runs"
  unneeded "echo >>\"${u}/runs\"; grep -qx keep1 lib.txt && grep -qx keep2 lib.txt" x
  good=1
  [ "${code}" -eq 0 ] || good=0
  unneeded "echo >>\"${u}/runs\"; grep -qx keep1 lib.txt && grep -qx keep2 lib.txt"
  [ "${code}" -eq 0 ] || good=0
  [ ! -s "${tmp}/out" ] || good=0
  printf '\n\n\n' | cmp -s - "${u}/runs" || good=0
  unneeded false
  [ "${code}" -eq 0 ] && { [ -s "${tmp}/out" ] || [ -s "${tmp}/err" ]; } || good=0
  # With a line to try, a command failing on the unchanged files fails.
  echo extra >>"${proj}/lib.txt"
  unneeded false
  [ "${code}" -eq 1 ] && [ ! -s "${tmp}/out" ] || good=0
  git -C "${proj}" update-ref -d refs/remotes/origin/main
  unneeded true
  [ "${code}" -ne 0 ] || good=0
  expect -n "unneeded passes when every line is needed" test "${good}" -eq 1
fi

# Every added line is unneeded; only the code ones outside test files are tried.
want "unneeded skips blank, comment, test and Markdown lines"
if [ "${on}" -eq 1 ]; then
  pr_base
  printf 'keep\n\n \t\n#c\n  # c\n\t// c\n /* c\nv=1 # set\n#[x]\n' >"${proj}/lib.txt"
  mkdir -p "${proj}/src" "${proj}/contests"
  echo x >"${proj}/src/test_x.py"
  echo x >"${proj}/src/a.test.js"
  echo x >>"${proj}/core/tests/a.rs"
  echo x >>"${proj}/tests/b.txt"
  echo x >>"${proj}/README.md"
  echo x >"${proj}/a b.md"
  echo x >"${proj}/contests/c.txt"
  ln -s contests/c.txt "${proj}/link"
  commit skip
  unneeded 'grep -qx keep lib.txt'
  good=1
  [ "${code}" -ne 0 ] || good=0
  printed 'contests/c.txt:1: x\nlib.txt:8: v=1 # set\nlib.txt:9: #[x]\n'
  expect -n "unneeded skips blank, comment, test and Markdown lines" test "${good}" -eq 1
fi

# An executable file, staged and unstaged edits to one file, and an untracked file.
want "unneeded restores the tree"
if [ "${on}" -eq 1 ]; then
  pr_base
  printf 'keep\n' >"${proj}/lib.txt"
  printf 'a\n' >"${proj}/run.sh"
  chmod +x "${proj}/run.sh"
  commit lib
  echo b >>"${proj}/run.sh"
  echo s >"${proj}/staged.txt"
  git -C "${proj}" add staged.txt
  echo t >>"${proj}/staged.txt"
  echo u >"${proj}/u.txt"
  worktree >"${tmp}/before"
  unneeded 'grep -qx keep lib.txt'
  good=1
  [ "${code}" -ne 0 ] || good=0
  grep -qxF 'run.sh:2: b' "${tmp}/out" || good=0
  worktree >"${tmp}/after"
  cmp -s "${tmp}/before" "${tmp}/after" || good=0
  expect -n "unneeded restores the tree" test "${good}" -eq 1
fi

# perl -e "${dfl}" CMD...: run CMD with the signals at their default action. A shell cannot trap one ignored at its start (POSIX trap), as CI ignores INT.
dfl='@SIG{qw(HUP INT PIPE TERM)} = ("DEFAULT") x 4; exec @ARGV or die'
# Once extra is removed, the test command signals the hook (unneeded.pid) and fails after 5 seconds.
want "unneeded restores the tree when interrupted"
if [ "${on}" -eq 1 ]; then
  pr_base
  printf 'keep\nextra\n' >"${proj}/lib.txt"
  commit lib
  worktree >"${tmp}/before"
  good=1
  for sig in HUP INT PIPE TERM; do
    rm -f "${u}/pid"
    code=0
    perl -e "${dfl}" sh "${hook}" unneeded "if ! grep -qx extra lib.txt; then echo \$\$ >\"${u}/pid\"; kill -s ${sig} \"\$(cat '${dir}/unneeded.pid')\"; sleep 5; exit 1; fi" \
      </dev/null >/dev/null 2>&1 || code=$?
    [ "${code}" -gt 128 ] || good=0
    [ -s "${u}/pid" ] && ! xargs kill -0 <"${u}/pid" 2>/dev/null || good=0
    worktree >"${tmp}/after"
    cmp -s "${tmp}/before" "${tmp}/after" || good=0
    # The hook's TERM to the test command answers, after a pause the hook waits out, with a second signal.
    rm -f "${u}/termed"
    code=0
    perl -e "${dfl}" sh "${hook}" unneeded "if ! grep -qx extra lib.txt; then h=\$(cat '${dir}/unneeded.pid'); trap 'sleep 0.5; : >\"${u}/termed\"; kill -s ${sig} \$h; exit 1' TERM; kill -s ${sig} \$h; sleep 5 & wait; fi" \
      </dev/null >/dev/null 2>&1 || code=$?
    [ "${code}" -gt 128 ] && [ -e "${u}/termed" ] || good=0
    worktree >"${tmp}/after"
    cmp -s "${tmp}/before" "${tmp}/after" || good=0
  done
  expect -n "unneeded restores the tree when interrupted" test "${good}" -eq 1
fi

# A UTF-8 locale meets Latin-1 bytes and a non-ASCII name; every line is still tried, through to the last file.
want "unneeded: non-UTF-8 text file"
if [ "${on}" -eq 1 ]; then
  pr_base
  printf 'caf\351 x\n' >"${proj}/latin.txt"
  echo y >"${proj}/café.txt"
  echo last >"${proj}/z.txt"
  commit latin
  code=0
  LC_ALL=en_US.UTF-8 sh "${hook}" unneeded true </dev/null >"${tmp}/out" 2>/dev/null || code=$?
  good=1
  [ "${code}" -eq 1 ] || good=0
  printed 'caf\0303\0251.txt:1: y\nlatin.txt:1: caf\0351 x\nz.txt:1: last\n'
  expect -n "unneeded: non-UTF-8 text file" test "${good}" -eq 1
fi

# Only lib.txt's real and diff header text and b.txt's second moved2 are tried: the rest is binary, generated, vendored,
# a licence or moved unchanged within the diff, one added line per removed one.
want "unneeded: skips binary, json, Cargo.lock, supply-chain, LICENSES and moved lines"
if [ "${on}" -eq 1 ]; then
  pr_base
  printf 'moved1\nstay\n' >"${proj}/lib.txt"
  printf 'moved2\nother\n' >"${proj}/a.txt"
  commit main-lines
  git -C "${proj}" push -q origin HEAD:main
  git -C "${proj}" fetch -q origin main
  printf 'stay\nreal\nmoved1\n-- a/lib.txt\n' >"${proj}/lib.txt"
  printf 'other\n' >"${proj}/a.txt"
  printf 'moved2\nmoved2\n' >"${proj}/b.txt"
  printf 'bin\000ary\nbin\n' >"${proj}/bin.dat"
  echo '{"a": 1}' >"${proj}/x.json"
  echo 'name = "x"' >"${proj}/Cargo.lock"
  mkdir -p "${proj}/supply-chain" "${proj}/LICENSES"
  echo 'audit = 1' >"${proj}/supply-chain/audits.toml"
  echo 'MIT text' >"${proj}/LICENSES/MIT.txt"
  commit skip
  : >"${u}/runs"
  unneeded "echo >>\"${u}/runs\""
  good=1
  printed 'b.txt:2: moved2\nlib.txt:2: real\nlib.txt:4: -- a/lib.txt\n'
  runs_are "${u}/runs" 4
  expect -n "unneeded: skips binary, json, Cargo.lock, supply-chain, LICENSES and moved lines" test "${good}" -eq 1
fi

# While the test command waits on u/go, the working tree is as before and check records what it did before.
want "unneeded: leaves git status, the working tree and a concurrent check alone"
if [ "${on}" -eq 1 ]; then
  pr_base
  printf 'keep\nextra\n' >"${proj}/lib.txt"
  commit lib
  echo 'check: grep -qx extra lib.txt' >>"${state}"
  good=1
  sh "${hook}" check >/dev/null 2>&1 || good=0
  grep -E '^(pass|fail|tree) ' "${results}" >"${tmp}/want" || good=0
  worktree >"${tmp}/before"
  rm -f "${u}/started" "${u}/go"
  sh "${hook}" unneeded "if ! grep -qx extra lib.txt; then : >\"${u}/started\"; w=0
  while [ ! -e \"${u}/go\" ] && [ \$w -lt 100 ]; do sleep 0.1; w=\$((w + 1)); done; fi" </dev/null >/dev/null 2>&1 &
  k=$!
  await test -e "${u}/started"
  worktree >"${tmp}/during"
  cmp -s "${tmp}/before" "${tmp}/during" || good=0
  sh "${hook}" check >/dev/null 2>&1 || good=0
  grep -E '^(pass|fail|tree) ' "${results}" >"${tmp}/got" || good=0
  cmp -s "${tmp}/want" "${tmp}/got" || good=0
  : >"${u}/go"
  wait "${k}" || true
  expect -n "unneeded: leaves git status, the working tree and a concurrent check alone" test "${good}" -eq 1
fi

# Shell code: true once the process that file $1 names has ended.
gone="! xargs kill -0 <\"\$1\" 2>/dev/null"

# Over the limit, the test command's child that ignores TERM (u/deaf) ends too.
want "unneeded: a line over the time limit is needed and the run goes on"
if [ "${on}" -eq 1 ]; then
  pr_base
  printf 'a\nslow\nc\n' >"${proj}/lib.txt"
  commit lib
  rm -f "${u}/deaf"
  code=0
  UNNEEDED_LIMIT=1 sh "${hook}" unneeded "grep -qx slow lib.txt || { (trap '' TERM; exec sleep 30) & echo \$! >\"${u}/deaf\"; wait; }" \
    </dev/null >"${tmp}/out" 2>"${tmp}/err" || code=$?
  good=1
  printed 'lib.txt:1: a\nlib.txt:3: c\n'
  [ ! -s "${tmp}/err" ] || good=0
  await sh -c "${gone}" _ "${u}/deaf"
  xargs kill -s KILL <"${u}/deaf" 2>/dev/null || true
  expect -n "unneeded: a line over the time limit is needed and the run goes on" test "${good}" -eq 1
fi

# The hook leads a process group that also holds an unrelated sleep (u/other); TERM to its recorded PID
# ends the test command (u/cmd) and its children (u/child, u/deaf ignoring TERM), not that sleep.
want "unneeded: stopping by recorded PID ends only its commands"
if [ "${on}" -eq 1 ]; then
  pr_base
  printf 'keep\nextra\n' >"${proj}/lib.txt"
  commit lib
  rm -f "${u}/cmd" "${u}/child" "${u}/deaf" "${u}/other"
  perl -e 'setpgrp(0, 0); exec @ARGV or die' sh -c "sleep 30 & echo \$! >\"\$1\"; exec sh \"\$2\" unneeded \"\$3\"" _ "${u}/other" "${hook}" \
    "if ! grep -qx extra lib.txt; then sleep 30 & echo \$! >\"${u}/child\"; (trap '' TERM; exec sleep 30) & echo \$! >\"${u}/deaf\"
    echo \$\$ >\"${u}/cmd\"; wait; fi" \
    </dev/null >/dev/null 2>&1 &
  k=$!
  good=1
  await test -s "${u}/cmd"
  p=$(cat "${dir}/unneeded.pid" 2>/dev/null) || p=
  if [ -n "${p}" ]; then
    kill -TERM "${p}" || good=0
    await sh -c "${gone}" _ "${u}/cmd"
    await sh -c "${gone}" _ "${u}/child"
    await sh -c "${gone}" _ "${u}/deaf"
  else
    good=0
  fi
  xargs kill -0 <"${u}/other" 2>/dev/null || good=0
  kill "${k}" 2>/dev/null || true
  for f in child deaf other; do xargs kill -s KILL <"${u}/${f}" 2>/dev/null || true; done
  wait "${k}" 2>/dev/null || true
  expect -n "unneeded: stopping by recorded PID ends only its commands" test "${good}" -eq 1
fi

# A rerun tries b, recorded unneeded, C, changed since, and the added second a; not the first a, recorded needed.
want "unneeded: a rerun tries only lines changed since"
if [ "${on}" -eq 1 ]; then
  pr_base
  printf 'a\nb\nc\n' >"${proj}/lib.txt"
  commit lib
  cmd="paste -s -d , lib.txt >>\"${u}/seen\"; grep -qx a lib.txt"
  : >"${u}/seen"
  unneeded "${cmd}"
  good=1
  printed 'lib.txt:2: b\nlib.txt:3: c\n'
  printf 'a\nb\nC\na\n' >"${proj}/lib.txt"
  : >"${u}/seen"
  unneeded "${cmd}"
  [ "${code}" -eq 1 ] || good=0
  printed 'lib.txt:2: b\nlib.txt:3: C\nlib.txt:4: a\n'
  printf 'a,b,C,a\na,C,a\na,b,a\na,b,C\n' | LC_ALL=C sort >"${tmp}/want"
  LC_ALL=C sort "${u}/seen" | cmp -s "${tmp}/want" - || good=0
  # Unchanged: the first a, needed, and the second, not, keep their verdicts.
  : >"${u}/seen"
  unneeded "${cmd}"
  printed 'lib.txt:2: b\nlib.txt:3: C\nlib.txt:4: a\n'
  [ ! -s "${u}/seen" ] || good=0
  expect -n "unneeded: a rerun tries only lines changed since" test "${good}" -eq 1
fi

# A Markdown-only diff: no line to try, so the failing command never runs.
want "unneeded: with no line to try says so, exits 0 and never runs the command"
if [ "${on}" -eq 1 ]; then
  pr_base
  echo more >>"${proj}/README.md"
  commit docs
  : >"${u}/runs"
  unneeded "echo >>\"${u}/runs\"; false"
  good=1
  [ "${code}" -eq 0 ] && { [ -s "${tmp}/out" ] || [ -s "${tmp}/err" ]; } || good=0
  runs_are "${u}/runs" 0
  expect -n "unneeded: with no line to try says so, exits 0 and never runs the command" test "${good}" -eq 1
fi

# Paths after the command: b.txt is outside a.txt and sub.
want "unneeded: tries no line outside the paths given"
if [ "${on}" -eq 1 ]; then
  pr_base
  mkdir "${proj}/sub"
  echo a >"${proj}/a.txt"
  echo b >"${proj}/b.txt"
  echo c >"${proj}/sub/c.txt"
  commit paths
  unneeded true a.txt sub
  good=1
  [ "${code}" -eq 1 ] || good=0
  printed 'a.txt:1: a\nsub/c.txt:1: c\n'
  expect -n "unneeded: tries no line outside the paths given" test "${good}" -eq 1
fi

want "unneeded: tries no line in a .pyi file or under core/data/"
if [ "${on}" -eq 1 ]; then
  pr_base
  mkdir -p "${proj}/pkg" "${proj}/core/data/sub"
  echo 'def f() -> int: ...' >"${proj}/pkg/x.pyi"
  echo 'v = 1' >"${proj}/pkg/x.py"
  echo 'w 1' >"${proj}/core/data/w.txt"
  echo 'w 2' >"${proj}/core/data/sub/w.txt"
  commit stubs
  unneeded true
  good=1
  printed 'pkg/x.py:1: v = 1\n'
  expect -n "unneeded: tries no line in a .pyi file or under core/data/" test "${good}" -eq 1
fi

# keep is needed, extra && more and fn a() are not; then only Markdown and comment lines change; then a rename, which
# counts, and a comment in the renamed one-line file, which does not; then a code file renamed to Markdown, which counts.
want "unneeded: after only Markdown and comment changes judges no line again and reprints the unneeded ones"
if [ "${on}" -eq 1 ]; then
  pr_base
  printf 'keep\nextra && more\n# c1\n' >"${proj}/lib.txt"
  printf 'fn a() {}\n// note\n' >"${proj}/x.rs"
  commit lib
  cmd="echo >>\"${u}/runs\"; grep -qx keep lib.txt"
  unneeded "${cmd}"
  first=${code}
  good=1
  printed 'lib.txt:2: extra && more\nx.rs:1: fn a() {}\n'
  echo more >>"${proj}/README.md"
  printf 'keep\nextra && more\n# c2\n  # c3\n' >"${proj}/lib.txt"
  printf 'fn a() {}\n// other\n/* c */\n' >"${proj}/x.rs"
  : >"${u}/runs"
  unneeded "${cmd}"
  [ "${code}" -eq "${first}" ] || good=0
  printed 'lib.txt:2: extra && more\nx.rs:1: fn a() {}\n'
  runs_are "${u}/runs" 0
  git -C "${proj}" mv .claude/mods/typecheck.sh tests/c.txt
  : >"${u}/runs"
  unneeded "${cmd}"
  [ -s "${u}/runs" ] || good=0
  echo '# c' >>"${proj}/tests/c.txt"
  : >"${u}/runs"
  unneeded "${cmd}"
  printed 'lib.txt:2: extra && more\nx.rs:1: fn a() {}\n'
  runs_are "${u}/runs" 0
  git -C "${proj}" mv core/tests/a.rs core/tests/a.md
  : >"${u}/runs"
  unneeded "${cmd}"
  [ -s "${u}/runs" ] || good=0
  expect -n "unneeded: after only Markdown and comment changes judges no line again and reprints the unneeded ones" test "${good}" -eq 1
fi

# An unchanged rerun runs nothing; a changed /// or //! line or a moved code line runs the command again.
want "unneeded: runs the command again after a Rust doc comment changes"
if [ "${on}" -eq 1 ]; then
  pr_base
  printf '//! crate\n/// doc\nfn a() {}\n' >"${proj}/x.rs"
  printf 'a\nc\nb\n' >"${proj}/core/tests/a.rs"
  commit doc
  unneeded "echo >>\"${u}/runs\""
  good=1
  for doc in '//! crate\n/// doc2\nfn a() {}\n' '//! crate2\n/// doc2\nfn a() {}\n'; do
    : >"${u}/runs"
    unneeded "echo >>\"${u}/runs\""
    runs_are "${u}/runs" 0
    printf %b "${doc}" >"${proj}/x.rs"
    unneeded "echo >>\"${u}/runs\""
    [ -s "${u}/runs" ] || good=0
  done
  printf 'c\na\nb\n' >"${proj}/core/tests/a.rs"
  : >"${u}/runs"
  unneeded "echo >>\"${u}/runs\""
  [ -s "${u}/runs" ] || good=0
  expect -n "unneeded: runs the command again after a Rust doc comment changes" test "${good}" -eq 1
fi

# A changed binary file: extra is tried again, keep, recorded needed, is not. So too after a mode change made with a
# comment edit, and with another command on unchanged files.
want "unneeded: runs the command again after a binary file changes"
if [ "${on}" -eq 1 ]; then
  pr_base
  printf 'keep\nextra\n' >"${proj}/lib.txt"
  printf 'a\000\n' >"${proj}/bin.dat"
  commit bin
  cmd="echo >>\"${u}/runs\"; grep -qx keep lib.txt"
  unneeded "${cmd}"
  printf 'b\000\n' >"${proj}/bin.dat"
  : >"${u}/runs"
  unneeded "${cmd}"
  good=1
  printed 'lib.txt:2: extra\n'
  runs_are "${u}/runs" 2
  chmod +x "${proj}/lib.txt"
  echo '# c' >>"${proj}/lib.txt"
  for c in "${cmd}" "${cmd}; :"; do
    : >"${u}/runs"
    unneeded "${c}"
    printed 'lib.txt:2: extra\n'
    runs_are "${u}/runs" 2
  done
  expect -n "unneeded: runs the command again after a binary file changes" test "${good}" -eq 1
fi

# reviews: run reviewed, through a mktemp that adds each path it makes to u/made; sets code, its output in out.
mkdir "${u}/mk"
m=$(command -v mktemp)
cat >"${u}/mk/mktemp" <<END
#!/bin/sh
p=\$('${m}' "\$@") || exit 1
echo "\${p}" >>'${u}/made'
echo "\${p}"
END
chmod +x "${u}/mk/mktemp"
reviews() {
  code=0
  PATH="${u}/mk:${PATH}" sh "${hook}" reviewed </dev/null >"${tmp}/out" 2>&1 || code=$?
}
# recorded 1|0: good=0 unless a review of the current files is recorded (1) or not (0).
recorded() {
  tw=$(sh "${hook}" tree)
  rec=0
  if grep -qxF "${tw}" "${dir}/reviewed" 2>/dev/null; then rec=1; fi
  [ "${rec}" -eq "$1" ] || good=0
}

want "reviewed: fails until unneeded has finished on the current code"
if [ "${on}" -eq 1 ]; then
  pr_base
  printf 'keep\nextra\n' >"${proj}/lib.txt"
  commit lib
  : >"${u}/made"
  reviews
  good=1
  [ "${code}" -ne 0 ] || good=0
  grep -qF 'hook.sh unneeded' "${tmp}/out" || good=0
  recorded 0
  unneeded true nothing
  reviews
  [ "${code}" -ne 0 ] || good=0
  unneeded 'grep -qx keep lib.txt'
  [ "${code}" -eq 1 ] || good=0
  reviews
  [ "${code}" -eq 0 ] || good=0
  recorded 1
  echo more >>"${proj}/lib.txt"
  reviews
  [ "${code}" -ne 0 ] || good=0
  recorded 0
  unneeded 'grep -qx keep lib.txt'
  reviews
  [ "${code}" -eq 0 ] || good=0
  # Another command's run keeps it; a new merge base needs a new run.
  unneeded true nothing
  reviews
  [ "${code}" -eq 0 ] || good=0
  main_moves other.txt
  git -C "${proj}" fetch -q origin main
  git -C "${proj}" -c user.name=t -c user.email=t@t merge -q --no-edit origin/main
  reviews
  [ "${code}" -ne 0 ] || good=0
  unneeded 'grep -qx keep lib.txt'
  reviews
  [ "${code}" -eq 0 ] || good=0
  echo 'v=1' >"${proj}/new.txt"
  reviews
  [ "${code}" -ne 0 ] || good=0
  # The printed lines removed, a rerun finishes.
  printf 'keep\n' >"${proj}/lib.txt"
  rm "${proj}/new.txt"
  unneeded 'grep -qx keep lib.txt'
  reviews
  [ "${code}" -eq 0 ] || good=0
  git -C "${proj}" update-ref -d refs/remotes/origin/main
  reviews
  [ "${code}" -ne 0 ] || good=0
  # Every exit leaves no temporary file.
  [ -s "${u}/made" ] || good=0
  while IFS= read -r p; do [ ! -e "${p}" ] || good=0; done <"${u}/made"
  expect -n "reviewed: fails until unneeded has finished on the current code" test "${good}" -eq 1
fi

# hold: wait until the hook stops it or u/ended exists, at most 60 s, however slow the hook is under load; at 60 s, u/capped.
hold="w=0; until [ -e '${u}/ended' ] || [ \$w -ge 600 ]; do sleep 0.1; w=\$((w + 1)); done; [ -e '${u}/ended' ] || : >'${u}/capped'"
# waitfor FILE: until FILE exists; at 60 s the case fails.
waitfor() {
  w=0
  until [ -e "$1" ]; do
    if [ "${w}" -ge 600 ]; then
      good=0
      return
    fi
    sleep 0.1
    w=$((w + 1))
  done
}
# u/napping PID: exit 0 if PID sleeps (ps state S, or I: macOS, over 20 s) or is gone, 1 if not, 2 if the probe fails. Where ps cannot
# run (setuid: not under CI's macOS sandbox), on macOS if none of its threads runs (proc_info, PROC_PIDTASKINFO's pti_numrunning; the
# system perl, as Homebrew's lacks syscall), gone on ESRCH; elsewhere the probe fails.
cat >"${u}/napping" <<'END'
s=$(ps -o stat= -p "$1" 2>/dev/null) && case ${s} in [SI]*) exit 0 ;; *) exit 1 ;; esac
case $? in 126 | 127) [ "$(uname)" = Darwin ] || exit 2 ;; *) exit 0 ;; esac
exec /usr/bin/perl -e '$b = "\0" x 96; $r = syscall(336, 2, $ARGV[0] + 0, 4, 0, $b, 96);
exit($r >= 0 ? (unpack("L", substr($b, 88, 4)) ? 1 : 0) : $! == 3 ? 0 : 2)' "$1"
END
# asleep PID: until PID sleeps or is gone; if the probe fails or at 60 s, the case fails. Once the case has failed, returns at once.
asleep() {
  [ "${good}" -eq 1 ] || return 0
  w=0
  until sh "${u}/napping" "$1"; do
    if [ $? -ne 1 ] || [ "${w}" -ge 600 ]; then
      good=0
      return
    fi
    sleep 0.1
    w=$((w + 1))
  done
}
# Each trial TERMs the hook before any line is judged: all 7 are left untried.
want "unneeded: a run ended early does not count and prints the lines left untried"
if [ "${on}" -eq 1 ]; then
  pr_base
  printf 'l1\nl2\nl3\nl4\nl5\nl6\nl7\n' >"${proj}/lib.txt"
  commit lib
  rm -f "${u}/ended" "${u}/capped"
  code=0
  perl -e "${dfl}" sh "${hook}" unneeded "[ \"\$(grep -c . lib.txt)\" -eq 7 ] || { kill -s TERM \"\$(cat '${dir}/unneeded.pid')\"; ${hold}; exit 1; }" \
    </dev/null >"${tmp}/out" 2>"${tmp}/err" || code=$?
  : >"${u}/ended"
  good=1
  [ "${code}" -gt 128 ] && [ ! -e "${dir}/unneeded.pid" ] || good=0
  grep -Eq '(^|[^0-9])7([^0-9]|$)' "${tmp}/out" "${tmp}/err" || good=0
  reviews
  [ "${code}" -ne 0 ] || good=0
  # A TERM, then a pause, as perl starts the script beginning with at: as the lines are picked, as the first trial starts (before
  # its process group exists) and as the lines are read (all 3 left untried).
  pr_base
  printf 'a && b\nc\nd\n' >"${proj}/lib.sh"
  commit lib
  mkdir -p "${u}/perl"
  p=$(command -v perl)
  cat >"${u}/perl/perl" <<END
#!/bin/sh
case "\$2" in "\${at}"*) kill -s TERM "\$(cat '${dir}/unneeded.pid')"; sleep 1 ;; esac
exec '${p}' "\$@"
END
  chmod +x "${u}/perl/perl"
  for at in 'sub docs' setpgrp 'my ('; do
    code=0
    at=${at} PATH="${u}/perl:${PATH}" perl -e "${dfl}" sh "${hook}" unneeded true </dev/null >"${tmp}/out" 2>"${tmp}/err" || code=$?
    [ "${code}" -gt 128 ] && [ ! -e "${dir}/unneeded.pid" ] || good=0
  done
  grep -Eq '(^|[^0-9])3([^0-9]|$)' "${tmp}/out" "${tmp}/err" || good=0
  # A line its copy lacks (export-ignore) is left untried and fails the run; the one worker (getconf stub) goes on to keep.
  pr_base
  printf 'keep\n' >"${proj}/lib.txt"
  echo g >"${proj}/gone.txt"
  commit lib
  echo 'gone.txt export-ignore' >>"${proj}/.git/info/attributes"
  mkdir -p "${u}/one"
  printf '#!/bin/sh\necho 1\n' >"${u}/one/getconf"
  chmod +x "${u}/one/getconf"
  : >"${u}/runs"
  code=0
  PATH="${u}/one:${PATH}" sh "${hook}" unneeded "echo >>\"${u}/runs\"; grep -qx keep lib.txt" </dev/null >"${tmp}/out" 2>"${tmp}/err" || code=$?
  [ "${code}" -eq 1 ] && [ ! -s "${tmp}/out" ] || good=0
  runs_are "${u}/runs" 2
  grep -Eq '(^|[^0-9])1([^0-9]|$)' "${tmp}/err" || good=0
  reviews
  [ "${code}" -ne 0 ] || good=0
  # Verdicts reach the record as found: without b, the command waits for a's.
  pr_base
  printf 'a\nb\n' >"${proj}/lib.txt"
  commit lib
  a="grep -q '^needed.lib.txt.a\$' '${dir}/unneeded'"
  unneeded "grep -qx b lib.txt || { w=0; until ${a} || [ \$w -ge 600 ]; do sleep 0.1; w=\$((w + 1)); done; ! ${a}; } && grep -qx a lib.txt"
  [ "${code}" -eq 0 ] && [ ! -s "${tmp}/out" ] || good=0
  # Ended between a line's operands, stderr closed: it cleans up; the rerun prints the operand found once.
  pr_base
  printf 'x && y\n' >"${proj}/lib.txt"
  commit lib
  rm -f "${u}/once" "${u}/ended"
  cmd="grep -q y lib.txt || { grep -q x lib.txt && [ ! -e '${u}/once' ] && : >'${u}/once' && kill -s TERM \"\$(cat '${dir}/unneeded.pid')\" && { ${hold}; }; exit 1; }"
  code=0
  perl -e "${dfl}" sh "${hook}" unneeded "${cmd}" </dev/null >/dev/null 2>&- || code=$?
  : >"${u}/ended"
  [ "${code}" -gt 128 ] && [ ! -e "${dir}/unneeded.pid" ] || good=0
  unneeded "${cmd}"
  printed 'lib.txt:1: operand x: x && y\n'
  # Started with TERM ignored, the worker outlives finish's TERM; a later HUP kills its trial, which then records nothing.
  pr_base
  printf 'l1\n' >"${proj}/lib.txt"
  commit lib
  rm -f "${u}/started"
  perl -e '@SIG{qw(HUP INT PIPE)} = ("DEFAULT") x 3; $SIG{TERM} = "IGNORE"; exec @ARGV or die' sh "${hook}" unneeded \
    "grep -qx l1 lib.txt || { : >'${u}/started'; sleep 30; exit 1; }" </dev/null >"${tmp}/out" 2>"${tmp}/err" &
  h=$!
  waitfor "${u}/started"
  p=$(cat "${dir}/unneeded.pid" 2>/dev/null) || p=
  w=0
  while [ -e "${dir}/unneeded.pid" ] && [ "${w}" -lt 300 ]; do
    kill -s HUP "${p}" 2>/dev/null || true
    sleep 0.2
    w=$((w + 1))
  done
  code=0
  wait "${h}" || code=$?
  [ "${code}" -eq 129 ] && [ ! -e "${dir}/unneeded.pid" ] && ! grep -q '^needed' "${dir}/unneeded" || good=0
  grep -Eq '(^|[^0-9])1([^0-9]|$)' "${tmp}/err" || good=0
  # A trial outlasts end's TERM; once its worker waits on it, a second TERM: stop kills it, and stderr holds only the count.
  rm -f "${u}/started" "${u}/termed"
  perl -e "${dfl}" sh "${hook}" unneeded "grep -qx l1 lib.txt || { trap 'until sh \"${u}/napping\" \$PPID; do [ \$? -eq 1 ] || { : >\"${u}/capped\"; break; }; sleep 0.1; done; \
  : >\"${u}/termed\"' TERM; (trap '' TERM; exec sleep 30) & : >'${u}/started'; wait \$!; wait \$!; exit 1; }" </dev/null >"${tmp}/out" 2>"${tmp}/err" &
  h=$!
  waitfor "${u}/started"
  p=$(cat "${dir}/unneeded.pid" 2>/dev/null) || p=
  kill -s TERM "${p}" 2>/dev/null || true
  waitfor "${u}/termed"
  kill -s TERM "${p}" 2>/dev/null || true
  code=0
  wait "${h}" || code=$?
  m=$(grep -c "" "${tmp}/err") || true
  [ "${code}" -eq 143 ] && [ "${m}" -eq 1 ] || good=0
  # A TERM to a worker, then, once it waits on its trial, one to the run (as one TERM to the group may arrive): the trial's TERM
  # handler still ends.
  rm -f "${u}/started" "${u}/got" "${u}/ended" "${u}/termed"
  perl -e "${dfl}" sh "${hook}" unneeded "grep -qx l1 lib.txt || { t() { : >'${u}/got'; ${hold}; : >'${u}/termed'; exit 1; }; \
  trap t TERM; echo \$PPID >'${u}/worker'; : >'${u}/started'; sleep 30 & wait; exit 1; }" </dev/null >/dev/null 2>&1 &
  h=$!
  waitfor "${u}/started"
  wk=$(cat "${u}/worker" 2>/dev/null) || wk=
  kill -s TERM "${wk}" 2>/dev/null || true
  waitfor "${u}/got"
  asleep "${wk}"
  kill -s TERM "${h}" 2>/dev/null || true
  asleep "${h}"
  asleep "${wk}"
  : >"${u}/ended"
  wait "${h}" || true
  [ -e "${u}/termed" ] || good=0
  # A HUP as a finished run's finish reads a trial's PID file, another as it removes the pid file: it still cleans up, status kept.
  pr_base
  printf 'keep\n' >"${proj}/lib.txt"
  commit lib
  mkdir -p "${u}/sig"
  rm -rf "${u}/sig.once"
  q=$(command -v cat)
  qr=$(command -v rm)
  cat >"${u}/sig/cat" <<END
#!/bin/sh
case "\$1" in */p.*) if mkdir '${u}/sig.once' 2>/dev/null; then kill -s HUP "\$('${q}' '${dir}/unneeded.pid')"; fi ;; esac
exec '${q}' "\$@"
END
  cat >"${u}/sig/rm" <<END
#!/bin/sh
case "\$*" in *unneeded.pid*) kill -s HUP "\$('${q}' '${dir}/unneeded.pid')" ;; esac
exec '${qr}' "\$@"
END
  chmod +x "${u}/sig/cat" "${u}/sig/rm"
  code=0
  PATH="${u}/sig:${PATH}" perl -e "${dfl}" sh "${hook}" unneeded 'grep -qx keep lib.txt' </dev/null >"${tmp}/out" 2>"${tmp}/err" || code=$?
  [ "${code}" -eq 0 ] && [ -d "${u}/sig.once" ] && [ ! -e "${dir}/unneeded.pid" ] && [ ! -s "${tmp}/err" ] || good=0
  [ ! -e "${u}/capped" ] || good=0
  expect -n "unneeded: a run ended early does not count and prints the lines left untried" test "${good}" -eq 1
fi

want "reviewed: Markdown and comment changes need no new run"
if [ "${on}" -eq 1 ]; then
  pr_base
  printf 'keep\nextra\n' >"${proj}/lib.txt"
  printf 'fn a() {}\n' >"${proj}/x.rs"
  commit lib
  unneeded 'grep -qx keep lib.txt'
  reviews
  good=1
  [ "${code}" -eq 0 ] || good=0
  echo more >>"${proj}/README.md"
  echo '# x' >>"${proj}/lib.txt"
  echo '// x' >>"${proj}/x.rs"
  reviews
  [ "${code}" -eq 0 ] || good=0
  recorded 1
  echo '/// x' >>"${proj}/x.rs"
  reviews
  [ "${code}" -ne 0 ] || good=0
  recorded 0
  expect -n "reviewed: Markdown and comment changes need no new run" test "${good}" -eq 1
fi

# Then one code line needs a run.
want "reviewed: a diff with no code line needs no run"
if [ "${on}" -eq 1 ]; then
  pr_base
  echo more >>"${proj}/README.md"
  echo '# c' >"${proj}/lib.txt"
  echo '// c' >"${proj}/x.rs"
  echo x >>"${proj}/tests/b.txt"
  commit docs
  reviews
  good=1
  [ "${code}" -eq 0 ] || good=0
  recorded 1
  echo 'v=1' >>"${proj}/lib.txt"
  reviews
  [ "${code}" -ne 0 ] || good=0
  expect -n "reviewed: a diff with no code line needs no run" test "${good}" -eq 1
fi

# 32 lines, 16 needed (k), 16 not (x); one line at a time takes over 64 s.
want "unneeded: judges 32 lines of a 2 s command within 30 s"
if [ "${on}" -eq 1 ]; then
  pr_base
  i=0
  while [ "${i}" -lt 16 ]; do
    i=$((i + 1))
    printf 'k%02d\nx%02d\n' "${i}" "${i}"
  done >"${proj}/lib.txt"
  commit lib
  awk '/^x/ { print "lib.txt:" NR ": " $0 }' "${proj}/lib.txt" | LC_ALL=C sort >"${u}/want"
  cat >"${u}/slow.sh" <<'END'
echo >>"$(dirname "$0")/runs"
sleep 2
[ "$(grep -c '^k' lib.txt)" -eq 16 ]
END
  : >"${u}/runs"
  s=$(date +%s)
  unneeded "sh '${u}/slow.sh'"
  t=$(($(date +%s) - s))
  good=1
  [ "${code}" -eq 1 ] || good=0
  LC_ALL=C sort "${tmp}/out" | cmp -s "${u}/want" - || good=0
  runs_are "${u}/runs" 33
  cpus=$(getconf _NPROCESSORS_ONLN)
  if [ "${cpus}" -ge 4 ] && [ "${t}" -gt 30 ]; then good=0; fi
  expect -n "unneeded: judges 32 lines of a 2 s command within 30 s" test "${good}" -eq 1
fi

# Docstrings: module (multi-line, after a comment), class, function (multi-line) and a line added inside main's; X, strings after
# a one-line def or in an if, and one with code after it are values; z.py has no docstring.
want "unneeded: skips Python docstrings and tries triple-quoted values"
if [ "${on}" -eq 1 ]; then
  pr_base
  mkdir -p "${proj}/pkg"
  printf '"""Old module."""\n\n\ndef g():\n    """Old.\n\n    End.\n    """\n    return 1\n' >"${proj}/pkg/old.py"
  commit old
  git -C "${proj}" push -q origin HEAD:main
  git -C "${proj}" fetch -q origin main
  printf '"""Old module."""\n\n\ndef g():\n    """Old.\n\n    Added.\n    End.\n    """\n    return 1\n' >"${proj}/pkg/old.py"
  cat >"${proj}/pkg/new.py" <<'END'
# c
"""Module doc.

More.
"""

X = """value
text
"""


class C:
    """Class doc."""


def f():
    """First line.

    Middle line.
    """
    return X
def h(): ...
"""After a one-line def."""
if X:
    """In an if."""
def k():
    """v""".strip()
END
  echo 'Z = 1' >"${proj}/pkg/z.py"
  commit doc
  cat >"${u}/py.sh" <<'END'
echo >>"$(dirname "$0")/runs"
[ "$(grep -cxF '"""' pkg/new.py)" -eq 2 ] || exit 1
for l in 'X = """value' 'class C:' 'def f():' '    return X'; do
  grep -qxF -- "${l}" pkg/new.py || exit 1
done
END
  : >"${u}/runs"
  unneeded "sh '${u}/py.sh'"
  good=1
  printed 'pkg/new.py:22: def h(): ...\npkg/new.py:23: """After a one-line def."""\npkg/new.py:24: if X:\npkg/new.py:25:     """In an if."""\npkg/new.py:26: def k():\npkg/new.py:27:     """v""".strip()\npkg/new.py:8: text\npkg/z.py:1: Z = 1\n'
  runs_are "${u}/runs" 14
  expect -n "unneeded: skips Python docstrings and tries triple-quoted values" test "${good}" -eq 1
fi

# A stub cargo: clippy for demo-pkg fails without #[must_use], with --broken (run first) always; anything else, fmt included, fails.
# ruff.sh, a formatter, fails without x=1; shell.sh, missing, always.
want "unneeded: a line a lint requires is needed"
if [ "${on}" -eq 1 ]; then
  pr_base
  mkdir -p "${proj}/ci/check" "${proj}/demo/src" "${u}/cargo"
  printf '[package]\nname = "demo-pkg"\nversion = "0.1.0"\n' >"${proj}/demo/Cargo.toml"
  printf '#!/bin/sh\ncargo fmt --check\ncargo clippy --locked -p demo-pkg --broken\ncargo clippy --all-targets --locked -p demo-pkg -- -D warnings\ncargo clippy --all-targets --locked -p other\n' \
    >"${proj}/ci/check/rust.sh"
  echo 'grep -qx x=1 ci/licenses.sh' >"${proj}/ci/check/ruff.sh"
  commit crate
  git -C "${proj}" push -q origin HEAD:main
  git -C "${proj}" fetch -q origin main
  cat >"${u}/cargo/cargo" <<'END'
#!/bin/sh
case "$*" in
  *' --broken') exit 1 ;;
  'clippy '*'-p demo-pkg '*) grep -qxF '#[must_use]' demo/src/lib.rs ;;
  *) exit 1 ;;
esac
END
  chmod +x "${u}/cargo/cargo"
  printf '#[must_use]\npub fn a() -> u8 { 1 }\npub fn b() -> u8 { 2 }\n' >"${proj}/demo/src/lib.rs"
  echo x=1 >"${proj}/ci/licenses.sh"
  printf 'fn z() {}\n' >"${proj}/z.rs"
  commit lib
  code=0
  PATH="${u}/cargo:${PATH}" sh "${hook}" unneeded 'grep -q "fn a" demo/src/lib.rs' </dev/null >"${tmp}/out" 2>"${tmp}/err" || code=$?
  good=1
  printed 'ci/licenses.sh:1: x=1\ndemo/src/lib.rs:3: pub fn b() -> u8 { 2 }\nz.rs:1: fn z() {}\n'
  # A real lint: without export X, shellcheck reports X unused (SC2034).
  lint_base
  mkdir -p "${proj}/tools"
  printf '#!/bin/sh\nX=1\nexport X\necho hi\n' >"${proj}/tools/e.sh"
  commit shell
  unneeded 'grep -qx X=1 tools/e.sh'
  printed 'tools/e.sh:4: echo hi\n'
  expect -n "unneeded: a line a lint requires is needed" test "${good}" -eq 1
fi

# Operands: judge.sh passes run.sh, m.rs and m.ts as they are or with one line as allow gives it; ops/seen gets each changed line.
mkdir "${u}/ops"
cat >"${u}/ops/judge.sh" <<'END'
o=$(dirname "$0")
echo >>"${o}/runs"
diff "${o}/sh.0" run.sh | sed -n 's/^> //p' >>"${o}/seen"
diff "${o}/rs.0" m.rs | sed -n 's/^> //p' >>"${o}/seen"
diff "${o}/ts.0" m.ts | sed -n 's/^> //p' >>"${o}/seen"
ok() {
  for f in "${o}/$1".*; do
    if cmp -s "${f}" "$2"; then return 0; fi
  done
  return 1
}
ok sh run.sh && ok rs m.rs && ok ts m.ts
END
# allow NAME FILE [N TEXT]...: judge.sh passes FILE as it is now or with line N reading TEXT.
allow() {
  a=${u}/ops/$1
  rm -f "${a}".*
  cp "${proj}/$2" "${a}.0"
  shift 2
  k=0
  while [ $# -gt 1 ]; do
    k=$((k + 1))
    T=$2 awk -v n="$1" 'NR == n { $0 = ENVIRON["T"] } 1' "${a}.0" >"${a}.${k}"
    shift 2
  done
}
want "unneeded: tries each operand left out alone" "unneeded: does not try a judged operand again"
if [ "${on}" -eq 1 ]; then
  pr_base
  cat >"${proj}/run.sh" <<'END'
#!/bin/sh
[ -f a ] && [ -f b ]
cd d || exit 1
grep -Eq 'red|blue' f
case $1 in
  start|stop) echo go ;;
esac
ls | wc -l
cd d || exit 1
printf '%s|%s\n' a b
echo x # a && b
echo "it's" && echo 'x || y'
echo "a\" && b"
echo 'a\' && b
x='a && b
true && true
if [ -f a ] && [ -f b ]; then :; fi
[ -f e ]&&[ -f g ]
  && [ -f h ]
grep -Pq '(?:x|y)z' f
grep -Eq '[a|b]|c' f
sed -E 's/d|e/f/' f
grep -Eq 'g)|h' f
grep -Eq 'i|j\' f
grep -Eq 'k|l
a=1 && b=2
[ -f m ] && [ -f n ]; [ -f p ] || [ -f q ]
awk '{ print $1 | "sort" }' f
grep -Eq 'r\|s|t' f
grep -Eq '[^]|]|v' f
[ -f r ] || [ -f s ] && [ -f t ]
[ $# -gt 0 ] && [ -f a ]
grep -Eq '(a/b|c)' f
[ -f a ] && { b; } || c
END
  cat >"${proj}/m.rs" <<'END'
fn f(a: bool, b: bool, c: u8) -> bool {
    let x = a || b;
    match c {
        1 | 2 => x,
        _ => false,
    }
}
    let g = || a && b;
    if let Some(y) = o && y > 0 {}
        3 if a || b => x,
    let y = (a || b) && c;
    if a && b {
    if f(a) && g(b,
    let s = r#"a" || b"# || c;
    let t = r#"a && b
        '|' | 'x' => x,
    let v = a || b; // c && d
    }) || b
    let w = if a && b { c } else { d };
    let k = v.iter().any(|y| y == a || y == b);
    let z = a == b || c != d;
        Some(1 | 2) => x,
        5 | 6 if a => x,
        7 | 8 => f(x)),
    a | b)
    let w = if a || b { c } else { d } || e;
    let q = a || b && c;
    let r: &'a u8 = if a && b { x } else { y };
(a || b) && c)
    let u = a &&(b || c);
END
  # Not split: a | before => outside Rust.
  printf 'const f = (x: number): A | B => x;\n' >"${proj}/m.ts"
  commit ops
  allow sh run.sh 2 '[ -f b ]' 4 "grep -Eq 'red' f" 6 '  start) echo go ;;' 8 ls 9 'cd d' 16 true
  allow rs m.rs 2 '    let x = a;' 4 '        1 => x,'
  allow ts m.ts
  ops="m.rs:2: operand b:     let x = a || b;\nm.rs:4: operand 2:         1 | 2 => x,\n"
  ops="${ops}run.sh:16: operand true: true && true\nrun.sh:2: operand [ -f a ]: [ -f a ] && [ -f b ]\n"
  ops="${ops}run.sh:4: operand blue: grep -Eq 'red|blue' f\nrun.sh:6: operand stop:   start|stop) echo go ;;\n"
  ops="${ops}run.sh:9: operand exit 1: cd d || exit 1\n"
  : >"${u}/ops/seen"
  unneeded "sh '${u}/ops/judge.sh'"
  good=1
  printed "${ops}"
  # Each line as each operand left out alone gives it, worked out by hand.
  LC_ALL=C sort -u >"${u}/ops/want" <<'END'
[ -f a ]
[ -f b ]
exit 1
cd d
grep -Eq 'blue' f
grep -Eq 'red' f
  stop) echo go ;;
  start) echo go ;;
echo 'x || y'
echo "it's"
b
echo 'a\'
true
if [ -f b ]; then :; fi
if [ -f a ]; then :; fi
[ -f g ]
[ -f e ]
grep -Pq '(?:y)z' f
grep -Pq '(?:x)z' f
grep -Eq 'c' f
grep -Eq '[a|b]' f
sed -E 's/e/f/' f
sed -E 's/d/f/' f
grep -Eq 'j\' f
grep -Eq 'i' f
b=2
a=1
[ -f n ]; [ -f p ] || [ -f q ]
[ -f m ]; [ -f p ] || [ -f q ]
[ -f m ] && [ -f n ]; [ -f q ]
[ -f m ] && [ -f n ]; [ -f p ]
grep -Eq 't' f
grep -Eq 'r\|s' f
grep -Eq 'v' f
grep -Eq '[^]|]' f
[ -f s ] && [ -f t ]
[ -f r ] && [ -f t ]
[ -f r ] || [ -f s ]
[ $# -gt 0 ]
grep -Eq '(c)' f
grep -Eq '(a/b)' f
{ b; } || c
[ -f a ] || c
[ -f a ] && { b; }
    let x = b;
    let x = a;
        2 => x,
        1 => x,
    let g = || b;
    let g = || a;
    if y > 0 {}
    if let Some(y) = o {}
        3 if b => x,
        3 if a => x,
    let y = (b) && c;
    let y = (a) && c;
    let y = c;
    let y = (a || b);
    if b {
    if a {
    let s = c;
    let s = r#"a" || b"#;
        'x' => x,
        '|' => x,
    let v = b; // c && d
    let v = a; // c && d
    let w = if b { c } else { d };
    let w = if a { c } else { d };
    let k = v.iter().any(|y| y == b);
    let k = v.iter().any(|y| y == a);
    let z = c != d;
    let z = a == b;
        Some(2) => x,
        Some(1) => x,
        6 if a => x,
        5 if a => x,
        8 => f(x)),
        7 => f(x)),
    let w = if b { c } else { d } || e;
    let w = if a { c } else { d } || e;
    let r: &'a u8 = if b { x } else { y };
    let r: &'a u8 = if a { x } else { y };
(b) && c)
(a) && c)
c)
(a || b))
    let u = a &&(c);
    let u = a &&(b);
    let u = (b || c);
    let u = a;
END
  LC_ALL=C sort -u "${u}/ops/seen" | cmp -s "${u}/ops/want" - || good=0
  expect -n "unneeded: tries each operand left out alone" test "${good}" -eq 1

  # The same files again, then run.sh's line 2 changed.
  : >"${u}/ops/runs"
  unneeded "sh '${u}/ops/judge.sh'"
  good=1
  runs_are "${u}/ops/runs" 0
  printed "${ops}"
  awk 'NR == 2 { $0 = "[ -f a ] && [ -f c ]" } 1' "${proj}/run.sh" >"${u}/ops/new"
  cat "${u}/ops/new" >"${proj}/run.sh"
  allow sh run.sh 2 '[ -f c ]' 4 "grep -Eq 'red' f" 6 '  start) echo go ;;' 8 ls 9 'cd d' 16 true
  : >"${u}/ops/seen"
  unneeded "sh '${u}/ops/judge.sh'"
  ops=$(printf %s "${ops}" | sed 's/\[ -f b \]\\n/[ -f c ]\\n/')
  printed "${ops}"
  grep -qxF '[ -f a ]' "${u}/ops/seen" || good=0
  grep -qxF '[ -f c ]' "${u}/ops/seen" || good=0
  # Needed operands of unchanged lines are not tried again.
  for v in 'exit 1' "grep -Eq 'blue' f" '  stop) echo go ;;' '    let x = b;' '        2 => x,'; do
    ! grep -qxF -- "${v}" "${u}/ops/seen" || good=0
  done
  expect -n "unneeded: does not try a judged operand again" test "${good}" -eq 1
fi

# Copy: the working tree's current files, uncommitted and untracked included, outside it; changing them changes nothing here.
# It prints that path alone, even with the 72-hour clock run out, and leaves no temporary file holding u.txt.
want "copy: a planted fault leaves git status unchanged"
if [ "${on}" -eq 1 ]; then
  pr_base
  printf 'a\n' >"${proj}/lib.txt"
  commit lib
  echo b >>"${proj}/lib.txt"
  echo "${tmp}" >"${proj}/u.txt"
  worktree >"${tmp}/before"
  echo 0 >"${clock}"
  c=$(sh "${hook}" copy </dev/null 2>/dev/null) || c=
  good=1
  leak=$(find "${c%/*}" -maxdepth 1 -type f -name 'tmp.*' -exec grep -lF -- "${tmp}" {} + 2>/dev/null) || true
  [ -z "${leak}" ] || good=0
  case ${c} in '' | "${proj}" | "${proj}"/*) good=0 ;; *) ;; esac
  if [ "${good}" -eq 1 ]; then
    for f in lib.txt u.txt README.md core/tests/a.rs; do cmp -s "${proj}/${f}" "${c}/${f}" || good=0; done
    [ ! -e "${c}/.claude/build/state" ] || good=0
    echo fault >>"${c}/lib.txt" || good=0
  fi
  worktree >"${tmp}/after"
  cmp -s "${tmp}/before" "${tmp}/after" || good=0
  expect -n "copy: a planted fault leaves git status unchanged" test "${good}" -eq 1
fi

# A same-size rewrite with the old mtime, as old as the index: only git's racy check sees it, and it is copied.
want "copy: holds a rewrite only git's racy check sees"
if [ "${on}" -eq 1 ]; then
  pr_base
  git -C "${proj}" config core.trustctime false
  printf 'a\n' >"${proj}/lib.txt"
  touch -t 202001010000 "${proj}/lib.txt"
  commit lib
  printf 'b\n' >"${proj}/lib.txt"
  touch -t 202001010000 "${proj}/lib.txt" "${proj}/.git/index"
  c=$(sh "${hook}" copy </dev/null 2>/dev/null) || c=
  expect -n "copy: holds a rewrite only git's racy check sees" cmp -s "${proj}/lib.txt" "${c}/lib.txt"
fi

# A pure-Python wheel and a venv to install it with, offline.
want "copy: lists the files git ls-files lists, installs the wheels and leaves the repository unchanged" \
  "unneeded: its copy lists the files git ls-files lists and installs the wheels"
if [ "${on}" -eq 1 ]; then
  python3 - "${u}/demo-1.0-py3-none-any.whl" <<'END'
import sys
import zipfile

files = {
    "demo/__init__.py": "",
    "demo-1.0.dist-info/METADATA": "Metadata-Version: 2.1\nName: demo\nVersion: 1.0\n",
    "demo-1.0.dist-info/WHEEL": "Wheel-Version: 1.0\nGenerator: t\nRoot-Is-Purelib: true\nTag: py3-none-any\n",
}
with zipfile.ZipFile(sys.argv[1], "w") as z:
    for name, text in files.items():
        z.writestr(name, text)
    z.writestr("demo-1.0.dist-info/RECORD", "".join(f"{n},,\n" for n in [*files, "demo-1.0.dist-info/RECORD"]))
END
  python3 -m venv "${u}/venv"
fi
pip="${u}/venv/bin/python -m pip install -q --disable-pip-version-check --no-index -f target/python"
# wheel_base: pr_base with target/ ignored on main, the wheel in the working tree's target/python and a demo tool in target/bin;
# a commit, a modified file, a staged file and an untracked one.
wheel_base() {
  pr_base
  echo target/ >>"${proj}/.gitignore"
  printf 'a\n' >"${proj}/lib.txt"
  echo m >"${proj}/mod.txt"
  commit lib
  git -C "${proj}" push -q origin HEAD:main
  git -C "${proj}" fetch -q origin main
  echo b >>"${proj}/mod.txt"
  echo s >"${proj}/staged.txt"
  git -C "${proj}" add staged.txt
  echo u >"${proj}/u.txt"
  mkdir -p "${proj}/target/python" "${proj}/target/bin"
  cp "${u}/demo-1.0-py3-none-any.whl" "${proj}/target/python/"
  printf '#!/bin/sh\necho demo\n' >"${proj}/target/bin/demo"
  chmod +x "${proj}/target/bin/demo"
  git -C "${proj}" ls-files >"${tmp}/want"
}
# repo: the working tree's git status, index, refs and HEAD.
repo() {
  git -C "${proj}" status --porcelain
  git -C "${proj}" ls-files -s
  git -C "${proj}" for-each-ref
  git -C "${proj}" symbolic-ref HEAD
  git -C "${proj}" rev-parse HEAD
}

want "copy: lists the files git ls-files lists, installs the wheels and leaves the repository unchanged"
if [ "${on}" -eq 1 ]; then
  wheel_base
  repo >"${tmp}/before"
  c=$(sh "${hook}" copy </dev/null 2>/dev/null) || c=
  good=1
  case ${c} in '' | "${proj}" | "${proj}"/*) good=0 ;; *) ;; esac
  if [ "${good}" -eq 1 ]; then
    git -C "${c}" ls-files >"${tmp}/got" 2>/dev/null || good=0
    cmp -s "${tmp}/want" "${tmp}/got" || good=0
    (cd "${c}" && sh -c "${pip} --target \"\$1\" demo" _ "${u}/s1") >/dev/null 2>&1 || good=0
    [ -f "${u}/s1/demo/__init__.py" ] || good=0
    d=$(cd "${c}" && target/bin/demo 2>/dev/null) || d=
    [ "${d}" = demo ] || good=0
    echo fault >>"${c}/lib.txt"
    git -C "${c}" status >/dev/null 2>&1 || true
  fi
  repo >"${tmp}/after"
  cmp -s "${tmp}/before" "${tmp}/after" || good=0
  expect -n "copy: lists the files git ls-files lists, installs the wheels and leaves the repository unchanged" test "${good}" -eq 1
fi

# The test command records git ls-files, each install's status (u/pip) and the tool's output (u/demo) from inside unneeded's copy.
want "unneeded: its copy lists the files git ls-files lists and installs the wheels"
if [ "${on}" -eq 1 ]; then
  wheel_base
  : >"${u}/pip"
  : >"${u}/demo"
  unneeded "git ls-files >\"${tmp}/got\"; ${pip} --target \"${u}/s\$\$\" demo >/dev/null 2>&1; echo \$? >>\"${u}/pip\"; target/bin/demo >>\"${u}/demo\""
  good=1
  cmp -s "${tmp}/want" "${tmp}/got" || good=0
  [ -s "${u}/pip" ] && ! grep -qvx 0 "${u}/pip" || good=0
  [ -s "${u}/demo" ] && ! grep -qvx demo "${u}/demo" || good=0
  expect -n "unneeded: its copy lists the files git ls-files lists and installs the wheels" test "${good}" -eq 1
fi

# copies: two new copies of proj in c1 and c2; good=0 unless both are directories.
copies() {
  c1=$(sh "${hook}" copy </dev/null 2>/dev/null) || c1=
  c2=$(sh "${hook}" copy </dev/null 2>/dev/null) || c2=
  [ -n "${c1}" ] && [ -d "${c1}" ] && [ -n "${c2}" ] && [ -d "${c2}" ] || good=0
}
# copies_are kept|gone: good=0 unless both copies still hold README.md, or neither nor their record exists.
copies_are() {
  if [ "$1" = kept ]; then
    [ -f "${c1}/README.md" ] && [ -f "${c2}/README.md" ] || good=0
  else
    [ ! -e "${c1}" ] && [ ! -e "${c2}" ] && [ ! -e "${dir}/copies" ] || good=0
  fi
}

# Copy done: removes a copy copy printed; refuses, removing nothing, any other path, the same copy spelled otherwise included.
want "copy done: removes a printed copy and no other path"
if [ "${on}" -eq 1 ]; then
  good=1
  pr_base
  copies
  other=$(mktemp -d)
  git init -q "${other}"
  for p in "${other}" "${c1}/" "${c1}/." "${proj}" ''; do
    if sh "${hook}" copy 'done' ${p:+"${p}"} </dev/null >/dev/null 2>"${tmp}/err"; then good=0; fi
    [ -s "${tmp}/err" ] || good=0
  done
  copies_are kept
  [ -d "${other}/.git" ] && [ -f "${proj}/README.md" ] || good=0
  sh "${hook}" copy 'done' "${c1}" </dev/null >/dev/null 2>&1 || good=0
  [ ! -e "${c1}" ] && [ -f "${c2}/README.md" ] || good=0
  # With no .claude/build yet.
  rm -rf "${dir}"
  c=$(sh "${hook}" copy </dev/null 2>/dev/null) || c=
  [ -n "${c}" ] && [ -d "${c}" ] || good=0
  sh "${hook}" copy 'done' "${c}" </dev/null >/dev/null 2>&1 || good=0
  [ ! -e "${c}" ] || good=0
  expect -n "copy done: removes a printed copy and no other path" test "${good}" -eq 1
fi

# Check: a copy a check's command makes is gone once check exits, and once a signal ends it (signals at their default
# action in a process group of its own, as an outer limit sends them). The command records the copy's path in u/copy.WHY.
want "check: a copy its command makes is gone when it exits"
if [ "${on}" -eq 1 ]; then
  good=1
  for why in exit HUP INT TERM; do
    made="sh ${hook} copy >${u}/copy.${why}.new && mv ${u}/copy.${why}.new ${u}/copy.${why}"
    rest=' && sleep 30'
    if [ "${why}" = exit ]; then rest=" && xargs test -d <${u}/copy.${why}"; fi
    reset "status: working\ncheck: ${made}${rest}\n"
    echo a >"${proj}/README.md"
    commit a
    if [ "${why}" = exit ]; then
      sh "${hook}" check </dev/null >/dev/null 2>&1 || good=0
    else
      perl -e 'setpgrp(0, 0); @SIG{qw(HUP INT TERM)} = ("DEFAULT") x 3; exec @ARGV or die' sh "${hook}" check </dev/null >/dev/null 2>&1 &
      k=$!
      await test -s "${u}/copy.${why}"
      kill -s "${why}" -- "-${k}" || good=0
      wait "${k}" 2>/dev/null || true
    fi
    c=$(cat "${u}/copy.${why}" 2>/dev/null) || c=
    [ -n "${c}" ] && [ ! -e "${c}" ] || good=0
  done
  expect -n "check: a copy its command makes is gone when it exits" test "${good}" -eq 1
fi

# Copies: made from this worktree, they are kept by a refusing stop and gone once the stop ending the build passes; gone once
# next exits, 0 or not, or start N exits with the state naming another build; kept by start N with the state naming N.
want "copies: none left once a build ends or the next starts"
if [ "${on}" -eq 1 ]; then
  good=1
  pr_docs
  copies
  stop_says 2 'hook.sh merge'
  copies_are kept
  merges
  stop_says 0 ''
  cmp -s "${state}" "${dir}/done" || good=0
  copies_are gone
  for want in 0 1; do
    reset
    if [ "${want}" -eq 0 ]; then gh_says '5 false\n' 0 ''; else gh_says '2 true\n' 0 ''; fi
    echo 'Copies go' >"${tmp}/gh.title"
    echo a >"${proj}/README.md"
    commit a
    copies
    code=0
    sh "${hook}" next </dev/null >/dev/null 2>&1 || code=$?
    [ "${code}" -eq "${want}" ] || good=0
    copies_are gone
  done
  for s in 7 40; do
    reset "status: working\nissue: ${s} t\n"
    if [ "${s}" -eq 7 ]; then gh_says 'false\n' 0 ''; else gh_says 'true\n' 0 ''; fi
    echo 'Copies go' >"${tmp}/gh.title"
    echo a >"${proj}/README.md"
    commit a
    copies
    sh "${hook}" start 40 </dev/null >/dev/null 2>&1 || good=0
    if [ "${s}" -eq 7 ]; then copies_are gone; else copies_are kept; fi
  done
  expect -n "copies: none left once a build ends or the next starts" test "${good}" -eq 1
fi

# Results: a corpus file's results at the merge base and in the working tree.
# Stub cargo: logs its args to cargo.log and its directory to cargo.dir and "builds" a binary that
# logs each run's file to driver.log, prints "open: CORE FILE", CORE the library and FILE the content of
# the file it is given, and exits 77 where FILE is crash. Like cargo, it fails where the example's source is
# missing and rebuilds the library from core/src/lib.rs only where a file of core/src is newer than the
# library it last wrote in that target dir; the library takes its source's time. With cargo.missing it exits 1,
# as rustup's cargo does where the toolchain is missing. With cargo.stuck it leaves a read-only directory stuck
# holding a file in its directory and exits 101.
cat >"${tmp}/bin/cargo" <<'END'
#!/bin/sh
t=$(dirname "$0")/..
echo "$*" >>"$t/cargo.log"
pwd >>"$t/cargo.dir"
[ ! -f "$t/cargo.missing" ] || { echo "error: toolchain is not installed" >&2; exit 1; }
[ ! -f "$t/cargo.stuck" ] || { mkdir stuck && : >stuck/f && chmod a-w stuck; exit 101; }
while [ "$1" != --example ]; do shift; done
[ -f "core/examples/$2.rs" ] || { echo "error: no example target named $2" >&2; exit 101; }
r=${CARGO_TARGET_DIR:-target}/release
mkdir -p "$r/examples"
if [ ! -f "$r/lib" ] || [ -n "$(find core/src -type f -newer "$r/lib")" ]; then
  cp core/src/lib.rs "$r/lib"
  touch -r core/src/lib.rs "$r/lib"
fi
printf '#!/bin/sh\necho "run $1" >>"%s/driver.log"\necho "open: %s $(cat "$1")"\n[ "$(cat "$1")" != crash ] || exit 77\n' "$t" "$(cat "$r/lib")" >"$r/examples/$2"
chmod +x "$r/examples/$2"
END
chmod +x "${tmp}/bin/cargo"
# commit_at DATE MESSAGE: commit everything with that commit time, which git archive gives each file.
commit_at() {
  git -C "${proj}" add -A
  GIT_COMMITTER_DATE=$1 git -C "${proj}" -c user.name=t -c user.email=t@t commit -qm "$2"
}
# results_base [new]: pr_base, main also holding a crate whose core/src/lib.rs is main, the driver
# core/examples/results.rs (with new, only the working tree has core/examples) and tests/corpus/a.pdf old,
# committed in 2020; target/ ignored; no cargo.missing.
results_base() {
  pr_base
  mkdir -p "${proj}/core/src" "${proj}/tests/corpus"
  echo target/ >>"${proj}/.gitignore"
  for f in Cargo.toml Cargo.lock rust-toolchain.toml; do echo "${f}" >"${proj}/${f}"; done
  if [ "$#" -eq 0 ]; then results_driver; fi
  echo main >"${proj}/core/src/lib.rs"
  echo old >"${proj}/tests/corpus/a.pdf"
  commit_at 2020-01-01T00:00:00Z results
  git -C "${proj}" push -q origin HEAD:main
  git -C "${proj}" fetch -q origin main
  results_driver
  rm -f "${tmp}/cargo.log" "${tmp}/cargo.dir" "${tmp}/driver.log" "${tmp}/cargo.missing"
}
results_driver() {
  mkdir -p "${proj}/core/examples"
  echo driver >"${proj}/core/examples/results.rs"
}
# results_for FILE...: run results from the repository root; stdout in out, stderr in err; sets code.
results_for() {
  code=0
  (cd "${proj}" && sh "${hook}" results "$@") </dev/null >"${tmp}/out" 2>"${tmp}/err" || code=$?
}

want "results prints both sides where the branch differs and exits 1"
if [ "${on}" -eq 1 ]; then
  results_base new
  echo branch >"${proj}/core/src/lib.rs"
  results_for tests/corpus/a.pdf
  good=1
  [ "${code}" -eq 1 ] || good=0
  grep -q 'main old' "${tmp}/out" || good=0
  grep -q 'branch old' "${tmp}/out" || good=0
  [ -s "${tmp}/cargo.dir" ] || good=0
  while read -r p; do [ ! -e "${p}" ] || good=0; done <"${tmp}/cargo.dir"
  # diff failing itself (stdout closed) is no difference.
  code=0
  (cd "${proj}" && sh "${hook}" results tests/corpus/a.pdf) </dev/null >&- 2>/dev/null || code=$?
  [ "${code}" -gt 2 ] || good=0
  expect -n "results prints both sides where the branch differs and exits 1" test "${good}" -eq 1
fi

# The working tree's side is built last; main then moves to a commit older than that build.
want "results builds the merge base from its own code after the working tree"
if [ "${on}" -eq 1 ]; then
  results_base
  echo branch >"${proj}/core/src/lib.rs"
  results_for tests/corpus/a.pdf
  echo next >"${proj}/core/src/lib.rs"
  commit_at 2021-01-01T00:00:00Z next
  git -C "${proj}" push -q origin HEAD:main
  git -C "${proj}" fetch -q origin main
  echo branch >"${proj}/core/src/lib.rs"
  results_for tests/corpus/a.pdf
  good=1
  [ "${code}" -eq 1 ] || good=0
  grep -q 'next old' "${tmp}/out" || good=0
  expect -n "results builds the merge base from its own code after the working tree" test "${good}" -eq 1
fi

want "results runs nothing again where no code or file changed"
if [ "${on}" -eq 1 ]; then
  results_base
  echo branch >"${proj}/core/src/lib.rs"
  results_for tests/corpus/a.pdf
  cp "${tmp}/out" "${tmp}/first"
  first=${code}
  rm -f "${tmp}/driver.log"
  results_for tests/corpus/a.pdf
  good=1
  [ "${code}" -eq "${first}" ] || good=0
  cmp -s "${tmp}/first" "${tmp}/out" || good=0
  [ ! -e "${tmp}/driver.log" ] || good=0
  echo new >"${proj}/tests/corpus/a.pdf"
  results_for tests/corpus/a.pdf
  [ -s "${tmp}/driver.log" ] || good=0
  expect -n "results runs nothing again where no code or file changed" test "${good}" -eq 1
fi

want "results exits 0 on main with no build in progress"
if [ "${on}" -eq 1 ]; then
  results_base
  rm -rf "${dir}"
  git -C "${proj}" checkout -q -B main origin/main
  echo two >"${proj}/tests/corpus/b.pdf"
  results_for tests/corpus/a.pdf tests/corpus/b.pdf
  good=1
  [ "${code}" -eq 0 ] || good=0
  # Each result follows its own file's path.
  awk 'BEGIN { p = "-" } /a\.pdf/ { p = "main old" } /b\.pdf/ { p = "main two" } / (old|two)$/ { if (!index($0, p)) bad = 1; n++ }
    END { exit bad || n != 2 }' "${tmp}/out" || good=0
  expect -n "results exits 0 on main with no build in progress" test "${good}" -eq 1
fi

want "results reads a changed file on both sides"
if [ "${on}" -eq 1 ]; then
  results_base
  echo branch >"${proj}/core/src/lib.rs"
  echo new >"${proj}/tests/corpus/a.pdf"
  results_for tests/corpus/a.pdf
  good=1
  grep -q 'main new' "${tmp}/out" || good=0
  grep -q 'branch new' "${tmp}/out" || good=0
  ! grep -q -e 'main old' -e 'branch old' "${tmp}/out" || good=0
  expect -n "results reads a changed file on both sides" test "${good}" -eq 1
fi

want "results gives a failed driver's status and runs it again"
if [ "${on}" -eq 1 ]; then
  results_base
  echo crash >"${proj}/tests/corpus/b.pdf"
  results_for tests/corpus/a.pdf tests/corpus/b.pdf
  good=1
  awk '/b\.pdf/ { f = 1 } f && /77/ { s = 1 } END { exit !s }' "${tmp}/out" || good=0
  rm -f "${tmp}/driver.log"
  results_for tests/corpus/a.pdf tests/corpus/b.pdf
  grep -qs 'b\.pdf' "${tmp}/driver.log" || good=0
  ! grep -qs 'a\.pdf' "${tmp}/driver.log" || good=0
  # Nothing of the failed run stays in the cache.
  ! grep -qs 'main crash' "${proj}/target/results/"* || good=0
  expect -n "results gives a failed driver's status and runs it again" test "${good}" -eq 1
fi

want "results names a path that is no file and builds nothing"
if [ "${on}" -eq 1 ]; then
  results_base
  echo branch >"${proj}/core/src/lib.rs"
  results_for tests/corpus/a.pdf tests/corpus/none.pdf
  good=1
  [ "${code}" -eq 2 ] || good=0
  grep -q 'none\.pdf' "${tmp}/err" || good=0
  [ ! -e "${tmp}/cargo.log" ] || good=0
  expect -n "results names a path that is no file and builds nothing" test "${good}" -eq 1
fi

# 1 means the sides differ; any other failure exits over 2.
want "results exits over 2 where a side fails with status 1"
if [ "${on}" -eq 1 ]; then
  results_base
  : >"${tmp}/cargo.missing"
  results_for tests/corpus/a.pdf
  good=1
  [ "${code}" -gt 2 ] || good=0
  # The extraction's removal failing keeps the status.
  rm "${tmp}/cargo.missing" "${tmp}/cargo.dir"
  : >"${tmp}/cargo.stuck"
  results_for tests/corpus/a.pdf
  [ "${code}" -gt 2 ] || good=0
  while read -r p; do chmod u+w "${p}/stuck" && rm -rf "${p%/*}"; done <"${tmp}/cargo.dir"
  rm "${tmp}/cargo.stuck"
  # With no merge base, a t from the environment is no extraction.
  git -C "${proj}" checkout -q --orphan alone
  mkdir "${tmp}/kept"
  : >"${tmp}/kept/f"
  (cd "${proj}" && t=${tmp}/kept sh "${hook}" results tests/corpus/a.pdf) </dev/null >/dev/null 2>&1 || true
  [ -f "${tmp}/kept/f" ] || good=0
  expect -n "results exits over 2 where a side fails with status 1" test "${good}" -eq 1
fi

if [ "${matched}" -eq 0 ]; then
  echo "no case matched: ${sel}" >&2
  exit 1
fi
[ "${failed}" -eq 0 ] && echo PASS
exit "${failed}"
