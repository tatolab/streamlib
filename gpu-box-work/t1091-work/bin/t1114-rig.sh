#!/bin/bash
# Moving cubes and 4k on the rig: main before PR 4373 against the PR, interleaved, with the GPU's other users sampled.
OUT=~/worktrees/scratch/tat-1114/rig; A=~/worktrees/streamlib/tat-1114; B=~/worktrees/streamlib/tat-1157-fix
mkdir -p $OUT
. ~/worktrees/t1091-work/bin/ci-gate.sh
cpu() { ( flock 9; run_cpu_job "$@" ) 9> $GPU_LOCK; }
for w in $A $B; do
  ( cd $w && CARGO_BUILD_JOBS=4 cpu cargo build -q -p xtask > $OUT/xtask-$(basename $w).log 2>&1 && CARGO_BUILD_JOBS=4 cpu cargo xtask build-runtime --release --machine-directories-under-a-test-root > $OUT/unit-$(basename $w).log 2>&1 )
  grep -qE "^(Error|error)" $OUT/unit-$(basename $w).log && { echo "unit build failed in $w"; exit 1; }
  echo "unit built in $w: $(command ls -l --time-style=+%H:%M $w/target/tatolab-runtime/bin/tatolabd | awk '{print $6}')"
done
for round in 1 2; do
 for P in virtual-set-50-materials-cubes-moving virtual-set-4k; do
  for point in after:$A before:$B; do
   name=${point%%:*}; checkout=${point#*:}; d=$OUT/$P/$name-$round; mkdir -p $OUT/$P
   ( take_gpu_turn_and_lock || exit 75
     ( while sleep 5; do nvidia-smi pmon -c 1 -s u 2>/dev/null | grep -v "^#"; done ) > $d.pmon 2>&1 & S=$!
     cd $A && echo "$P $name $round started $(date -u +%H:%M)" && timeout 3600 $A/target/debug/xtask stress-benchmark $P --runs 1 --first-frames-within-seconds 300 --checkout $checkout --out $d > $d.log 2>&1
     echo "$P $name $round exit=$? $(date -u +%H:%M)"; kill $S ) 9> $GPU_LOCK
  done
 done
done
echo RIG-DONE
