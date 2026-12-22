#!/bin/bash
# The wait counter end to end, CPU only: wire types, engine (bundled lavapipe), wheel, benchmark, Scene.
WT=~/worktrees/streamlib/tat-1082-edit; OUT=~/worktrees/scratch/tat-1082; cd $WT || exit 1
export CARGO_BUILD_JOBS=4 RUST_TEST_THREADS=4 NEXTEST_TEST_THREADS=4
. ~/worktrees/t1091-work/bin/ci-gate.sh
cpu() { ( flock 9; run_cpu_job "$@" ) 9> $GPU_LOCK; }
D=$WT/target/bundled_vulkan_driver; V=$WT/target/scene-venv; VK="env VK_DRIVER_FILES=$D/lvp_icd.x86_64.json LD_LIBRARY_PATH=$D"
say() { echo "counter: $1 exit=$2 $(grep -aE 'Summary|passed|failed' $OUT/c-$1.log | tail -1 | sed 's/^ *//')"; grep -aE "^error|FAIL \[|^FAILED" $OUT/c-$1.log | sort -u | head -8; }
cpu cargo nextest run --locked -p streamlib-ipc-types -p xtask > $OUT/c-wire-and-xtask.log 2>&1; say wire-and-xtask $?
cpu $VK cargo nextest run --locked -p streamlib-engine --lib --features hardware-tests -E 'test(subprocess_escalate) + test(subprocess_bridge) + test(frame_program)' > $OUT/c-engine.log 2>&1; say engine $?
cpu cargo nextest run --locked -p streamlib-python-wheel -E 'test(frame_program) + test(pass_list)' > $OUT/c-wheel.log 2>&1; say wheel $?
( cd packages/tatolab-scene; cpu env VIRTUAL_ENV=$V uvx maturin@1.9.6 develop -q; cpu $V/bin/python -m pytest -q tests ) > $OUT/c-scene.log 2>&1; say scene $?
echo "COUNTER DONE"
