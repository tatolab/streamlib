#!/bin/bash
# The speed gate on current main, then on the same build with Scene Render sleeping 5 ms a frame.
WT=~/worktrees/streamlib/tat-1086-proof; OUT=~/worktrees/scratch/tat-1086-proof; P=virtual-set-1080p
cd $WT || exit 1
export CARGO_TARGET_DIR=$WT/target CARGO_BUILD_JOBS=4
. ~/worktrees/t1091-work/bin/ci-gate.sh
cpu() { ( flock 9; run_cpu_job "$@" ) 9> $GPU_LOCK; }
echo "code under test: $(git rev-parse --short HEAD)"
cpu bash scripts/stage_slang_compiler_libraries.sh > $OUT/slang.log 2>&1; echo "stage slang exit=$?"
cpu cargo xtask build-runtime --release --machine-directories-under-a-test-root > $OUT/build.log 2>&1; B=$?; echo "release build exit=$B"; [ $B = 0 ] || { echo "PROOF STOPPED"; exit 1; }
D=$WT/tests/project-on-runtime/stress-projects; args=(); for b in $D/rig-baseline-*.json; do args+=(--compare-against $b); done
gate() { take_gpu_turn_and_lock || { echo "STOPPED"; return 75; }
  echo "$1 started $(date +%T)"; timeout 1500 $WT/target/debug/xtask stress-benchmark $P --unpaced --first-frames-within-seconds 300 --stress-set $D/stress-set.json "${args[@]}" --out $OUT/$1 > $OUT/$1.log 2>&1
  echo "$1 gate exit=$? $(grep -aE '^Error' $OUT/$1.log)"; } 
( gate normal ) 9> $GPU_LOCK
python3 - <<'PY'
p='packages/tatolab-scene/python/tatolab/scene/scene_render.py'
s=open(p).read(); a='        with timed(ctx, "whole frame"):\n'
assert s.count(a)==1; open(p,'w').write(s.replace(a,a+'            time.sleep(0.005)\n'))
PY
echo "slowdown: $(git diff --stat | tail -1)"; git diff > $OUT/slowdown.patch
( gate slowed ) 9> $GPU_LOCK
git checkout -q -- packages; echo "PROOF DONE, tree clean: $([ -z "$(git status --porcelain)" ] && echo yes || echo no)"
