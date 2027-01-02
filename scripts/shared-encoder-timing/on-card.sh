#!/usr/bin/env bash
# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only
# The part that uses the 3090. Waits up to 10 minutes for the card's lock and for CI on this machine
# to be idle for 60 s, then holds the lock for at most 28 minutes. Stops at 80 C, when a CI job
# starts, or when a step fails.
set -uo pipefail
cd "$(dirname "$0")"
export STREAMLIB HF_HOME=$PWD/hf TORCH_HOME=$PWD/torchhome HF_HUB_OFFLINE=1
. v/bin/activate
exec 9>>"$HOME/worktrees/t1091-work/gpu.lock"
flock -w 600 9 || { echo "the card is held by someone else"; exit 1; }
LIMIT=$((SECONDS + 1680))
temp() { nvidia-smi --query-gpu=temperature.gpu --format=csv,noheader; }
# A GitHub runner has a Runner.Worker process only while it runs a job.
ci_runs() { pgrep -f '[R]unner\.Worker' >/dev/null; }
idle=0
while [ $idle -lt 60 ]; do
  [ $SECONDS -lt $((LIMIT - 1080)) ] || { echo "CI stayed busy for 10 minutes"; exit 1; }
  sleep 5
  if ci_runs; then idle=0; else idle=$((idle + 5)); fi
done
step() {
  while [ "$(temp)" -ge 65 ]; do [ $SECONDS -lt $LIMIT ] || exit 1; sleep 5; done
  echo "== $* at $(temp) C"
  python "$@" >step.log 2>&1 9>&- &
  local pid=$! why=""
  while kill -0 $pid 2>/dev/null; do
    [ "$(temp)" -lt 80 ] || why="the card reached 80 C"
    [ $SECONDS -lt $LIMIT ] || why="28 minutes are up"
    ! ci_runs || why="a CI job started"
    [ -z "$why" ] || { kill $pid; wait $pid; grep -E '^(RESULT|BUILT|FINITE|MATCHES|LOAD)' step.log; echo "STOPPED: $why"; exit 1; }
    sleep 1
  done
  wait $pid || { tail -30 step.log; echo "FAILED: $*"; exit 1; }
  grep -E '^(RESULT|BUILT|FINITE|MATCHES|LOAD|STOPPED)' step.log
}
nvidia-smi --query-compute-apps=pid,name,used_memory --format=csv
for n in today_parts today_depth encoder encoder_depth encoder_depth_cutout; do
  [ -s engines/$n.engine ] || step timing.py build $n
done
step timing.py interleave
step timing.py box
step timing.py interleave
echo DONE
