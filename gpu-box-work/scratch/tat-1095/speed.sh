#!/usr/bin/env bash
# speed.sh: the tick-answer measurement, branch then main alternating, in one session, no validation
T=a_helpers_wait_for_its_tick_answer_on_and_off_the_beat_is_measured
B=~/worktrees/tat-1095; M=~/worktrees/tat-1095-main
C="cargo nextest run --locked -p streamlib-engine --features streamlib-engine/hardware-tests --lib --run-ignored all --no-capture"
for d in $B $M; do cd $d; echo "tree $d $(git rev-parse HEAD) changed $(git status --short | wc -l)"; ${C% --run-ignored all --no-capture} --no-run >/dev/null 2>&1 || { echo build failed $d; exit 1; }; done
for i in $(seq 1 ${N:-5}); do for d in $B $M; do cd $d; echo "=== round $i ${d##*/} $(date +%T) load $(cut -d' ' -f1 /proc/loadavg)"; $C -E "test($T)" 2>&1 | grep -vE "Compiling|Finished|^ *$|Nextest|Starting" | tail -30; done; done
