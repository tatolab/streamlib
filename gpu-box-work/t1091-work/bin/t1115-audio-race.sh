#!/bin/bash
WT=~/worktrees/streamlib/tat-1115; cd $WT || exit 1; EV=$WT/target/ev-rebased; D=$WT/target/bundled_vulkan_driver
export CARGO_TARGET_DIR=$WT/target CARGO_BUILD_JOBS=4 RUST_TEST_THREADS=4
. ~/worktrees/t1091-work/bin/ci-gate.sh
cpu() { ( flock 9; run_cpu_job "$@" ) 9> $GPU_LOCK; }
SEL=$(python3 -c "
import re
m=re.search(r'TEST_BUILD_SELECTION: >-\n((?:\s{8}.*\n)+)',open('.github/workflows/ci.yml').read())
print(' '.join(l.strip() for l in m.group(1).splitlines()))")
for T in 4 1; do for i in 1 2 3 4 5 6; do
cpu env VK_DRIVER_FILES=$D/lvp_icd.x86_64.json LD_LIBRARY_PATH=$D cargo nextest run --locked --profile ci $SEL --test-threads $T --no-fail-fast -E 'binary(audio_arm_opens_each_capture_device_it_lists)' > $EV/race-$T-$i.log 2>&1
echo "threads=$T run $i exit=$? $(grep -a Summary $EV/race-$T-$i.log | sed 's/^ *//') $(grep -aoE 'fixture-audio-sink.monitor.: (did not open|delivered no block)' $EV/race-$T-$i.log | sort -u | head -1)"
done; done
