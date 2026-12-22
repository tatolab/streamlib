#!/usr/bin/env bash
. ~/worktrees/t1091-work/bin/ci-gate.sh; S=~/worktrees/scratch/tat-1166; cd $S
while [ "$(runner_job)" != idle ]; do sleep 5; done; resources_allow || exit 1
echo "start $(date '+%F %T')"; nice -n 19 uv venv --python 3.12 tensorrt-venv
time nice -n 19 uv pip install --python tensorrt-venv/bin/python tensorrt-cu13==11.5.0.63 onnx onnxscript
echo "rc=$? $(date '+%T')"; du -sh tensorrt-venv; tensorrt-venv/bin/python -c 'import tensorrt as t, onnx, onnxscript; print("trt", t.__version__, "onnx", onnx.__version__, "onnxscript", onnxscript.__version__)'; echo installed
