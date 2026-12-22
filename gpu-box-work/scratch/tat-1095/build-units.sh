#!/usr/bin/env bash
# build-units.sh: the release runtime unit of main, then of part A reusing main's outside crates
W=~/worktrees; b(){ cd $1; echo "tree $1 $(git rev-parse HEAD) changed $(git status --short | wc -l) $(date +%T)"; cargo xtask build-runtime --release --machine-directories-under-a-test-root; local r=$?; echo "unit $1 rc=$r $(date +%T)"; return $r; }
b $W/tat-1095-main || exit 1
[ -d $W/tat-1095-a/target/release ] || cp -a --reflink=auto $W/tat-1095-main/target/release $W/tat-1095-a/target/release
b $W/tat-1095-a
