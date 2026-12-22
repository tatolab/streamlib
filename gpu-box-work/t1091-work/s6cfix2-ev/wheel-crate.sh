#!/bin/bash
cd ~/worktrees/streamlib/t1091s6cfix2 || exit 1
export CARGO_TARGET_DIR=$PWD/target
EV=~/worktrees/t1091-work/s6cfix2-ev/amend
SEL=$(python3 - <<'PY'
import re
t=open('.github/workflows/ci.yml').read()
m=re.search(r'TEST_BUILD_SELECTION: >-\n((?:\s{8}.*\n)+)',t)
print(' '.join(l.strip() for l in m.group(1).splitlines()))
PY
)
cargo nextest run --locked $SEL --no-run > $EV/wheel-build.log 2>&1; echo "build exit=$?"
while pgrep -x cargo-nextest >/dev/null; do sleep 1; done
cargo nextest run --locked $SEL -j 2 -E 'package(streamlib-python-wheel)' > $EV/wheel-crate-ci-selection.log 2>&1
echo "wheel crate exit=$? $(grep Summary $EV/wheel-crate-ci-selection.log | sed 's/^ *//')"
grep -E "^\s+(FAIL|SIGSEGV|SIGABRT|TIMEOUT) \[" $EV/wheel-crate-ci-selection.log | sort -u | head
grep -E "PASS.*an_enable_flag_past_the_last" $EV/wheel-crate-ci-selection.log
