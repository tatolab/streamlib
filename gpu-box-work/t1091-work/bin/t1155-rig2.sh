#!/bin/bash
. ~/worktrees/t1091-work/bin/ci-gate.sh
A=~/worktrees/streamlib/tat-1155; OUT=~/worktrees/scratch/tat-1155/rig; cd $A
sleep 5
( take_gpu_turn_and_lock || exit 75
  echo "rig2 started $(date -u +%H:%M)"
  timeout 3600 $A/target/debug/xtask stress-benchmark virtual-set-50-materials-cubes-moving --runs 3 --unpaced --out $OUT/second > $OUT/second.log 2>&1
  echo "rig2 exit=$? $(date -u +%H:%M)" ) 9> $GPU_LOCK
echo RIG2-DONE
