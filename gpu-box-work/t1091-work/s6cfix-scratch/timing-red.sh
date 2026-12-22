#!/usr/bin/env bash
cd ~/worktrees/streamlib/t1091s6cfix
S=~/worktrees/t1091-work/s6cfix-scratch
H=runtime/streamlib-engine/src/core/compiler/compiler_ops/subprocess_escalate/pass_lists/frame_programs_of_one_helper.rs
T=runtime/streamlib-engine/src/core/compiler/compiler_ops/subprocess_escalate/graphics/tests/a_retained_program_s_texture_not_held_tests.rs
run() { while pgrep -x cargo-nextest >/dev/null; do sleep 15; done; cargo nextest run -p streamlib-engine --features streamlib-engine/hardware-tests --lib an_answer_carries_the_gpu_time_of_a_whole_tick_beside_each_pass 2>&1 | grep -E "^\s+(PASS|FAIL)|panicked|Summary" | head -4; }
echo "== green (fix, no mutation)"; run
cp $H $S/helper.bak
python3 - "$H" <<'PY'
import sys
p=sys.argv[1]; s=open(p).read()
a="""    let mut carried = 0usize;
    let mut lost = 0u32;
    ticks_awaiting.retain(|awaiting| {"""
assert s.count(a)==1
s=s.replace(a,"""    let mut carried = 0usize;
    let mut lost = 0u32;
    ticks_awaiting.clear();
    ticks_awaiting.retain(|awaiting| {""")
open(p,'w').write(s)
PY
echo "== red (fix, GPU times never carried)"; run
cp $T $S/test.bak; git show HEAD~1:$T > $T
echo "== old test under the same mutation"; run
cp $S/test.bak $T; cp $S/helper.bak $H; rm $S/test.bak $S/helper.bak
git status --short
echo DONE
