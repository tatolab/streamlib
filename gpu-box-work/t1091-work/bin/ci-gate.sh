#!/usr/bin/env bash
# ci-gate.sh: what the CI runner is doing, and how a local job waits or steps aside for it. Source it.
runner_job() { # idle | examples | stress | unknown
  pgrep -x Runner.Worker > /dev/null || { echo idle; return; }
  local log last
  log=$(command ls -t ~/actions-runner/_diag/Runner_*.log 2>/dev/null | head -1)
  last=$(grep -hE 'Running job: ' "$log" 2>/dev/null | tail -1)
  case $last in
    *'Running job: Every example plays'*) echo examples ;;
    *'Running job: Stress benchmark'*) echo stress ;;
    *) echo unknown ;;
  esac
}
benchmark_runs() { case $(runner_job) in stress|unknown) return 0 ;; esac; return 1; }
resources_allow() {
  local mem_kb disk_gb
  mem_kb=$(awk '/MemAvailable/ {print $2}' /proc/meminfo); disk_gb=$(df --output=avail -BG / | tr -dc '0-9\n' | sed -n 2p)
  [ "$mem_kb" -ge 8388608 ] && [ "$disk_gb" -ge 100 ] || { echo "STOPPED: low resources, MemAvailable ${mem_kb} kB, disk ${disk_gb} GB"; return 1; }
}
wait_for_cpu_turn() { while benchmark_runs; do sleep 5; done; resources_allow; }
wait_for_gpu_turn() { # the runner idle for 60 s in a row
  local free_since=
  while :; do
    if [ "$(runner_job)" = idle ]; then
      : "${free_since:=$(date +%s)}"; [ $(( $(date +%s) - free_since )) -ge 60 ] && break
    else free_since=; fi
    sleep 1
  done
  resources_allow
}
run_cpu_job() { # runs "$@" niced in its own process group, stopped for as long as the benchmark runs
  local group status stopped=
  wait_for_cpu_turn || return 75
  setsid nice -n 19 "$@" 9>&- &
  group=$!
  while kill -0 "$group" 2>/dev/null; do
    if benchmark_runs; then
      [ -n "$stopped" ] || { kill -STOP -- "-$group" 2>/dev/null; stopped=1; echo "PAUSED $(date +%T) for the benchmark"; }
    elif [ -n "$stopped" ]; then kill -CONT -- "-$group"; stopped=; echo "RESUMED $(date +%T)"; fi
    sleep 1
  done
  wait "$group"; status=$?; return $status
}
GPU_LOCK=~/worktrees/t1091-work/gpu.lock
take_gpu_turn_and_lock() { # on fd 9, opened by the caller on $GPU_LOCK
  while :; do
    wait_for_gpu_turn || return 75
    flock -w 900 9 || continue
    [ "$(runner_job)" = idle ] && return 0
    flock -u 9
  done
}
