#!/usr/bin/env bash
cd ~/worktrees/streamlib/tat-1082-edit
exec 9> ~/worktrees/t1091-work/gpu.lock; flock 9
. ~/worktrees/t1091-work/bin/ci-gate.sh; wait_for_gpu_turn || exit 75
nice -n 19 cargo nextest run --build-jobs 4 -j1 --locked -p streamlib-engine --lib --no-fail-fast -E 'test(a_texture_that_stays_in_the_node) | test(a_texture_the_engine_holds_for_a_list) | test(escalate_request_vectors_round_trip) | test(one_off_acquisition) | test(where_no_texture_can_cross)' --no-capture 2>&1 | grep -vE "^\s+Compiling"
