### Stress benchmark

Commit `852be048fdc4b659de08907680cd4206af0fba1f`, a runtime unit built for release, on unknown with driver 595.112.07.

Times in ms, median / p99, or the median alone. CPU wait is what the engine waited on the GPU for the node from one frame to the next; CPU wait / GPU time is the ratio of their medians; CPU off the wait is each frame's whole frame less what its submission blocked on the GPU. Ticks not run are those dropped or refused between two frames drawn. Unpaced fps is the frames a second each Scene Render drew on a clock stepped with no pace, reported, not gated.

| stress project | Scene Render | frames | frame period | CPU wait | CPU wait / GPU time | whole frame | CPU off the wait | GPU time | gaps | ticks not run | most in flight | GPU busy | program epoch | unpaced fps |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|

- **two-scene-renders** failed; the end of why:

```text
tatolabd ended before it answered (exit status: 1); see ~/worktrees/scratch/tat-1095/bench/plain1/main-1/two-scene-renders/tatolabd.log
```
- **virtual-set-50-materials-cubes-moving** failed; the end of why:

```text
tatolabd ended before it answered (exit status: 1); see ~/worktrees/scratch/tat-1095/bench/plain1/main-1/virtual-set-50-materials-cubes-moving/tatolabd.log
```
