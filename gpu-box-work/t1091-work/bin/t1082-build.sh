#!/bin/bash
WT=~/worktrees/streamlib/tat-1082; OUT=~/worktrees/scratch/tat-1082; cd $WT || exit 1
export CARGO_TARGET_DIR=$WT/target CARGO_BUILD_JOBS=4
. ~/worktrees/t1091-work/bin/ci-gate.sh
cpu() { ( flock 9; run_cpu_job "$@" ) 9> $GPU_LOCK; }
cpu bash scripts/stage_slang_compiler_libraries.sh > $OUT/slang.log 2>&1; echo "stage slang exit=$?"
cpu cargo xtask build-runtime --release --machine-directories-under-a-test-root > $OUT/build.log 2>&1; echo "release build exit=$?"
echo "BUILD DONE"
