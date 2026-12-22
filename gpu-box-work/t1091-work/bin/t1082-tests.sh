#!/bin/bash
# The new tests, CPU only: the engine's on bundled lavapipe, then the Scene package's suite.
WT=~/worktrees/streamlib/tat-1082-edit; OUT=~/worktrees/scratch/tat-1082; cd $WT || exit 1
export CARGO_BUILD_JOBS=4 RUST_TEST_THREADS=4 NEXTEST_TEST_THREADS=4
. ~/worktrees/t1091-work/bin/ci-gate.sh
cpu() { ( flock 9; run_cpu_job "$@" ) 9> $GPU_LOCK; }
until grep -q "BUILD DONE" ~/worktrees/logs/tat-1082-build.log; do sleep 2; done
mkdir -p target; cp -an ~/worktrees/streamlib/tat-1115/target/slang_compiler_cache ~/worktrees/streamlib/tat-1115/target/bundled_vulkan_driver target/ 2>/dev/null
cpu bash scripts/stage_slang_compiler_libraries.sh > $OUT/t-slang.log 2>&1; echo "tests: stage slang exit=$?"
if [ "$1" != engine ]; then
V=$WT/target/scene-venv
( cd packages/tatolab-scene; uv venv -q --python 3.12 $V && VIRTUAL_ENV=$V uv pip install -q pytest typing_extensions -e ../../sdk/tatolab-sdk && cpu env VIRTUAL_ENV=$V uvx maturin@1.9.6 develop -q ) > $OUT/t-scene-build.log 2>&1; echo "tests: scene build exit=$?"
( cd packages/tatolab-scene; cpu $V/bin/python -m pytest -q tests ) > $OUT/t-scene.log 2>&1; echo "tests: scene suite exit=$? $(tail -1 $OUT/t-scene.log)"
fi
D=$WT/target/bundled_vulkan_driver
cpu env VK_DRIVER_FILES=$D/lvp_icd.x86_64.json LD_LIBRARY_PATH=$D cargo nextest run --locked -p streamlib-engine --lib --features hardware-tests -E 'test(two_ticks_of_a_retained_program_in_flight) + test(a_retained_program) + test(a_refused_tick)' > $OUT/t-engine.log 2>&1; echo "tests: engine exit=$? $(grep -a Summary $OUT/t-engine.log | sed 's/^ *//')"
grep -aE "^error|FAIL \[" $OUT/t-engine.log | sort -u | head -5
echo "TESTS DONE"
