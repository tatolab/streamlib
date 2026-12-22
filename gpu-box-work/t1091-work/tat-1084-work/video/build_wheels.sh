#!/usr/bin/env bash
# build_wheels.sh TREE : the scene, h264 and moq wheels of worktree TREE, each in a target dir of
# its own (all three name their library `_native`, so one shared target dir mixes them up).
set -u
tree=$1; W=~/worktrees/t1091-work/tat-1084-work
cd ~/worktrees/streamlib/$tree
for pkg in tatolab-scene streamlib-h264 tatolab-moq; do
  CARGO_TARGET_DIR=$PWD/target/wheel-$pkg TMPDIR=$W/tmp uv build --wheel --out-dir $W/video/wheels-$tree packages/$pkg > $W/video/wheel-$tree-$pkg.log 2>&1
  echo "$tree $pkg exit=$?"
done
