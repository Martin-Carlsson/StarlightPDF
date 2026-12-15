#!/bin/sh
# Fails naming each workflow, job or step without a name of its own, each action not pinned to a commit SHA,
# each job without permissions of its own or the workflow's, and each secret but GITHUB_TOKEN read outside a job
# with an environment, where the owner scopes it. Usage: workflows.sh FILE...
# Reads the repository's fixed indentation: jobs at 2 spaces, their keys at 4, steps at 6.
set -eu -o pipefail

bad=0
for f; do
  awk -v f="${f}" '
    function value(v) {
      v = $0
      sub(/^ *(- )?[a-z]+: */, "", v)
      if (v ~ /^".*"$/ || v ~ /^\047.*\047$/) v = substr(v, 2, length(v) - 2)
      return v
    }
    function fail(m) { print f ": " m > "/dev/stderr"; bad = 1 }
    function end_step() {
      if (step && !named) fail("job " job ": name the step at line " step)
      step = 0
    }
    function end_steps() {
      end_step()
      if (steps && !nsteps) fail("job " job ": put its steps at 6 spaces")
      steps = nsteps = 0
    }
    function end_job() {
      end_steps()
      if (job != "" && !jobnamed) fail("job " job ": give it a name other than its id")
      if (job != "" && !jobperm) unperm = unperm " " job
      if (secret && !jobenv) fail("job " job ": give it an environment, as it reads a secret at line " secret)
      job = ""
    }
    function end_jobs() {
      end_job()
      if (top == "jobs:" && !njobs) fail("put its jobs at 2 spaces")
    }
    BEGIN { base = f; sub(/.*\//, "", base); stem = base; sub(/\.[^.]*$/, "", stem) }
    { sub(/ +#.*/, ""); sub(/ +$/, "") }
    /^ *(#|$)/ { next }
    { match($0, /^ */); n = RLENGTH }
    n == 0 {
      end_jobs()
      top = $0
      if (/^jobs: /) fail("put its jobs on their own lines")
      if ($0 ~ /^name:/) { v = value(); named_wf = v != "" && v != base && v != stem }
      if (/^permissions:/) perm = 1
    }
    n == 2 && top == "jobs:" {
      end_job()
      job = $0
      sub(/^ */, "", job)
      sub(/:.*/, "", job)
      jobnamed = jobperm = jobenv = secret = 0
      njobs++
    }
    n == 4 && job != "" {
      end_steps()
      steps = $0 == "    steps:"
      if (/^    steps: /) fail("job " job ": put its steps on their own lines")
      if ($0 ~ /^    name:/) { v = value(); jobnamed = v != "" && v != job }
      if (/^    permissions:/) jobperm = 1
      if (/^    environment:/) jobenv = 1
    }
    {
      v = $0
      gsub(/secrets\.GITHUB_TOKEN/, "", v)
      # Any use in an expression, toJSON(secrets) too, or a reusable workflow inheriting them.
      e = ""
      while (match(v, /\$\{\{[^}]*\}\}/)) {
        e = e " " substr(v, RSTART, RLENGTH)
        v = substr(v, RSTART + RLENGTH)
      }
      if (e ~ /(^|[^A-Za-z0-9_.-])secrets([^A-Za-z0-9_-]|$)/ || $0 ~ /^    secrets:/) {
        if (job == "") fail("line " NR ": read the secret in a job with an environment")
        else if (!secret) secret = NR
      }
    }
    /^ *(- )?uses:/ {
      v = value()
      sha = v
      sub(/^[A-Za-z0-9-]+\/[A-Za-z0-9_.-]+(\/[^@]+)?@/, "", sha)
      if (sha == v || sha !~ /^[0-9a-f]+$/ || length(sha) != 40) fail("line " NR ": pin " v " to owner/repo@<40-hex commit SHA>")
    }
    steps && n == 6 && /^      -( |$)/ { end_step(); step = NR; nsteps++; named = /^      - name:/ && value() != "" }
    steps && n == 8 && /^        name:/ { named = value() != "" }
    END {
      end_jobs()
      if (!perm && unperm != "") fail("set top-level permissions, or permissions on job" unperm)
      if (!named_wf) fail("give the workflow a name other than its file name")
      exit bad
    }
  ' "${f}" || bad=1
done
exit "${bad}"
