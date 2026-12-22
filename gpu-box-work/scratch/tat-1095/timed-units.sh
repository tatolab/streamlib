#!/usr/bin/env bash
# timed-units.sh <unit-dir-name> <patch.py> <tree>...: patch each tree, build its release unit, keep it under target/<name>, restore the tree
unit=$1 patch=$2; shift 2
for t in "$@"; do cd ~/worktrees/$t || exit 1
  [ -z "$(git status --short)" ] || { echo "$t is not clean"; exit 1; }
  python3 $patch ~/worktrees/$t && cargo xtask build-runtime --release --machine-directories-under-a-test-root; r=$?
  git diff > ~/worktrees/scratch/tat-1095/$unit-$t.diff; git add -AN; git diff > ~/worktrees/scratch/tat-1095/$unit-$t.diff; git reset -q; git checkout -q -- .; git clean -fdq runtime
  [ $r = 0 ] && { rm -rf target/$unit; cp -a target/tatolab-runtime target/$unit; }
  echo "unit $unit $t rc=$r clean=$(git status --short | wc -l) $(date +%T)"; [ $r = 0 ] || exit $r
done
