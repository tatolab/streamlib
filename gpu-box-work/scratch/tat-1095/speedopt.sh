#!/usr/bin/env bash
# speedopt.sh: speed.sh's measurement from an optimized build, main first in odd rounds and the branch first in even ones
T=a_helpers_wait_for_its_tick_answer_on_and_off_the_beat_is_measured
B=~/worktrees/tat-1095; M=~/worktrees/tat-1095-main
C="cargo nextest run --locked --cargo-profile release -p streamlib-engine --features streamlib-engine/hardware-tests --lib"
for d in $B $M; do cd $d; echo "tree $d $(git rev-parse HEAD) changed $(git status --short | wc -l)"; $C --no-run 2>&1 | tail -2; [ ${PIPESTATUS[0]} = 0 ] || { echo build failed $d; exit 1; }; done
for i in $(seq 1 ${N:-5}); do [ $((i%2)) = 1 ] && o="$M $B" || o="$B $M"; for d in $o; do cd $d; echo "=== round $i ${d##*/} $(date +%T) load $(cut -d' ' -f1 /proc/loadavg)"; $C --run-ignored all --no-capture -E "test($T)" 2>&1 | grep -E "median_us|Summary|FAIL"; done; done
