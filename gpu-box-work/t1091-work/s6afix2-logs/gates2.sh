#!/bin/bash
cd ~/worktrees/streamlib/t1091s6afix2
L=~/worktrees/t1091-work/s6afix2-logs
export CARGO_TARGET_DIR=$PWD/target
unset TMPDIR
gpu_free() { while pgrep -x cargo-nextest >/dev/null || pgrep -x stress-benchmar >/dev/null; do sleep 15; done; }
echo "commit=$(git rev-parse --short HEAD)"
X="--exclude streamlib-adapter-skia --exclude tatolab-vulkanalia --exclude tatolab-vulkanalia-sys --exclude tatolab-vulkanalia-vma"
cargo fmt --all -- --check; echo "fmt=$?"
cargo clippy --locked --keep-going --workspace --lib --bins --no-deps $X -- -D warnings > $L/clippy1.log 2>&1; echo "clippy1=$?"; grep -E "^(error|warning)" -A6 $L/clippy1.log | head -20
cargo clippy --locked --keep-going --workspace --tests --examples --benches --no-deps $X -- -A clippy::disallowed_macros -D warnings > $L/clippy2.log 2>&1; echo "clippy2=$?"; grep -E "^(error|warning)" -A6 $L/clippy2.log | head -20
echo "----- check-all-source-gates -----"
cargo xtask check-all-source-gates 2>&1 | sed 's/\x1b\[[0-9;]*m//g' | grep -E "PASS|FAIL|passed|failed"; echo "gates=${PIPESTATUS[0]}"
echo "----- run-structure-lints -----"
bash scripts/run-structure-lints.sh 2>&1 | grep -E "^(PASS|FAIL)|lints failed|over 1000"; echo "structure=${PIPESTATUS[0]}"
F="test(/subprocess_escalate::|pass_declaration::|pass_lowering|pass_recording|frame_program|frames_in_flight|acquisition|texture_pool|subprocess_bridge::|iceoryx2::/)"
A="test(/refused_tick_keeps|held_for_the_pass_lists_tests|textures_the_engine_holds_for_a_list_tests|texture_not_held|unnamed_import|across_frames|delta_refused|imported_storage_buffer|imported_frame_tests|frame_past_the_budget/)"
D=$PWD/target/bundled_vulkan_driver
cargo nextest list --workspace -E "$F" > /dev/null 2>&1
gpu_free
echo "----- this follow-up's tests and 6c's resolution and refusal tests, rig -----"
STREAMLIB_VULKAN_SYNC_VALIDATION=1 STREAMLIB_VULKAN_VALIDATION_ABORT_ON_ERROR=1 cargo nextest run -p streamlib-engine --lib -j 2 --no-fail-fast -E "$A" > $L/affected.log 2>&1; echo "affected=$?"; grep -E "^\s+(FAIL|SIGSEGV|SIGABRT|TIMEOUT)" $L/affected.log | sort -u | head; tail -n 1 $L/affected.log
gpu_free
echo "----- GPU filter, rig -----"
STREAMLIB_VULKAN_SYNC_VALIDATION=1 STREAMLIB_VULKAN_VALIDATION_ABORT_ON_ERROR=1 cargo nextest run --workspace -j 2 --no-fail-fast -E "$F" > $L/gpu-rig.log 2>&1; echo "rig=$?"; grep -E "^\s+(FAIL|SIGSEGV|SIGABRT|TIMEOUT)" $L/gpu-rig.log | sort -u | head; tail -n 1 $L/gpu-rig.log
gpu_free
echo "----- GPU filter, lavapipe -----"
VK_DRIVER_FILES=$D/lvp_icd.x86_64.json LD_LIBRARY_PATH=$D STREAMLIB_VULKAN_SYNC_VALIDATION=1 STREAMLIB_VULKAN_VALIDATION_ABORT_ON_ERROR=1 cargo nextest run --workspace -j 2 --no-fail-fast -E "$F" > $L/gpu-lvp.log 2>&1; echo "lvp=$?"; grep -E "^\s+(FAIL|SIGSEGV|SIGABRT|TIMEOUT)" $L/gpu-lvp.log | sort -u | head; tail -n 1 $L/gpu-lvp.log
cargo xtask build-runtime --machine-directories-under-a-test-root > $L/build-runtime.log 2>&1; echo "build=$?"
rm -rf $L/tatolab-sdk-dist; uv build -q --wheel --out-dir $L/tatolab-sdk-dist sdk/tatolab-sdk
export UV_FIND_LINKS=$L/tatolab-sdk-dist
(cd tests/project-on-runtime && uv sync -q --frozen)
mkdir -p $L/pyt
gpu_free
echo "----- test_frame_program.py rig -----"
(cd tests/project-on-runtime && .venv/bin/pytest -v -rfEs --basetemp=$L/pyt/rig test_frame_program.py 2>&1 | grep -E "PASSED|FAILED|ERROR|passed|failed")
gpu_free
echo "----- test_frame_program.py lavapipe -----"
(cd tests/project-on-runtime && VK_DRIVER_FILES=$D/lvp_icd.x86_64.json LD_LIBRARY_PATH=$D .venv/bin/pytest -v -rfEs --basetemp=$L/pyt/lvp test_frame_program.py 2>&1 | grep -E "PASSED|FAILED|ERROR|passed|failed")
echo ALL-DONE
