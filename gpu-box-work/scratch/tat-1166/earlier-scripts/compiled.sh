#!/usr/bin/env bash
# The compiled forms of the depth model, each step its own process. $S/forms holds the shared outputs to compare.
S=~/worktrees/scratch/tat-1166; cd $S; j() { ./job.sh "$@"; echo "$1 rc=$?"; }
mkdir -p $S/forms
for f in eager default reduce-overhead; do j form-$f depth_forms.py $f; cp $S/jobs/form-$f/depth-$f.pt $S/forms/ ; done
j trt-depth trt_forms.py depth; cp $S/jobs/trt-depth/depth.onnx $S/depth.onnx; cp $S/jobs/trt-depth/depth.engine $S/depth.engine
j trt-depth-level0 trt_forms.py depth 0
export TORCHINDUCTOR_CACHE_DIR=$S/torch-cache-ready
for f in eager default reduce-overhead; do for k in 1 2; do [ $f = eager ] || [ $k = 2 ] || { export TORCHINDUCTOR_CACHE_DIR=$S/torch-cache-ready-$f; rm -rf $TORCHINDUCTOR_CACHE_DIR; }; j ready-$f-$k ready.py $f; done; done
for l in depth depth-level0; do for k in 1 2; do j ready-engine-$l-$k ready.py load-engine $S/jobs/trt-$l/depth.engine; done; done
echo "== compiled done"
