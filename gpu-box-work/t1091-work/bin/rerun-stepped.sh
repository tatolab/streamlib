#!/bin/bash
# After TAT-1084's verification: rerun the one timing test 5x with the ci profile, alone.
WT=~/worktrees/streamlib/tat-1083; EV=$WT/target/ev
until grep -q "VERIFY DONE" $EV/verify-run.log 2>/dev/null; do sleep 60; done
cd $WT; export CARGO_TARGET_DIR=$WT/target
D=$WT/target/bundled_vulkan_driver
SEL=$(python3 - <<'PY'
import re;t=open('.github/workflows/ci.yml').read()
m=re.search(r'TEST_BUILD_SELECTION: >-\n((?:\s{8}.*\n)+)',t);print(' '.join(m.group(1).split()))
PY
)
for i in 1 2 3 4 5; do
  flock ~/worktrees/t1091-work/gpu.lock env VK_DRIVER_FILES=$D/lvp_icd.x86_64.json LD_LIBRARY_PATH=$D cargo nextest run --locked --profile ci $SEL -E 'test(a_stepped_project_runs_exactly_its_steps_faster_than_real_time_stamped_on_each_step)' > $EV/stepped-rerun-fix1-$i.log 2>&1
  echo "rerun $i exit=$? $(grep Summary $EV/stepped-rerun-fix1-$i.log | sed 's/^ *//')" >> $EV/stepped-rerun-fix1.txt
done
echo "RERUN DONE" >> $EV/stepped-rerun-fix1.txt
