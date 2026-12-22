#!/usr/bin/env bash
# unit-of-tree.sh <unit-dir-name> [patch.py]: the release unit of $TREE as it stands (patched for the build, then unpatched)
cd $TREE; cp -a runtime/streamlib-engine/src ~/worktrees/scratch/tat-1095/src-kept
[ -n "${2:-}" ] && { python3 $2 $TREE || exit 1; }
cargo xtask build-runtime --release --machine-directories-under-a-test-root; r=$?
[ -n "${2:-}" ] && { rsync -a --delete ~/worktrees/scratch/tat-1095/src-kept/ runtime/streamlib-engine/src/; }
rm -rf ~/worktrees/scratch/tat-1095/src-kept
[ $r = 0 ] && { rm -rf target/$1; cp -a target/tatolab-runtime target/$1; }; echo "unit $1 rc=$r"; exit $r
