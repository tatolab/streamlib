#!/bin/bash
# TAT-1085: the engine's pass-list tests, niced, 4 jobs, under the GPU lock once the runner is idle.
. ~/worktrees/t1091-work/bin/ci-gate.sh
cd ~/worktrees/streamlib/tat-1085-fix && export CARGO_BUILD_JOBS=4
( flock 9; run_cpu_job bash scripts/stage_slang_compiler_libraries.sh ) 9> $GPU_LOCK > ~/worktrees/logs/t1085fix-slang.log 2>&1
( flock 9; run_cpu_job cargo nextest run -p streamlib-engine --lib --no-run ) 9> $GPU_LOCK > ~/worktrees/logs/t1085fix-engine-build.log 2>&1
grep -E "^error" ~/worktrees/logs/t1085fix-engine-build.log | head -5
( take_gpu_turn_and_lock || exit 75
  nice -n 19 cargo nextest run -p streamlib-engine --lib -j4 --no-fail-fast -E 'test(/subprocess_escalate|pass_lists_in_flight|pass_list/)' > ~/worktrees/logs/t1085fix-engine-tests.log 2>&1
  echo "engine tests exit=$?" ) 9> $GPU_LOCK
tail -5 ~/worktrees/logs/t1085fix-engine-tests.log
echo T1085FIX-ENGINE-DONE
