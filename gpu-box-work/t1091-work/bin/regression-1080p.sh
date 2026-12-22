#!/bin/bash
# 3 stress runs of virtual-set-1080p at each commit between 3f94ff989 and 4d1585e21, after follow-up 2's verification.
OUT=~/worktrees/t1091-work/regression-1080p; LOG=$OUT/run.log
WT=~/worktrees/streamlib/main-repro-shutdown
gpu_free() { while pgrep -x cargo-nextest >/dev/null || pgrep -x xtask >/dev/null || pgrep -x tatolabd >/dev/null || pgrep -x Runner.Worker >/dev/null; do sleep 30; done; }
cd $WT || exit 1
export CARGO_TARGET_DIR=$WT/target
for c in 3f94ff989 f2f6bae87 4d1585e21; do
  echo "== $c $(date +%H:%M:%S)" >> $LOG
  git checkout -q --detach $c || { echo "checkout $c failed" >> $LOG; continue; }
  bash scripts/stage_slang_compiler_libraries.sh > $OUT/stage-$c.log 2>&1
  cargo xtask build-runtime --release --machine-directories-under-a-test-root > $OUT/build-$c.log 2>&1; echo "build exit=$?" >> $LOG
  rm -rf $OUT/dist-$c; uv build --wheel --out-dir $OUT/dist-$c sdk/tatolab-sdk > $OUT/wheel-$c.log 2>&1; echo "wheel exit=$?" >> $LOG
  (cd tests/project-on-runtime && UV_FIND_LINKS=$OUT/dist-$c uv sync --frozen) > $OUT/sync-$c.log 2>&1; echo "sync exit=$?" >> $LOG
  for r in 1 2 3; do
    gpu_free
    rm -rf $OUT/$c-run$r
    env -u TMPDIR CARGO_TARGET_DIR=$WT/target-stress-scene timeout 900 cargo xtask stress-benchmark virtual-set-1080p --out $OUT/$c-run$r > $OUT/bench-$c-$r.log 2>&1
    echo "run $r exit=$? $(date +%H:%M:%S)" >> $LOG
  done
done
git checkout -q --detach 3f94ff989
echo "REGRESSION RUNS DONE $(date +%H:%M:%S)" >> $LOG
touch $OUT/DONE
