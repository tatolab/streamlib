#!/usr/bin/env bash
# stress_straced.sh WORKTREE PROJECT NAME DELAY : a stress run with its helpers straced for 8 s, DELAY s after they start.
set -u
wt=$1; project=$2; name=$3; delay=$4
S=~/worktrees/t1091-work/tat-1084-work/strace
until ! pgrep -x cargo-nextest >/dev/null && ! pgrep -x stress-benchmar >/dev/null && ! pgrep -x xtask >/dev/null; do sleep 5; done
cd "$wt" && export CARGO_TARGET_DIR=$PWD/target && unset TMPDIR
echo "started $(date +%T)" > $S/$name.when
cargo xtask stress-benchmark "$project" --warm-up-seconds $((delay + 30)) --out ~/worktrees/t1091-work/tat-1084-work/runs/straced-$name > $S/$name.xtask.log 2>&1 &
root=$!
$S/attach.sh $root $S/$name "$delay" 8
wait $root; echo "xtask exit=$?" >> $S/$name.when
