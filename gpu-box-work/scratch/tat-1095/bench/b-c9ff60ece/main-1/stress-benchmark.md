### Stress benchmark

Commit `852be048fdc4b659de08907680cd4206af0fba1f`, a runtime unit built for release, on NVIDIA GeForce RTX 3090 with driver 595.112.07.

Times in ms, median / p99, or the median alone. CPU wait is what the engine waited on the GPU for the node from one frame to the next; CPU wait / GPU time is the ratio of their medians; CPU off the wait is each frame's whole frame less what its submission blocked on the GPU. Ticks not run are those dropped or refused between two frames drawn. Unpaced fps is the frames a second each Scene Render drew on a clock stepped with no pace, reported, not gated.

| stress project | Scene Render | frames | frame period | CPU wait | CPU wait / GPU time | whole frame | CPU off the wait | GPU time | gaps | ticks not run | most in flight | GPU busy | program epoch | unpaced fps |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| two-scene-renders | 1 | 601 | 16.64 / 17.53 | 0.00 / 0.00 | 0.000 | 5.49 | 5.49 | 6.03 | 0 | 0 | 2 | 75% | 2 → 2, 0 rises | – |
| two-scene-renders | 2 | 600 | 16.64 / 17.54 | 0.00 / 0.00 | 0.000 | 5.48 | 5.48 | 6.06 | 0 | 0 | 2 | 75% | 2 → 2, 0 rises | – |
| virtual-set-50-materials-camera-orbiting | 1 | 601 | 16.69 / 20.25 | 0.00 / 0.00 | 0.000 | 11.89 | 11.89 | 7.18 | 0 | 0 | 1 | 43% | 2 → 2, 0 rises | – |

- two-scene-renders was measured on a GPU shared with gnome-shell (pid 5618) at 8% GPU utilization.
- virtual-set-50-materials-camera-orbiting was measured on a GPU shared with gnome-shell (pid 5618) at 6% GPU utilization, --cr (pid 1932877) at 8% GPU utilization.
