#!/usr/bin/env bash
# look.sh <n>: first look at the working tree of part B: clippy, then the graph tests on lavapipe, the picture and refusal ones among them
S=~/worktrees/scratch/tat-1095; export TREE=~/worktrees/tat-1095; L=$HOME/worktrees/scratch/tat-1154/lvp
$S/build.sh b-look$1-clippy cargo clippy --locked --no-deps -p streamlib-engine --lib --tests --features hardware-tests -- -D warnings -A clippy::disallowed_macros
command grep -q "^== rc=0" ~/worktrees/logs/tat-1095-b-look$1-clippy.log || exit 1
$S/build.sh b-look$1-graph env VK_DRIVER_FILES=$L/lvp_icd.x86_64.json LD_LIBRARY_PATH=$L STREAMLIB_VULKAN_SYNC_VALIDATION=1 STREAMLIB_VULKAN_VALIDATION_ABORT_ON_ERROR=1 cargo nextest run --locked --profile ci-synchronization-validation -p streamlib-engine --lib --no-fail-fast -E 'test(render_graph) + test(pass_lowering) + test(pass_list) + test(pass_recording) + test(draws_sharing) + test(attachment_load_and_store_ops)'
