#!/usr/bin/env bash
# usage: loop.sh <worktree> <label> <count> [filter-expression]
set -u
wt=$1; label=$2; n=$3
filter=${4:-'test(=core::runtime::runtime::tests::loaded_projects_shutdown_and_wait_tests::a_forced_machine_shutdown_abandons_a_held_native_callback_an_unload_is_waiting_on)'}
out=~/worktrees/t1091-work/repro/$label
mkdir -p "$out"
cd "$wt"
export CARGO_TARGET_DIR=$wt/target CARGO_PROFILE_DEV_DEBUG=line-tables-only RUST_BACKTRACE=1 CARGO_TERM_COLOR=never
export STREAMLIB_VULKAN_SYNC_VALIDATION=1 STREAMLIB_VULKAN_VALIDATION_ABORT_ON_ERROR=1
export HARDWARE_TEST_SKIP_LINE_PREFIX="hardware test skipped, needing "
export HARDWARE_TEST_SKIP_LINE_REASONS="Vulkan Video|DMA-BUF modifiers|CUDA|a camera|an audio device|timeline semaphore export"
pass=0; fail=0
for i in $(seq 1 "$n"); do
  while pgrep -x cargo-nextest >/dev/null; do timeout 5 tail -f /dev/null; done
  cargo nextest run --locked --profile ci-synchronization-validation -p streamlib-engine \
    --features streamlib-engine/hardware-tests --lib -E "$filter" > "$out/run-$i.log" 2>&1
  rc=$?
  if [ $rc -eq 0 ]; then pass=$((pass+1)); rm -f "$out/run-$i.log"; else fail=$((fail+1)); echo "run $i rc=$rc"; fi
done
echo "$label: pass=$pass fail=$fail"
