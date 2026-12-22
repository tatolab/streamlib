#!/usr/bin/env bash
# lookc.sh <n>: a first look at part C's tree: clippy, then the tests it touches on lavapipe under synchronization validation
S=~/worktrees/scratch/tat-1095; export TREE=~/worktrees/tat-1095-c; L=$HOME/worktrees/scratch/tat-1154/lvp
$S/build.sh c-look$1-clippy cargo clippy --locked --no-deps -p streamlib-engine --lib --tests --features hardware-tests -- -D warnings -A clippy::disallowed_macros
command grep -q "^== rc=0" ~/worktrees/logs/tat-1095-c-look$1-clippy.log || { touch $S/lookc$1.done; exit 1; }
$S/build.sh c-look$1-graph env VK_DRIVER_FILES=$L/lvp_icd.x86_64.json LD_LIBRARY_PATH=$L STREAMLIB_VULKAN_SYNC_VALIDATION=1 STREAMLIB_VULKAN_VALIDATION_ABORT_ON_ERROR=1 cargo nextest run --locked --profile ci-synchronization-validation -p streamlib-engine --lib --features hardware-tests --no-fail-fast -E 'test(render_graph) + test(pass_lowering) + test(pass_list) + test(pass_recording) + test(draws_sharing) + test(vulkan_graphics_kernel) + test(vulkan_offscreen_compositor) + test(depth_tested) + test(vulkan_command_recorder) + test(one_compile) + test(an_export_left)'
touch $S/lookc$1.done
