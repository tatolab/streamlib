#!/usr/bin/env bash
# split.sh: the working tree of part B as three commits on c1f1d9727
set -eu; cd ~/worktrees/tat-1095; [ "$(git rev-parse --short HEAD)" = c1f1d9727 ]
E=runtime/streamlib-engine/src; G=$E/core/context/gpu_context; M=$G/render_graph_compile/mod.rs; T=$E/core/compiler/compiler_ops/subprocess_escalate/graphics/tests
X=/tmp/claude-1000/s/264396534667/scratchpad; cp "$(git rev-parse --git-path index)" $X/index; F=$(GIT_INDEX_FILE=$X/index bash -c "git add -A runtime && git write-tree"); echo "whole tree kept as $F"
git reset -q; cp $M /tmp/claude-1000/s/264396534667/scratchpad/mod.final.rs
git show HEAD:$M > $M
python3 - $M <<'P'
import sys
p=sys.argv[1]; s=open(p).read(); f=open('/tmp/claude-1000/s/264396534667/scratchpad/mod.final.rs').read()
i=s.index('/// The barriers that close the graph'); j=s.index('/// `resource` read where a later reader reads it')
k=f.index('/// The barriers that close the graph'); l=f.index('/// `resource` read where a later reader reads it')
open(p,'w').write(s[:i]+f[k:l]+s[j:])
P
C=$'\n\nCo-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>'
git add $M $G/render_graph_compile/state_of_each_resource.rs $G/render_graph_compile/tests/{reference_checker,culled_pass_tests}.rs $T/a_retained_program_s_render_graph_tests.rs
git commit -q -m "fix(engine): a surface only a culled pass names stays as nothing wrote it (TAT-1095)

A copy out of a surface nothing has written is refused. Where the copy was
culled, the graph still closed over its source, moved it to GENERAL and left
its registration saying it was written, so a later tick that ran the copy
read undefined memory in place of being refused.

A resource that entered as nothing wrote it, and that no pass that ran
touched, is left as it entered.$C"
git add $G/pass_lowering/accesses_of_a_lowered_pass.rs $G/pass_lowering/tests
git commit -q -m "fix(engine): a clear reaches every level and layer of its texture (TAT-1095)

A clear records over the whole image whatever its access names, and the
graph took the access at its word. Levels it did not name got no barrier
from it and still counted as never written. No clear in the tree names part
of a texture today.$C"
cp /tmp/claude-1000/s/264396534667/scratchpad/mod.final.rs $M; git add -A runtime
git commit -q -m "refactor(engine): what a kept compile is matched by names every field, and a recording answers its own marks (TAT-1095)

A field added to a resource, a pass or a compiled graph is now a compile
error where two are compared, and resources are compared before passes, which
differ less often between ticks. The passes each GPU timestamp mark follows
are listed where the marks are recorded. An offscreen draw resolves its
targets once. Tests hold the load and store op each start and store is
recorded as, and that draws sharing a scope begin one.$C"
git diff --stat $F HEAD; git status --short; git log --oneline -4
