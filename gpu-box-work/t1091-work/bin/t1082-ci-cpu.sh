#!/bin/bash
# The CI test profile, then sync validation, on bundled lavapipe. CPU only.
WT=~/worktrees/streamlib/tat-1082-edit; O=~/worktrees/scratch/tat-1082; cd $WT || exit 1
export CARGO_BUILD_JOBS=4 NEXTEST_TEST_THREADS=4
. ~/worktrees/t1091-work/bin/ci-gate.sh
cpu() { ( flock 9; run_cpu_job "$@" ) 9> $GPU_LOCK; }
SEL=$(python3 -c "
import re
t=open('.github/workflows/ci.yml').read()
m=re.search(r'TEST_BUILD_SELECTION: >-\n((?:\s{8}.*\n)+)',t)
print(' '.join(l.strip() for l in m.group(1).splitlines()))")
D=$WT/target/bundled_vulkan_driver; L="VK_DRIVER_FILES=$D/lvp_icd.x86_64.json LD_LIBRARY_PATH=$D"
run() { cpu env $L $3 cargo nextest run --locked --no-fail-fast --profile $2 $SEL > $O/$1.log 2>&1; echo "$1 exit=$? $(grep -a Summary $O/$1.log | sed 's/^ *//')"; grep -aE "^\s+(FAIL|SIGSEGV|SIGABRT|TIMEOUT) \[" $O/$1.log | sort -u | head; }
run ci-profile ci ""
run ci-sync ci-synchronization-validation "STREAMLIB_VULKAN_SYNC_VALIDATION=1 STREAMLIB_VULKAN_VALIDATION_ABORT_ON_ERROR=1"
echo "CI CPU DONE"
