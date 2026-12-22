#!/usr/bin/env bash
# run.sh <log-name> <cmd...>: build.sh detached, then wait for the end line.
n=$1; log=~/worktrees/logs/tat-1095-$n.log; case $n in revert-*|chk-*) rm -f "$log";; *) [ -e "$log" ] && { echo "log name $n already used" >&2; exit 3; };; esac
setsid nohup ~/worktrees/scratch/tat-1095/build.sh "$@" >/dev/null 2>&1 &
