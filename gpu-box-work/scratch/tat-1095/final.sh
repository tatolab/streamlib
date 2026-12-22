#!/usr/bin/env bash
# final.sh <tag>: gate, full lavapipe, full 3090, repeats, on the committed HEAD
s=~/worktrees/scratch/tat-1095; t=$1; cd $s
while pgrep -x python3 >/dev/null && ps -eo args | grep -q "^python3 reverts.py"; do sleep 3; done
[ "$(git -C ~/worktrees/tat-1095 status --short | wc -l)" = 0 ] || { echo dirty; exit 1; }
w(){ ./w.sh "$@"; while ! grep -q "^== rc\|^no turn" ~/worktrees/logs/tat-1095-$1.log; do sleep 5; done; }
BASE=origin/main w gate-$t bash $s/gate.sh; grep -q "GATES fail=0" ~/worktrees/logs/tat-1095-gate-$t.log || { echo "gate failed"; exit 1; }
E1="STREAMLIB_VULKAN_SYNC_VALIDATION=1 STREAMLIB_VULKAN_VALIDATION_ABORT_ON_ERROR=1"; L=$HOME/worktrees/scratch/tat-1154/lvp
C="cargo nextest run --locked --profile ci-synchronization-validation -p streamlib-engine --lib --no-fail-fast"
w lvp-$t env VK_DRIVER_FILES=$L/lvp_icd.x86_64.json LD_LIBRARY_PATH=$L $E1 $C
w hw-$t env $E1 $C --features streamlib-engine/hardware-tests
ALONE=20 WIDE=5 w repeat-$t bash $s/repeat.sh
echo done
