#!/bin/bash
cd ~/worktrees/streamlib/t1091s6cfix2 || exit 1
EV=~/worktrees/t1091-work/s6cfix2-ev/amend; mkdir -p $EV
export CARGO_TARGET_DIR=$PWD/target
idle() { while pgrep -x cargo-nextest >/dev/null; do sleep 20; done; }
echo "code under test: $(git rev-parse --short HEAD)"
cargo fmt --all -- --check && echo "fmt ok"
cargo clippy --locked --keep-going --workspace --lib --bins --no-deps --exclude streamlib-adapter-skia --exclude tatolab-vulkanalia --exclude tatolab-vulkanalia-sys --exclude tatolab-vulkanalia-vma -- -D warnings > $EV/c1.log 2>&1; echo "clippy lib exit=$? $(tail -1 $EV/c1.log)"
cargo clippy --locked --keep-going --workspace --tests --examples --benches --no-deps --exclude streamlib-adapter-skia --exclude tatolab-vulkanalia --exclude tatolab-vulkanalia-sys --exclude tatolab-vulkanalia-vma -- -A clippy::disallowed_macros -D warnings > $EV/c2.log 2>&1; echo "clippy tests exit=$? $(tail -1 $EV/c2.log)"
cargo xtask check-all-source-gates > $EV/gates.log 2>&1; echo "source gates exit=$?"; tail -1 $EV/gates.log
bash scripts/run-structure-lints.sh > $EV/structure.log 2>&1; echo "structure lints exit=$?"; grep -c "^PASS\|^ *PASS" $EV/structure.log | sed 's/^/PASS lines: /'; grep -E "FAIL" $EV/structure.log | head
D=$PWD/target/bundled_vulkan_driver
F='test(/frame_program|retained/)'
P="-p streamlib-engine -p streamlib-ipc-types -p streamlib-python-wheel --features streamlib-engine/hardware-tests"
idle; env VK_DRIVER_FILES=$D/lvp_icd.x86_64.json LD_LIBRARY_PATH=$D cargo nextest run --locked $P -j 2 -E "$F" > $EV/lavapipe.log 2>&1; echo "GPU filter lavapipe exit=$? $(grep Summary $EV/lavapipe.log | sed 's/^ *//')"; grep -E "^\s+(FAIL|SIGSEGV|SIGABRT|TIMEOUT) \[" $EV/lavapipe.log | sort -u | head
idle; cargo nextest run --locked $P -j 2 -E "$F" > $EV/rig.log 2>&1; echo "GPU filter rig exit=$? $(grep Summary $EV/rig.log | sed 's/^ *//')"; grep -E "^\s+(FAIL|SIGSEGV|SIGABRT|TIMEOUT) \[" $EV/rig.log | sort -u | head
idle; cargo nextest run --locked -p streamlib-python-wheel -j 2 > $EV/wheel-crate.log 2>&1; echo "wheel crate tests exit=$? $(grep Summary $EV/wheel-crate.log | sed 's/^ *//')"; grep -E "^\s+(FAIL|SIGSEGV|SIGABRT|TIMEOUT) \[" $EV/wheel-crate.log | sort -u | head
idle; cargo xtask build-runtime --machine-directories-under-a-test-root > $EV/build-runtime.log 2>&1; echo "build-runtime exit=$?"
V=~/worktrees/t1091-work/s6cfix2-ev/wheel-venv; rm -rf $V; uv venv -q --python 3.12 $V && VIRTUAL_ENV=$V uv pip install -q pytest mypy numpy numba pydantic typing_extensions opencolorio && VIRTUAL_ENV=$V uv pip install -q -e sdk/tatolab-sdk && VIRTUAL_ENV=$V uv pip install -q target/tatolab-runtime/wheel/*.whl
(cd sdk/streamlib-python-wheel && $V/bin/python tests/runtime_backed_protocol_conformance.py --print-stubtest-allowlist > $EV/allow.txt && $V/bin/python -m mypy.stubtest tatolab.runtime._engine --allowlist $EV/allow.txt > $EV/wheel-stubtest.log 2>&1; echo "wheel stubtest exit=$? $(tail -1 $EV/wheel-stubtest.log)"; $V/bin/python -m pytest tests/ -q -m "not requires_gpu" -p no:cacheprovider > $EV/wheel-pytest.log 2>&1; echo "wheel python suite exit=$? $(tail -1 $EV/wheel-pytest.log)")
rm -rf $V
cd packages/tatolab-scene && unset CARGO_TARGET_DIR
.venv/bin/python -m pytest tests -q -p no:cacheprovider > $EV/scene-pytest.log 2>&1; echo "scene pytest exit=$? $(tail -1 $EV/scene-pytest.log)"
.venv/bin/python -m mypy.stubtest tatolab.scene._native > $EV/scene-stubtest.log 2>&1; echo "scene stubtest exit=$? $(tail -1 $EV/scene-stubtest.log)"
cargo test --locked > $EV/scene-cargo-test.log 2>&1; echo "scene cargo test exit=$? $(grep -E '^test result' $EV/scene-cargo-test.log | awk '{p+=$4; f+=$6} END {print p" passed "f" failed"}')"
cargo clippy --locked --all-targets -- -D warnings > $EV/scene-clippy.log 2>&1; echo "scene clippy exit=$? $(tail -1 $EV/scene-clippy.log)"
echo DONE
