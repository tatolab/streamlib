### Stress benchmark

Commit `852be048fdc4b659de08907680cd4206af0fba1f`, a runtime unit built for release, on NVIDIA GeForce RTX 3090 with driver 595.112.07.

Times in ms, median / p99, or the median alone. CPU wait is what the engine waited on the GPU for the node from one frame to the next; CPU wait / GPU time is the ratio of their medians; CPU off the wait is each frame's whole frame less what its submission blocked on the GPU. Ticks not run are those dropped or refused between two frames drawn. Unpaced fps is the frames a second each Scene Render drew on a clock stepped with no pace, reported, not gated.

| stress project | Scene Render | frames | frame period | CPU wait | CPU wait / GPU time | whole frame | CPU off the wait | GPU time | gaps | ticks not run | most in flight | GPU busy | program epoch | unpaced fps |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| two-scene-renders | 1 | 601 | 16.92 / 17.48 | 0.00 / 0.00 | 0.000 | 4.94 | 4.94 | 5.90 | 0 | 0 | 2 | 70% | 2 → 2, 0 rises | – |
| two-scene-renders | 2 | 600 | 16.91 / 17.41 | 0.00 / 0.00 | 0.000 | 4.94 | 4.94 | 5.92 | 0 | 0 | 1 | 70% | 2 → 2, 0 rises | – |
| virtual-set-50-materials-cubes-moving | 1 | 596 | 16.42 / 24.28 | 0.00 / 0.00 | 0.000 | 15.69 | 15.69 | 10.36 | 5 | 0 | 1 | 47% | 2 → 2, 0 rises | – |

- two-scene-renders was measured on a GPU shared with --cr (pid 1932877) at 11% GPU utilization.
