#!/usr/bin/env bash
# stress.sh WORKTREE PROJECT OUTNAME [extra args] : waits for a free GPU, runs one stress benchmark.
set -u
wt=$1; project=$2; out=$3; shift 3
until ! pgrep -x cargo-nextest >/dev/null && ! pgrep -x stress-benchmar >/dev/null && ! pgrep -x xtask >/dev/null; do sleep 5; done
cd "$wt" && export CARGO_TARGET_DIR=$PWD/target && unset TMPDIR
echo "start $(date +%T)"
cargo xtask stress-benchmark "$project" --out ~/worktrees/t1091-work/tat-1084-work/runs/$out "$@" > ~/worktrees/t1091-work/tat-1084-work/runs/$out.log 2>&1
echo "exit=$? $(date +%T)"
tail -20 ~/worktrees/t1091-work/tat-1084-work/runs/$out.log
