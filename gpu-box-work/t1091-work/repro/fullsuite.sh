#!/usr/bin/env bash
# usage: fullsuite.sh <worktree> <label>  -- the CI step's command, verbatim, with its env
set -u
wt=$1; label=$2
out=~/worktrees/t1091-work/repro/$label.log
cd "$wt"
export CARGO_TARGET_DIR=$wt/target CARGO_PROFILE_DEV_DEBUG=line-tables-only RUST_BACKTRACE=1 CARGO_TERM_COLOR=never
export STREAMLIB_VULKAN_SYNC_VALIDATION=1 STREAMLIB_VULKAN_VALIDATION_ABORT_ON_ERROR=1
export HARDWARE_TEST_SKIP_LINE_PREFIX="hardware test skipped, needing "
export HARDWARE_TEST_SKIP_LINE_REASONS="Vulkan Video|DMA-BUF modifiers|CUDA|a camera|an audio device|timeline semaphore export"
while pgrep -x cargo-nextest >/dev/null; do timeout 5 tail -f /dev/null; done
cargo nextest run --locked --profile ci-synchronization-validation -p streamlib-engine --features streamlib-engine/hardware-tests --lib > "$out" 2>&1
echo "$label rc=$?"
grep -E "^\s+(SIGABRT|SIGSEGV|FAIL|TIMEOUT)" "$out" | sort | uniq | head -20
grep -E "^\s+Summary" "$out"
