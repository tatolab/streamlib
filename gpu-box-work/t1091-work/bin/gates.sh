#!/bin/bash
WT=$1; cd "$WT" || exit 1
EV=$WT/target/ev; mkdir -p $EV; export CARGO_TARGET_DIR=$WT/target
echo "code under test: $(git rev-parse --short HEAD)  started $(date -u +%H:%M)"
EX="--exclude streamlib-adapter-skia --exclude tatolab-vulkanalia --exclude tatolab-vulkanalia-sys --exclude tatolab-vulkanalia-vma"
bash scripts/stage_slang_compiler_libraries.sh > $EV/slang.log 2>&1; echo "stage slang exit=$?"
cargo fmt --all -- --check && echo "fmt ok"
cargo clippy --locked --keep-going --workspace --lib --bins --no-deps $EX -- -D warnings > $EV/c1.log 2>&1; echo "clippy lib exit=$?"
cargo clippy --locked --keep-going --workspace --tests --examples --benches --no-deps $EX -- -A clippy::disallowed_macros -D warnings > $EV/c2.log 2>&1; echo "clippy tests exit=$?"
cargo xtask check-all-source-gates > $EV/gates.log 2>&1; echo "source gates exit=$? $(tail -1 $EV/gates.log)"
bash scripts/run-structure-lints.sh > $EV/s.log 2>&1; echo "structure exit=$?"; grep -E "^(PASS|FAIL)  " $EV/s.log
echo "GATES DONE"
