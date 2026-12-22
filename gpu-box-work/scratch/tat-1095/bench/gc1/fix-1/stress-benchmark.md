### Stress benchmark

Commit `c47e7e1e67baa7649bba127980b73a3c098d4670` with uncommitted changes, a runtime unit built for release, on NVIDIA GeForce RTX 3090 with driver 595.112.07.

Times in ms, median / p99, or the median alone. CPU wait is what the engine waited on the GPU for the node from one frame to the next; CPU wait / GPU time is the ratio of their medians; CPU off the wait is each frame's whole frame less what its submission blocked on the GPU. Ticks not run are those dropped or refused between two frames drawn. Unpaced fps is the frames a second each Scene Render drew on a clock stepped with no pace, reported, not gated.

| stress project | Scene Render | frames | frame period | CPU wait | CPU wait / GPU time | whole frame | CPU off the wait | GPU time | gaps | ticks not run | most in flight | GPU busy | program epoch | unpaced fps |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| virtual-set-50-materials-cubes-moving | 1 | 595 | 16.39 / 24.15 | 0.00 / 0.00 | 0.000 | 15.67 | 15.67 | 10.36 | 4 | 0 | 1 | 48% | 2 → 2, 0 rises | – |
