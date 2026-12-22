#!/bin/bash
# The review fixes: in-flight tests, the counter removed to see a test fail, benchmark and Scene tests, lints. CPU only.
B=~/worktrees/t1091-work/bin; WT=~/worktrees/streamlib/tat-1082-edit; O=~/worktrees/scratch/tat-1082; cd $WT || exit 1
bash $B/t1082-inflight.sh; grep -aE "^error|panicked|FAIL \[|TIMEOUT \[" -A6 $O/inflight.log | cut -c1-300 | head -40
grep -q "Summary.* passed" $O/inflight.log && ! grep -qE "^error" $O/inflight.log || { echo "STOPPED: in-flight tests"; exit 1; }
M=runtime/streamlib-engine/src/core/compiler/compiler_ops/subprocess_escalate/mod.rs
cp $M $O/mod.rs.kept
python3 - $M <<'PY'
import sys
p=sys.argv[1]; s=open(p).read()
a='''registry.counting_its_host_waits_on_gpu_work(|| {
            handle_escalate_op(sandbox, registry, what_the_node_reaches, op)
        })?'''
assert s.count(a)==1; open(p,'w').write(s.replace(a,'handle_escalate_op(sandbox, registry, what_the_node_reaches, op)?'))
PY
echo "with the bridge's counting removed (a failure is expected):"; bash $B/t1082-inflight.sh; cp $O/inflight.log $O/inflight-mutated.log; grep -aE "FAIL \[|carries the refill" $O/inflight-mutated.log | sort -u | cut -c1-260
cp $O/mod.rs.kept $M; rm $O/mod.rs.kept; git diff --quiet -- $M && echo "source restored"
bash $B/t1082-xtask-tests.sh; grep -aE "^error|panicked" -A8 $O/xtask-results.log | head -30
(cd packages/tatolab-scene && nice -n 19 ../../target/scene-venv/bin/python -m pytest -q tests 2>&1 | tail -12)
bash $B/t1082-lints.sh; grep -ahE "^(error|warning)" -A6 $O/l-clippy*.log | head -30
echo "AFTER REVIEW DONE"
