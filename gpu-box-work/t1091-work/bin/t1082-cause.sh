#!/bin/bash
# Diagnostic, never committed: which requests wait on the GPU in the moving-cubes scene.
WT=~/worktrees/streamlib/tat-1082; OUT=~/worktrees/scratch/tat-1082; cd $WT || exit 1
python3 - <<'PY'
p='runtime/streamlib-engine/src/core/compiler/compiler_ops/subprocess_escalate/mod.rs'
s=open(p).read()
a='''        Ok(op) => registry.counting_its_host_waits_on_gpu_work(|| {
            handle_escalate_op(sandbox, registry, what_the_node_reaches, op)
        })?,
'''
b='''        Ok(op) => {
            let waited_before = crate::vulkan::rhi::this_threads_host_waits_on_gpu_work();
            let answered = registry.counting_its_host_waits_on_gpu_work(|| {
                handle_escalate_op(sandbox, registry, what_the_node_reaches, op)
            });
            let waited = crate::vulkan::rhi::this_threads_host_waits_on_gpu_work() - waited_before;
            if !waited.is_zero() {
                tracing::info!(op = %value["op"], surface = %value["surface_id"], direction = %value["direction"], waited_ms = waited.as_secs_f64() * 1e3, "DIAGNOSTIC a request waited on the GPU");
            }
            answered?
        }
'''
assert s.count(a)==1; open(p,'w').write(s.replace(a,b))
PY
git diff --stat
bash ~/worktrees/t1091-work/bin/t1082-build.sh
grep -q "^error" $OUT/build.log && { grep -A12 "^error" $OUT/build.log; echo "CAUSE STOPPED: build"; exit 1; }
export CARGO_TARGET_DIR=$WT/target
. ~/worktrees/t1091-work/bin/ci-gate.sh
( take_gpu_turn_and_lock || { echo "CAUSE STOPPED: no turn"; exit 75; }
p=virtual-set-50-materials-cubes-moving; echo "$p started $(date +%T)"
timeout 900 $WT/target/debug/xtask stress-benchmark $p --first-frames-within-seconds 300 --out $OUT/cause-$p > $OUT/cause-$p.log 2>&1; echo "$p exit=$?" ) 9> $GPU_LOCK
git diff > $OUT/diagnostic-only.patch; git checkout -q -- . ; git status --short | head; echo "CAUSE DONE"
