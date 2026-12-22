#!/usr/bin/env bash
# beside.sh: the new outside-writer tests and the held-trace tests side by side, N times, 3090 under sync validation
export STREAMLIB_VULKAN_SYNC_VALIDATION=1 STREAMLIB_VULKAN_VALIDATION_ABORT_ON_ERROR=1
F='test(a_pass_list_waits_for) | test(outside_it_left) | test(a_trace) | test(a_pass_list_reads) | test(a_list_) | test(a_pass_list_samples) | test(released_while)'
for i in $(seq 1 ${N:-10}); do
 out=$(cargo nextest run --locked --profile ci-synchronization-validation -p streamlib-engine --features streamlib-engine/hardware-tests --lib --no-fail-fast -E "$F" 2>&1); echo "RUN $i rc=$? $(grep Summary <<<"$out")"
 grep -E "(PASS|FAIL).*structures_released_while_a_trace" <<<"$out" | head -1; grep -E '^ +(FAIL|SIGABRT|TIMEOUT|FLAKY) ' <<<"$out" | sort -u; grep -A3 "panicked at" <<<"$out" | cut -c1-600 | head -10
done
