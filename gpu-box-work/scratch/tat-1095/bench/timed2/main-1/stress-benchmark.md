### Stress benchmark

Commit `852be048fdc4b659de08907680cd4206af0fba1f`, a runtime unit built for release, on NVIDIA GeForce RTX 3090 with driver 595.112.07.

Times in ms, median / p99, or the median alone. CPU wait is what the engine waited on the GPU for the node from one frame to the next; CPU wait / GPU time is the ratio of their medians; CPU off the wait is each frame's whole frame less what its submission blocked on the GPU. Ticks not run are those dropped or refused between two frames drawn. Unpaced fps is the frames a second each Scene Render drew on a clock stepped with no pace, reported, not gated.

| stress project | Scene Render | frames | frame period | CPU wait | CPU wait / GPU time | whole frame | CPU off the wait | GPU time | gaps | ticks not run | most in flight | GPU busy | program epoch | unpaced fps |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| two-scene-renders | 1 | 600 | 16.91 / 17.39 | 0.00 / 0.00 | 0.000 | 4.92 | 4.92 | 5.95 | 0 | 0 | 1 | 70% | 2 → 2, 0 rises | – |
| two-scene-renders | 2 | 599 | 16.91 / 17.43 | 0.00 / 0.00 | 0.000 | 4.91 | 4.91 | 5.94 | 0 | 0 | 2 | 70% | 2 → 2, 0 rises | – |
| virtual-set-50-materials-camera-orbiting | 1 | 600 | 16.68 / 18.89 | 0.00 / 0.00 | 0.000 | 11.25 | 11.25 | 6.86 | 0 | 0 | 1 | 41% | 2 → 2, 0 rises | – |
| virtual-set-50-materials-cubes-moving | 1 | 601 | 16.37 / 24.49 | 0.00 / 0.00 | 0.000 | 15.57 | 15.57 | 10.38 | 3 | 0 | 1 | 48% | 2 → 2, 0 rises | – |
