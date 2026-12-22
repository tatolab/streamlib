#!/usr/bin/env bash
# A change to what the stress speed gate judges by ships in a pull request of its own.
#
# The gate reads its baselines and its stress set from the base branch, but its limits and its
# verdict are compiled from the pull request. One that loosened a limit beside a slowdown would
# pass its own gate. So a pull request that changes a file the gate judges by may change nothing
# outside the stress benchmark.
#
# CI runs the base branch's copy of this script, from a step in the lint workflow, which is the
# pull request's own: only that workflow's code owner guards the step.
#
# Usage: check-speed-gate-changes-ship-alone.sh BASE_COMMIT [HEAD_COMMIT]
set -euo pipefail

base="${1:?the base commit}"
head="${2:-HEAD}"

# What the gate judges by: its baselines and stress set, the limits, the verdict, when the GPU
# counts as shared, what the verdict exits with, the job that runs it, and this check.
gate_workflow=.github/workflows/examples-on-the-gpu-rig.yml
gate_job=stress-benchmark
judged_by='^(tests/project-on-runtime/stress-projects/(rig-baseline-[^/]*|stress-set)\.json|xtask/src/stress_benchmark/((baseline|gate|gpu_sharing|speed_gate_metric|stress_set|verdict)/.*|mod\.rs)|scripts/check-speed-gate-changes-ship-alone(\.test)?\.sh)$'
# What may change beside them: the rest of the stress benchmark, the lint workflow that runs this
# check, and who owns them.
may_change_beside='^(tests/project-on-runtime/stress-projects/.*|xtask/src/stress_benchmark/.*|\.github/workflows/ci\.yml|\.github/CODEOWNERS)$'

# The gate's workflow at commit $1 without its other jobs and its comments, which the gate does
# not judge by; refused where the workflow no longer has the gate's job, which a new name for it
# would otherwise leave unread.
workflow_without_its_other_jobs() {
  local listed
  listed="$(git ls-tree --name-only "$1" -- "$gate_workflow")" || return
  if [ -n "$listed" ]; then
    git show "$1:$gate_workflow" | awk -v gate_job="$gate_job" '
      /^ *(#|$)/ { next }
      /^[^ ]/ { in_jobs = /^jobs:/; keep = 1 }
      in_jobs && /^  [A-Za-z0-9_-]+:/ { keep = ($1 == gate_job ":"); found = found || keep }
      keep
      END { if (!found) { print "no job " gate_job " in the gate workflow" > "/dev/stderr"; exit 1 } }
    '
  fi
}

# A renamed file counts under both its names.
changed="$(git diff --no-renames --name-only "$base" "$head")"
workflow_before="$(workflow_without_its_other_jobs "$base")"
workflow_after="$(workflow_without_its_other_jobs "$head")"
if [ "$workflow_before" != "$workflow_after" ]; then
  judged_by="$judged_by|^${gate_workflow//./\\.}\$"
fi
judging="$(grep -E "$judged_by" <<< "$changed" || true)"
if [ -z "$judging" ]; then
  echo "no change to what the stress speed gate judges by"
  exit 0
fi
others="$(grep -Ev "$judged_by" <<< "$changed" | grep -Ev "$may_change_beside" || true)"
if [ -n "$others" ]; then
  {
    echo "This change touches what the stress speed gate judges by:"
    sed 's/^/  /' <<< "$judging"
    echo "and other code beside it:"
    sed 's/^/  /' <<< "$others"
    echo "Put the speed gate's files in a pull request of their own, so no change is judged by limits it set itself."
  } >&2
  exit 1
fi
echo "what the stress speed gate judges by changes alone"
