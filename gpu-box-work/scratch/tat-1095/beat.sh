#!/usr/bin/env bash
# beat.sh: every graphics and frame program test together, N times, lavapipe under sync validation; run once per TREE
export VK_DRIVER_FILES=$HOME/worktrees/scratch/tat-1154/lvp/lvp_icd.x86_64.json LD_LIBRARY_PATH=$HOME/worktrees/scratch/tat-1154/lvp STREAMLIB_VULKAN_SYNC_VALIDATION=1 STREAMLIB_VULKAN_VALIDATION_ABORT_ON_ERROR=1
t="cargo nextest run --locked --profile ci-synchronization-validation -p streamlib-engine --lib --no-fail-fast"
F='test(subprocess_escalate::graphics) | test(frame_program)'
echo "tree $PWD $(git rev-parse HEAD) changed $(git status --short | wc -l)"
${t% --no-fail-fast} --no-run || exit 1
for i in $(seq 1 ${N:-20}); do
 out=$($t -E "$F" 2>&1); echo "RUN $i rc=$? load $(cut -d' ' -f1 /proc/loadavg) $(grep Summary <<<"$out" | tail -1)"
 grep -E '(PASS|FAIL).*::members_on_the_beat_are_compiled_at_the_clocks' <<<"$out" | head -1 | cut -c1-30
 grep -E '^ +(FAIL|SIGABRT|TIMEOUT|FLAKY) ' <<<"$out" | sort -u; grep -h "FrameProgramCompilesCounted" <<<"$out" | cut -c1-300 | sort -u
done
