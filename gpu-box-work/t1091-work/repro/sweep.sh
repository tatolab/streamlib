#!/usr/bin/env bash
# usage: sweep.sh <binary> <label> <runs-per-delay> <delay...>
set -u
bin=$1; label=$2; n=$3; shift 3
out=~/worktrees/t1091-work/repro/$label; mkdir -p "$out"
export RUST_BACKTRACE=1 STREAMLIB_VULKAN_SYNC_VALIDATION=1 STREAMLIB_VULKAN_VALIDATION_ABORT_ON_ERROR=1
T=core::runtime::runtime::tests::loaded_projects_shutdown_and_wait_tests::a_forced_machine_shutdown_abandons_a_held_native_callback_an_unload_is_waiting_on
cd ~/worktrees/streamlib/main-repro-shutdown
for d in "$@"; do
  ok=0; bad=0
  for i in $(seq 1 "$n"); do
    while pgrep -x cargo-nextest >/dev/null; do timeout 5 tail -f /dev/null; done
    STREAMLIB_REPRO_NODE_THREAD_END_DELAY_MS=$d "$bin" --exact "$T" --nocapture > "$out/d$d-$i.log" 2>&1
    rc=$?
    if [ $rc -eq 0 ]; then ok=$((ok+1)); rm -f "$out/d$d-$i.log"; else bad=$((bad+1)); echo "delay=$d run=$i rc=$rc" >> "$out/failures.txt"; fi
  done
  echo "delay=${d}ms ok=$ok bad=$bad"
done
