#!/bin/bash
cd ~/worktrees/streamlib/t1091s6cfix2 || exit 1
EV=~/worktrees/t1091-work/s6cfix2-ev
export CARGO_TARGET_DIR=$PWD/target
idle() { while pgrep -x cargo-nextest >/dev/null; do sleep 20; done; }
echo "code under test: $(git rev-parse --short HEAD)"
cargo fmt --all -- --check && echo "fmt ok"
cargo clippy --locked --keep-going --workspace --lib --bins --no-deps --exclude streamlib-adapter-skia --exclude tatolab-vulkanalia --exclude tatolab-vulkanalia-sys --exclude tatolab-vulkanalia-vma -- -D warnings > $EV/c1.log 2>&1; echo "clippy lib exit=$? $(tail -1 $EV/c1.log)"
cargo clippy --locked --keep-going --workspace --tests --examples --benches --no-deps --exclude streamlib-adapter-skia --exclude tatolab-vulkanalia --exclude tatolab-vulkanalia-sys --exclude tatolab-vulkanalia-vma -- -A clippy::disallowed_macros -D warnings > $EV/c2.log 2>&1; echo "clippy tests exit=$? $(tail -1 $EV/c2.log)"
cargo xtask check-all-source-gates > $EV/gates.log 2>&1; echo "source gates exit=$?"; tail -3 $EV/gates.log
bash scripts/run-structure-lints.sh > $EV/structure.log 2>&1; echo "structure lints exit=$?"; tail -3 $EV/structure.log
D=$PWD/target/bundled_vulkan_driver
F='test(/frame_program|retained/)'
P="-p streamlib-engine -p streamlib-ipc-types -p streamlib-python-wheel --features streamlib-engine/hardware-tests"
idle; env VK_DRIVER_FILES=$D/lvp_icd.x86_64.json LD_LIBRARY_PATH=$D cargo nextest run --locked $P -j 2 -E "$F" > $EV/green-lavapipe.log 2>&1; echo "lavapipe exit=$? $(grep Summary $EV/green-lavapipe.log | sed 's/^ *//')"; grep -E "^\s+(FAIL|SIGSEGV|SIGABRT|TIMEOUT) \[" $EV/green-lavapipe.log | sort -u | head
idle; cargo nextest run --locked $P -j 2 -E "$F" > $EV/green-rig-final.log 2>&1; echo "rig exit=$? $(grep Summary $EV/green-rig-final.log | sed 's/^ *//')"; grep -E "^\s+(FAIL|SIGSEGV|SIGABRT|TIMEOUT) \[" $EV/green-rig-final.log | sort -u | head
