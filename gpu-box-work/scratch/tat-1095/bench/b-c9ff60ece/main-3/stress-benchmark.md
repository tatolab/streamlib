### Stress benchmark

Commit `852be048fdc4b659de08907680cd4206af0fba1f`, a runtime unit built for release, on NVIDIA GeForce RTX 3090 with driver 595.112.07.

Times in ms, median / p99, or the median alone. CPU wait is what the engine waited on the GPU for the node from one frame to the next; CPU wait / GPU time is the ratio of their medians; CPU off the wait is each frame's whole frame less what its submission blocked on the GPU. Ticks not run are those dropped or refused between two frames drawn. Unpaced fps is the frames a second each Scene Render drew on a clock stepped with no pace, reported, not gated.

| stress project | Scene Render | frames | frame period | CPU wait | CPU wait / GPU time | whole frame | CPU off the wait | GPU time | gaps | ticks not run | most in flight | GPU busy | program epoch | unpaced fps |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| two-scene-renders | 1 | 601 | 16.69 / 17.57 | 0.00 / 0.00 | 0.000 | 5.63 | 5.63 | 6.06 | 0 | 0 | 2 | 74% | 2 → 2, 0 rises | – |
| two-scene-renders | 2 | 600 | 16.70 / 17.52 | 0.00 / 0.00 | 0.000 | 5.63 | 5.63 | 6.08 | 0 | 0 | 1 | 74% | 2 → 2, 0 rises | – |
| virtual-set-50-materials-camera-orbiting | 1 | 601 | 16.70 / 20.77 | 0.00 / 0.00 | 0.000 | 12.07 | 12.07 | 7.21 | 1 | 0 | 1 | 44% | 2 → 2, 0 rises | – |

- two-scene-renders was measured on a GPU shared with --cr (pid 1932877) at 7% GPU utilization.
