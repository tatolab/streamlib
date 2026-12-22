#!/bin/bash
# The TAT-1076 stress benchmark at the milestone-2 merge and at the end of milestone 3, with this harness and stress projects.
OUT=~/worktrees/scratch/tat-1076-comparison; H=~/worktrees/streamlib/tat-1082; M2=~/worktrees/streamlib/m2-merge
. ~/worktrees/t1091-work/bin/ci-gate.sh
cpu() { ( flock 9; run_cpu_job "$@" ) 9> $GPU_LOCK; }
[ -d $M2 ] || { echo "no worktree at $M2"; exit 1; }
echo "harness: $(git -C $H rev-parse --short HEAD), milestone-2 merge: $(git -C $M2 rev-parse --short HEAD)"
for WT in $M2 $H; do
  ( cd $WT && export CARGO_TARGET_DIR=$WT/target CARGO_BUILD_JOBS=4
    git status --short | head -3
    cpu bash scripts/stage_slang_compiler_libraries.sh > $OUT/slang-$(basename $WT).log 2>&1; echo "$(basename $WT) slang exit=$?"
    cpu cargo xtask build-runtime --release --machine-directories-under-a-test-root > $OUT/build-$(basename $WT).log 2>&1; echo "$(basename $WT) release unit exit=$?" )
done
( cd $H && CARGO_TARGET_DIR=$H/target CARGO_BUILD_JOBS=4 cpu cargo build -q -p xtask > $OUT/xtask-build.log 2>&1; echo "xtask build exit=$?" )
for point in end-of-milestone-3:$H milestone-2-merge:$M2; do
  name=${point%%:*}; checkout=${point#*:}
  ( take_gpu_turn_and_lock || exit 75
    cd $H && echo "$name started $(date -u +%H:%M)" && timeout 10800 $H/target/debug/xtask stress-benchmark all --runs 3 --checkout $checkout --out $OUT/$name > $OUT/$name.log 2>&1
    echo "$name exit=$? $(date -u +%H:%M)" ) 9> $GPU_LOCK
done
echo COMPARE-DONE
