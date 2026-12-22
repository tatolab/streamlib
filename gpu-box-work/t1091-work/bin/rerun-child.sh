#!/bin/bash
WT=~/worktrees/streamlib/tat-1083; EV=$WT/target/ev
until grep -q "VERIFY DONE" $EV/verify-run.log 2>/dev/null; do sleep 60; done
until grep -q "RERUN DONE" $EV/stepped-rerun-fix1.txt 2>/dev/null; do sleep 30; done
cd $WT; export CARGO_TARGET_DIR=$WT/target
for i in 1 2 3 4 5; do
  echo "load $(cut -d' ' -f1-3 /proc/loadavg)" >> $EV/child-rerun.txt
  flock ~/worktrees/t1091-work/gpu.lock env STREAMLIB_VULKAN_SYNC_VALIDATION=1 cargo nextest run --locked --profile ci-synchronization-validation -p streamlib-engine --lib -E 'test(a_child_a_previous_run_left_behind_is_ended_before_a_new_one_starts)' > $EV/child-rerun-$i.log 2>&1
  echo "rerun $i exit=$? $(grep Summary $EV/child-rerun-$i.log | sed 's/^ *//')" >> $EV/child-rerun.txt
done
echo "RERUN DONE" >> $EV/child-rerun.txt
