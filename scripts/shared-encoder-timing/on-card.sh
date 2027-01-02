#!/usr/bin/env bash
# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only
# The part that uses the 3090. Takes the card's lock or waits for it; stops before 80 C; at most 28 minutes.
set -uo pipefail; cd "$(dirname "$0")"; export STREAMLIB HF_HOME=$PWD/hf TORCH_HOME=$PWD/torchhome HF_HUB_OFFLINE=1; . v/bin/activate
exec 9>>"$HOME/worktrees/t1091-work/gpu.lock"; flock -n 9 || { echo "the card is held by someone else"; exit 1; }
END=$((SECONDS + 1680)); temp() { nvidia-smi --query-gpu=temperature.gpu --format=csv,noheader; }
cool() { while [ "$(temp)" -ge 65 ]; do [ $SECONDS -lt $END ] || exit 1; sleep 5; done; }
step() { cool; echo "== $* $(temp)C"; python "$@" 2>&1 9>&- | grep -vE "MB/s|Warning|warn" & p=$!; while kill -0 $p 2>/dev/null; do if [ "$(temp)" -ge 80 ] || [ $SECONDS -ge $END ]; then echo "STOPPED at $(temp)C"; pkill -P $$ -f timing.py; exit 1; fi; sleep 1; done; }
nvidia-smi --query-compute-apps=pid,name,used_memory --format=csv
for n in today_parts today_depth encoder encoder_depth encoder_depth_cutout; do [ -s engines/$n.engine ] || step timing.py build $n; done
step timing.py interleave; step timing.py box; step timing.py interleave
