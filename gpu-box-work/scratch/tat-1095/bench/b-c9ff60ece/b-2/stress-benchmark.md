### Stress benchmark

Commit `c9ff60ece550120f0e4cda4c0023a74ae39accf6`, a runtime unit built for release, on NVIDIA GeForce RTX 3090 with driver 595.112.07.

Times in ms, median / p99, or the median alone. CPU wait is what the engine waited on the GPU for the node from one frame to the next; CPU wait / GPU time is the ratio of their medians; CPU off the wait is each frame's whole frame less what its submission blocked on the GPU. Ticks not run are those dropped or refused between two frames drawn. Unpaced fps is the frames a second each Scene Render drew on a clock stepped with no pace, reported, not gated.

| stress project | Scene Render | frames | frame period | CPU wait | CPU wait / GPU time | whole frame | CPU off the wait | GPU time | gaps | ticks not run | most in flight | GPU busy | program epoch | unpaced fps |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| two-scene-renders | 1 | 599 | 16.67 / 17.51 | 0.00 / 0.00 | 0.000 | 5.80 | 5.80 | 5.91 | 0 | 0 | 2 | 70% | 2 → 2, 0 rises | – |
| two-scene-renders | 2 | 600 | 16.66 / 17.51 | 0.00 / 0.00 | 0.000 | 5.77 | 5.77 | 5.86 | 0 | 0 | 2 | 70% | 2 → 2, 0 rises | – |
| virtual-set-50-materials-camera-orbiting | 1 | 601 | 16.72 / 21.42 | 0.00 / 0.00 | 0.000 | 12.01 | 12.01 | 5.78 | 0 | 0 | 1 | 35% | 2 → 2, 0 rises | – |

- two-scene-renders was measured on a GPU shared with gnome-shell (pid 5618) at 14% GPU utilization, --cr (pid 1932877) at 12% GPU utilization.
- virtual-set-50-materials-camera-orbiting was measured on a GPU shared with gnome-shell (pid 5618) at 6% GPU utilization.
