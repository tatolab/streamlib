#!/bin/bash
WT=~/worktrees/streamlib/tat-1115; cd $WT || exit 1; EV=$WT/target/ev-rebased; D=$WT/target/bundled_vulkan_driver
export CARGO_TARGET_DIR=$WT/target CARGO_BUILD_JOBS=4 RUST_TEST_THREADS=4 NEXTEST_TEST_THREADS=4
. ~/worktrees/t1091-work/bin/ci-gate.sh
cpu() { ( flock 9; run_cpu_job "$@" ) 9> $GPU_LOCK; }
SEL=$(python3 -c "
import re
m=re.search(r'TEST_BUILD_SELECTION: >-\n((?:\s{8}.*\n)+)',open('.github/workflows/ci.yml').read())
print(' '.join(l.strip() for l in m.group(1).splitlines()))")
L="VK_DRIVER_FILES=$D/lvp_icd.x86_64.json LD_LIBRARY_PATH=$D"
for i in 1 2 3 4 5; do cpu env $L cargo nextest run --locked --profile ci $SEL -E 'test(every_capture_device_the_arm_lists)' > $EV/audio-$i.log 2>&1; echo "audio alone $i exit=$? $(grep -a Summary $EV/audio-$i.log | sed 's/^ *//')"; done
cpu env $L cargo nextest run --locked --profile ci $SEL > $EV/ci-2.log 2>&1; echo "ci profile rerun exit=$? $(grep -a Summary $EV/ci-2.log | sed 's/^ *//')"; grep -aE "^\s+(FAIL|SIGSEGV|SIGABRT|TIMEOUT) \[" $EV/ci-2.log | sort -u | head
echo "RERUN DONE"
