#!/bin/bash
# Lints of the TAT-1082 commits, CPU only.
WT=~/worktrees/streamlib/tat-1082-edit; O=~/worktrees/scratch/tat-1082; cd $WT || exit 1
export CARGO_BUILD_JOBS=4
. ~/worktrees/t1091-work/bin/ci-gate.sh
cpu() { ( flock 9; run_cpu_job "$@" ) 9> $GPU_LOCK; }
cargo fmt --all --check > $O/l-fmt.log 2>&1; echo "fmt exit=$?"
EX="--exclude streamlib-adapter-skia --exclude tatolab-vulkanalia --exclude tatolab-vulkanalia-sys --exclude tatolab-vulkanalia-vma"
cpu cargo clippy --locked --keep-going --workspace --lib --bins --no-deps $EX -- -D warnings > $O/l-clippy.log 2>&1; echo "clippy lib exit=$?"
cpu cargo clippy --locked --keep-going --workspace --tests --examples --benches --no-deps $EX -- -A clippy::disallowed_macros -D warnings > $O/l-clippy-tests.log 2>&1; echo "clippy tests exit=$?"
cpu cargo xtask check-all-source-gates > $O/l-gates.log 2>&1; echo "source gates exit=$?"
cpu bash scripts/run-structure-lints.sh > $O/l-structure.log 2>&1; echo "structure lints exit=$?"
echo "LINTS DONE"
