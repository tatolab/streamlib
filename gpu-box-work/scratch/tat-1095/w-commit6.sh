#!/usr/bin/env bash
# first look at commit 6: clippy, then the graph tests on lavapipe
S=~/worktrees/scratch/tat-1095; export TREE=~/worktrees/tat-1095-draft; L=$HOME/worktrees/scratch/tat-1154/lvp
$S/build.sh b-c6-clippy$1 cargo clippy --locked --no-deps -p streamlib-engine --lib --tests --features hardware-tests -- -D warnings -A clippy::disallowed_macros
command grep -q "^== rc=0" ~/worktrees/logs/tat-1095-b-c6-clippy$1.log || exit 1
$S/build.sh b-c6-graph$1 env VK_DRIVER_FILES=$L/lvp_icd.x86_64.json LD_LIBRARY_PATH=$L STREAMLIB_VULKAN_SYNC_VALIDATION=1 STREAMLIB_VULKAN_VALIDATION_ABORT_ON_ERROR=1 cargo nextest run --locked --profile ci-synchronization-validation -p streamlib-engine --lib --no-fail-fast -E 'test(render_graph) + test(pass_lowering) + test(pass_list) + test(pass_recording) + test(draws_sharing) + test(buffer_copy)'
