#!/usr/bin/env bash
# gate.sh: every per-commit gate over the current tree (run through w.sh)
cd ${TREE:-~/worktrees/tat-1095}; fail=0
step(){ echo "--- $*"; "$@"; local r=$?; echo "--- rc=$r: ${*:1:4}"; [ $r = 0 ] || fail=1; }
X="--exclude streamlib-adapter-skia --exclude tatolab-vulkanalia --exclude tatolab-vulkanalia-sys --exclude tatolab-vulkanalia-vma"
step cargo fmt --check
step cargo clippy --locked --keep-going --workspace --lib --bins --no-deps $X -- -D warnings
step cargo clippy --locked --keep-going --workspace --tests --examples --benches --no-deps $X -- -A clippy::disallowed_macros -D warnings
step cargo xtask check-all-source-gates
step bash scripts/run-structure-lints.sh
files=$(git diff --name-only --diff-filter=d ${BASE:-HEAD}; git ls-files -o --exclude-standard)
if grep -nP '(?<!pre)processor' $files; then echo "--- rc=1: processor grep"; fail=1; else echo "--- rc=0: processor grep"; fi
echo "GATES fail=$fail"; exit $fail
