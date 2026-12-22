#!/bin/bash
# lint and the CI test set on the rebased head; EV apart from the verification's
WT=~/worktrees/streamlib/tat-1115; cd $WT || exit 1
EV=$WT/target/ev-rebased; mkdir -p $EV; D=$WT/target/bundled_vulkan_driver
export CARGO_TARGET_DIR=$WT/target CARGO_BUILD_JOBS=4 RUST_TEST_THREADS=4 NEXTEST_TEST_THREADS=4
. ~/worktrees/t1091-work/bin/ci-gate.sh
cpu() { ( flock 9; run_cpu_job "$@" ) 9> $GPU_LOCK; }
EX="--exclude streamlib-adapter-skia --exclude tatolab-vulkanalia --exclude tatolab-vulkanalia-sys --exclude tatolab-vulkanalia-vma"
echo "code under test: $(git rev-parse --short HEAD) on $(git merge-base HEAD origin/main | cut -c1-9)"
cargo fmt --all -- --check; echo "fmt exit=$?"
cpu cargo clippy --locked --keep-going --workspace --lib --bins --no-deps $EX -- -D warnings > $EV/c1.log 2>&1; echo "clippy lib exit=$?"
cpu cargo clippy --locked --keep-going --workspace --tests --examples --benches --no-deps $EX -- -A clippy::disallowed_macros -D warnings > $EV/c2.log 2>&1; echo "clippy tests exit=$?"
cpu cargo xtask check-all-source-gates > $EV/gates.log 2>&1; echo "source gates exit=$?"
cpu bash scripts/run-structure-lints.sh > $EV/s.log 2>&1; echo "structure exit=$?"
SEL=$(python3 - <<'PY'
import re
m=re.search(r'TEST_BUILD_SELECTION: >-\n((?:\s{8}.*\n)+)',open('.github/workflows/ci.yml').read())
print(' '.join(l.strip() for l in m.group(1).splitlines()))
PY
)
cpu env VK_DRIVER_FILES=$D/lvp_icd.x86_64.json LD_LIBRARY_PATH=$D cargo nextest run --locked --profile ci $SEL > $EV/ci.log 2>&1; echo "ci profile exit=$? $(grep Summary $EV/ci.log | sed 's/^ *//')"; grep -E "^\s+(FAIL|SIGSEGV|SIGABRT|TIMEOUT) \[" $EV/ci.log | sort -u | head
echo "FINAL DONE"
