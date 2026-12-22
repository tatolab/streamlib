#!/usr/bin/env bash
# finalb.sh <tag>: everything that must be true of the committed HEAD, one job after another
s=~/worktrees/scratch/tat-1095; t=$1; cd $s; b=~/worktrees/tat-1095
[ "$(git -C $b status --short | wc -l)" = 0 ] || { echo dirty; exit 1; }
say(){ echo "$(date +%T) $*"; }
w(){ ./w.sh "$@" >/dev/null; while ! grep -q "^== rc\|^no turn" ~/worktrees/logs/tat-1095-$1.log; do sleep 5; done; say "$1 $(grep '^== HEAD' ~/worktrees/logs/tat-1095-$1.log | cut -c1-40) $(grep -E '^ +Summary|^GATES' ~/worktrees/logs/tat-1095-$1.log | tail -1) $(tail -1 ~/worktrees/logs/tat-1095-$1.log)"; }
say "HEAD $(git -C $b rev-parse HEAD)"
BASE=686e4086 w gate-$t bash $s/gate.sh; grep -q "GATES fail=0" ~/worktrees/logs/tat-1095-gate-$t.log || { say "gate failed"; exit 1; }
E1="STREAMLIB_VULKAN_SYNC_VALIDATION=1 STREAMLIB_VULKAN_VALIDATION_ABORT_ON_ERROR=1"; L=$HOME/worktrees/scratch/tat-1154/lvp
C="cargo nextest run --locked --profile ci-synchronization-validation -p streamlib-engine --lib --no-fail-fast"
w lvp-$t env VK_DRIVER_FILES=$L/lvp_icd.x86_64.json LD_LIBRARY_PATH=$L $E1 $C
w hw-$t env $E1 $C --features streamlib-engine/hardware-tests
w pictures-$t bash $s/pictures.sh
ABORT=1 python3 revertsb.py > revb-$t.txt 2>&1; say "reverts $(grep -c '^#' revb-$t.txt) dirty $(git -C $b status --short | wc -l)"
say done
