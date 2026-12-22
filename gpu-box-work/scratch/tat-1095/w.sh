#!/usr/bin/env bash
# w.sh <name> <cmd..>: run under the lock and wait up to 590 s
if [ "$#" -gt 1 ]; then ~/worktrees/scratch/tat-1095/run.sh "$@" || exit 3; fi
sleep 2
for i in $(seq 1 117); do grep -q "^== rc\|^no turn" ~/worktrees/logs/tat-1095-$1.log 2>/dev/null && { tail -1 ~/worktrees/logs/tat-1095-$1.log; exit; }; sleep 5; done; echo still running
