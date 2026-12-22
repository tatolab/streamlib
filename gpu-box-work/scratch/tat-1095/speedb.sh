#!/usr/bin/env bash
# speedb.sh [cargo flags]: the tick-answer measurement over PR B, part A and main, the order rotating each round, no validation
T=a_helpers_wait_for_its_tick_answer_on_and_off_the_beat_is_measured
W=~/worktrees; O=("$W/tat-1095" "$W/tat-1095-a" "$W/tat-1095-main")
C="cargo nextest run --locked $* -p streamlib-engine --features streamlib-engine/hardware-tests --lib"
for d in "${O[@]}"; do cd $d; echo "tree $d $(git rev-parse HEAD) changed $(git status --short | wc -l)"; $C --no-run 2>&1 | tail -1; [ ${PIPESTATUS[0]} = 0 ] || { echo build failed $d; exit 1; }; case "$*" in *release*) cp -an $d/target/slang_compiler $d/target/release/deps/_slang_compiler;; esac; done
for i in $(seq 1 ${N:-5}); do for k in 0 1 2; do d=${O[$(((i+k)%3))]}; cd $d; echo "=== round $i ${d##*/} $(date +%T) load $(cut -d' ' -f1 /proc/loadavg)"; $C --run-ignored all --no-capture -E "test($T)" 2>&1 | grep -E "TIMER|median_us|Summary|FAIL|panicked"; done; done
