#!/usr/bin/env bash
# repeat.sh: the refused-copy test alone 20 times, then lvp1's filter 5 times, lavapipe under sync validation
export VK_DRIVER_FILES=$HOME/worktrees/scratch/tat-1154/lvp/lvp_icd.x86_64.json LD_LIBRARY_PATH=$HOME/worktrees/scratch/tat-1154/lvp STREAMLIB_VULKAN_SYNC_VALIDATION=1 STREAMLIB_VULKAN_VALIDATION_ABORT_ON_ERROR=1
t="cargo nextest run --locked --profile ci-synchronization-validation -p streamlib-engine --lib --no-fail-fast"
wide='test(render_graph) | test(pass_list) | test(pass_lowering) | test(a_trace) | test(outside_it_left) | test(texture_ring) | test(conversion_stage) | test(surface_color_conversion) | test(graphics) | test(mip_chain)'
echo "tree $PWD $(git rev-parse HEAD)"
${t% --no-fail-fast} --no-run || exit 1
one(){ local out rc; out=$($t -E "$2" 2>&1); rc=$?; echo "RUN $1 rc=$rc $(grep -E 'Summary' <<<"$out" | tail -1)"; grep -E '^ +(FAIL|SIGABRT|TIMEOUT|FLAKY) ' <<<"$out" | sort -u; [ $rc = 0 ] || echo "$out" | grep -A3 "panicked at" | cut -c1-300 | head -12; }
for i in $(seq 1 ${ALONE:-20}); do one alone-$i 'test(a_batch_copy_of_a_surface_nothing_wrote_is_refused)'; done
for i in $(seq 1 ${WIDE:-5}); do one wide-$i "$wide"; done
