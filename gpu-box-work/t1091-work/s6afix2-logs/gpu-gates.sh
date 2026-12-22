#!/bin/bash
cd ~/worktrees/streamlib/t1091s6afix2
L=~/worktrees/t1091-work/s6afix2-logs
export CARGO_TARGET_DIR=$PWD/target
unset TMPDIR
gpu_free() { while pgrep -x cargo-nextest >/dev/null || pgrep -x stress-benchmar >/dev/null; do sleep 15; done; }
echo "commit=$(git rev-parse --short HEAD)"
F="test(/subprocess_escalate::|pass_declaration::|pass_lowering|pass_recording|frame_program|frames_in_flight|acquisition|texture_pool|subprocess_bridge::|iceoryx2::/)"
D=$PWD/target/bundled_vulkan_driver
cargo nextest list --workspace -E "$F" > /dev/null 2>&1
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
