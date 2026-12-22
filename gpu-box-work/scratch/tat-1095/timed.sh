#!/usr/bin/env bash
# timed.sh <label> <extra cargo flags>: apply the timers to both trees, measure alternating, restore both
s=~/worktrees/scratch/tat-1095; B=~/worktrees/tat-1095; M=~/worktrees/tat-1095-main
T=a_helpers_wait_for_its_tick_answer_on_and_off_the_beat_is_measured
for d in $B $M; do cd $d; [ "$(git status --short | wc -l)" = 0 ] || { echo dirty $d; exit 1; }; done
restore(){ for d in $B $M; do git -C $d checkout -q -- runtime; echo "restored $d changed $(git -C $d status --short | wc -l)"; done; }
trap restore EXIT
for d in $B $M; do python3 $s/timers.py $d || exit 1; done
C="cargo nextest run --locked $1 -p streamlib-engine --features streamlib-engine/hardware-tests --lib"
for d in $B $M; do cd $d; echo "tree $d"; $C --no-run 2>&1 | grep -E "^error|-->|Finished"; [ ${PIPESTATUS[0]} = 0 ] || exit 1; done
for i in 1 2 3; do for d in $M $B; do cd $d; echo "=== round $i ${d##*/} load $(cut -d' ' -f1 /proc/loadavg)"; $C --run-ignored all --no-capture -E "test($T)" 2>&1 | grep -E "TIMER|median_us|FAIL"; done; done
