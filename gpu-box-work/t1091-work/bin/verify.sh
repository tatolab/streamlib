#!/bin/bash
# usage: verify.sh <worktree> <sweeps:1|3> <scene:yes|no>
WT=$1; SWEEPS=$2; SCENE=$3
cd "$WT" || exit 1
EV=$WT/target/ev; mkdir -p $EV
export CARGO_TARGET_DIR=$WT/target
export CARGO_BUILD_JOBS=4 RUST_TEST_THREADS=4 NEXTEST_TEST_THREADS=4
. ~/worktrees/t1091-work/bin/ci-gate.sh
stop_low() { echo "VERIFY STOPPED low resources" >> $EV/stopped.txt; echo "VERIFY STOPPED low resources"; exit 3; }
cpu() { resources_allow || stop_low; ( flock 9; run_cpu_job "$@" ) 9> $GPU_LOCK; }
gpu() { ( take_gpu_turn_and_lock || exit 75; "$@" 9>&- ) 9> $GPU_LOCK; }
echo "code under test: $(git rev-parse --short HEAD)  started $(date -u +%H:%M)"
cpu bash scripts/stage_slang_compiler_libraries.sh > $EV/slang.log 2>&1; echo "stage slang exit=$?"
D=$WT/target/bundled_vulkan_driver; cpu bash scripts/stage_linux_bundled_vulkan_driver.sh $D > $EV/lvp.log 2>&1; echo "stage lavapipe exit=$? $(test -f $D/lvp_icd.x86_64.json && echo ok)"
EX="--exclude streamlib-adapter-skia --exclude tatolab-vulkanalia --exclude tatolab-vulkanalia-sys --exclude tatolab-vulkanalia-vma"
cargo fmt --all -- --check && echo "fmt ok"
cpu cargo clippy --locked --keep-going --workspace --lib --bins --no-deps $EX -- -D warnings > $EV/c1.log 2>&1; echo "clippy lib exit=$?"
cpu cargo clippy --locked --keep-going --workspace --tests --examples --benches --no-deps $EX -- -A clippy::disallowed_macros -D warnings > $EV/c2.log 2>&1; echo "clippy tests exit=$?"
cpu cargo xtask check-all-source-gates > $EV/gates.log 2>&1; echo "source gates exit=$? $(tail -1 $EV/gates.log)"
cpu bash scripts/run-structure-lints.sh > $EV/s.log 2>&1; echo "structure exit=$? $(grep -E 'file size' $EV/s.log)"
SEL=$(python3 - <<'PY'
import re
t=open('.github/workflows/ci.yml').read()
m=re.search(r'TEST_BUILD_SELECTION: >-\n((?:\s{8}.*\n)+)',t)
print(' '.join(l.strip() for l in m.group(1).splitlines()))
PY
)
L="VK_DRIVER_FILES=$D/lvp_icd.x86_64.json LD_LIBRARY_PATH=$D"
SV="STREAMLIB_VULKAN_SYNC_VALIDATION=1 STREAMLIB_VULKAN_VALIDATION_ABORT_ON_ERROR=1"
cpu env $L cargo nextest run --locked --profile ci $SEL > $EV/ci-profile.log 2>&1; echo "CI ci profile (bundled lavapipe) exit=$? $(grep Summary $EV/ci-profile.log | sed 's/^ *//')"; grep -E "^\s+(FAIL|SIGSEGV|SIGABRT|TIMEOUT) \[" $EV/ci-profile.log | sort -u | head
cpu env $L $SV cargo nextest run --locked --profile ci-synchronization-validation $SEL > $EV/lane.log 2>&1; echo "CI sync-validation (bundled lavapipe) exit=$? $(grep Summary $EV/lane.log | sed 's/^ *//')"; grep -E "^\s+(FAIL|SIGSEGV|SIGABRT|TIMEOUT) \[" $EV/lane.log | sort -u | head
cpu env $L STREAMLIB_VULKAN_SYNC_VALIDATION=1 cargo nextest run --locked --profile ci-the-validation-layer-reports-an-error $SEL > $EV/err.log 2>&1; echo "validation-error profile exit=$? $(grep Summary $EV/err.log | sed 's/^ *//')"
eval "$(grep -E 'HARDWARE_TEST_SKIP_LINE_(PREFIX|REASONS):' .github/workflows/ci.yml | head -2 | sed -E 's/^ *([A-Z_]+): (.*)$/\1=\2/')"
python3 scripts/ci/check_hardware_test_skip_lines.py --skip-line-prefix "$HARDWARE_TEST_SKIP_LINE_PREFIX" --skip-line-reasons "$HARDWARE_TEST_SKIP_LINE_REASONS" --expected-device llvmpipe --synchronization-validation-is-on $CARGO_TARGET_DIR/nextest/ci-synchronization-validation/junit.xml $CARGO_TARGET_DIR/nextest/ci-the-validation-layer-reports-an-error/junit.xml > $EV/skip.log 2>&1; echo "skip-line checker exit=$? $(tail -1 $EV/skip.log)"
cpu cargo xtask build-runtime --machine-directories-under-a-test-root > $EV/build-runtime.log 2>&1; echo "build-runtime exit=$?"
rm -rf $EV/sdk-dist; uv build -q --wheel --out-dir $EV/sdk-dist sdk/tatolab-sdk > $EV/sdk.log 2>&1; echo "sdk exit=$?"
T="test_frame_program.py test_scene_render_stepped_pictures.py test_picture_read_before_drawn.py test_kernel_dispatch_batch.py test_core_nodes_color_grade.py test_compute_kernel.py test_ocio_transform.py test_texture_ring_producer.py test_mesh_draw.py test_graphics_kernel.py"
[ "$SCENE" = yes ] && T="test_scene_render_frame_program.py $T"
(cd tests/project-on-runtime && env -u CARGO_TARGET_DIR uv sync -q --frozen --group rig > $EV/sync.log 2>&1; echo "sync exit=$?"
 for t in $T; do gpu env UV_FIND_LINKS=$EV/sdk-dist $SV .venv/bin/pytest -q -rfEs --basetemp=$EV/pytest-$t $t > $EV/$t.log 2>&1; echo "$t exit=$? $(tail -1 $EV/$t.log)"; done; rm -rf .venv)
V=$EV/wheel-venv; rm -rf $V; uv venv -q --python 3.12 $V && VIRTUAL_ENV=$V uv pip install -q pytest mypy numpy numba pydantic typing_extensions opencolorio pillow && VIRTUAL_ENV=$V uv pip install -q -e sdk/tatolab-sdk && VIRTUAL_ENV=$V uv pip install -q target/tatolab-runtime/wheel/*.whl
(cd sdk/streamlib-python-wheel && cpu $V/bin/python -m pytest -q tests/ -m "not requires_gpu" 2>&1 | tail -1 | sed 's/^/wheel suite: /')
(cd packages/tatolab-core-nodes && cpu $V/bin/python -m pytest -q tests 2>&1 | tail -1 | sed 's/^/core nodes: /')
rm -rf $V
if [ "$SCENE" = yes ]; then (unset CARGO_TARGET_DIR; cd packages/tatolab-scene && cpu cargo test --locked -q > $EV/scene-cargo.log 2>&1; echo "scene cargo test exit=$?"; cpu cargo clippy --locked --all-targets -q -- -D warnings > $EV/scene-clippy.log 2>&1; echo "scene clippy exit=$?"; V=$EV/scene-venv; rm -rf $V; uv venv -q --python 3.12 $V && VIRTUAL_ENV=$V uv pip install -q pytest mypy typing_extensions -e ../../sdk/tatolab-sdk && cpu env VIRTUAL_ENV=$V uvx maturin@1.9.6 develop -q > $EV/scene-maturin.log 2>&1; $V/bin/python -m mypy.stubtest tatolab.scene._native > $EV/scene-stubtest.log 2>&1; echo "scene stubtest exit=$?"; $V/bin/python -m pytest -q tests 2>&1 | tail -1 | sed 's/^/scene suite: /'; rm -rf $V; find python -name '*.so' -newer $EV/slang.log -delete); fi
OUT=$EV/sweeps; rm -rf $OUT; mkdir -p $OUT; echo "code under test: $(git rev-parse --short HEAD)" > $OUT/summary.txt
for n in $(seq 1 $SWEEPS); do echo "sweep $n started $(date -u +%H:%M:%S)" >> $OUT/summary.txt; gpu env $SV timeout 5400 cargo nextest run --locked --profile ci-synchronization-validation --features streamlib-engine/hardware-tests -j 2 > $OUT/sweep-$n.log 2>&1; echo "sweep $n exit=$? $(grep -E 'Summary' $OUT/sweep-$n.log | sed 's/^ *//')" >> $OUT/summary.txt; grep -E "^\s+(FAIL|SIGSEGV|SIGABRT|TIMEOUT) \[" $OUT/sweep-$n.log | sort -u | head -3 >> $OUT/summary.txt; done
echo "VERIFY DONE" >> $OUT/summary.txt
cat $OUT/summary.txt
