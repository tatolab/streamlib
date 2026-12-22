#!/bin/bash
# PR 4369 review fix: the new tests, each with its fix reverted by a file copy, then the wheel and claim-table crates and the lavapipe lane.
. ~/worktrees/t1091-work/bin/ci-gate.sh
A=~/worktrees/streamlib/tat-1156-oneoff; OUT=~/worktrees/scratch/tat-1156/rfix; cd $A; export CARGO_BUILD_JOBS=4
W=sdk/streamlib-python-wheel/src/python_helper_process_pixel_exchange/pooled_gpu_frame_claims.rs
C=runtime/streamlib-gpu-frame-import-client/src/gpu_pool_claim_tables_of_this_importer.rs
NEW='test(/a_read_only_capsule_over_a_tensor_of_no_pool|a_read_only_tensor_capsule_waits|a_tensor_frame_read_through/)'
( take_gpu_turn_and_lock || exit 75
  nice -n 19 cargo nextest run -p streamlib-python-wheel --lib -j4 --no-fail-fast -E "$NEW" > $OUT/new.log 2>&1; echo "new exit=$?"
  cp $W $OUT/w.keep; git show HEAD:$W > $W
  # keep the shared helper the read-only wait calls, minus the one-off map
  python3 - $W <<'P'
import sys
p=sys.argv[1]; s=open(p).read()
s=s.replace('''    pub(crate) fn descriptor_of_the_pooled_gpu_frame_named(''','''    #[cfg(target_os = "linux")]
    pub(crate) fn latest_run_completion_of_the_tensor_named(&self, surface_id: &str) -> u64 {
        self.descriptor_of_the_pooled_gpu_frame_named(surface_id)
            .map_or(0, |descriptor| descriptor.timeline_value)
    }

    pub(crate) fn descriptor_of_the_pooled_gpu_frame_named(''',1)
open(p,'w').write(s)
P
  nice -n 19 cargo nextest run -p streamlib-python-wheel --lib -j4 --no-fail-fast -E "$NEW" > $OUT/revert-wheel.log 2>&1; echo "revert wheel exit=$?"
  cp $OUT/w.keep $W
  cp $C $OUT/c.keep; sed -i 's/frame.timeline_value = frame.timeline_value.max(timeline_value);/frame.timeline_value = timeline_value;/' $C
  nice -n 19 cargo nextest run -p streamlib-gpu-frame-import-client -j4 -E 'test(/never_lowers/)' > $OUT/revert-claims.log 2>&1; echo "revert claims exit=$?"
  cp $OUT/c.keep $C
  git status --short
  nice -n 19 cargo nextest run -p streamlib-python-wheel --lib -j4 --no-fail-fast > $OUT/wheel.log 2>&1; echo "wheel exit=$?"
  nice -n 19 cargo nextest run -p streamlib-gpu-frame-import-client -j4 > $OUT/claims.log 2>&1; echo "claims exit=$?"
  L=~/worktrees/scratch/tat-1154/lvp
  VK_DRIVER_FILES=$L/lvp_icd.x86_64.json LD_LIBRARY_PATH=$L STREAMLIB_VULKAN_SYNC_VALIDATION=1 STREAMLIB_VULKAN_VALIDATION_ABORT_ON_ERROR=1 nice -n 19 cargo nextest run --profile ci-synchronization-validation -p streamlib-engine --lib --features streamlib-engine/hardware-tests -j4 > $OUT/lane.log 2>&1; echo "lane exit=$?"
  nice -n 19 cargo clippy --no-deps -p streamlib-python-wheel -p streamlib-gpu-frame-import-client --lib --tests -j4 -- -A clippy::disallowed_macros -D warnings > $OUT/clippy.log 2>&1; echo "clippy exit=$?"
) 9> $GPU_LOCK
for f in new revert-wheel revert-claims wheel claims lane; do echo "== $f"; grep -E "Summary|^ +FAIL|SIGABRT" $OUT/$f.log | sort -u | head -6; done
echo RFIX-DONE
