### Stress benchmark

Commit `c9ff60ece550120f0e4cda4c0023a74ae39accf6`, a runtime unit built for release, on NVIDIA GeForce RTX 3090 with driver 595.112.07.

Times in ms, median / p99, or the median alone. CPU wait is what the engine waited on the GPU for the node from one frame to the next; CPU wait / GPU time is the ratio of their medians; CPU off the wait is each frame's whole frame less what its submission blocked on the GPU. Ticks not run are those dropped or refused between two frames drawn. Unpaced fps is the frames a second each Scene Render drew on a clock stepped with no pace, reported, not gated.

| stress project | Scene Render | frames | frame period | CPU wait | CPU wait / GPU time | whole frame | CPU off the wait | GPU time | gaps | ticks not run | most in flight | GPU busy | program epoch | unpaced fps |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| two-scene-renders | 1 | 600 | 16.85 / 17.48 | 0.00 / 0.00 | 0.000 | 4.96 | 4.96 | 5.57 | 0 | 0 | 2 | 66% | 2 → 2, 0 rises | – |
| two-scene-renders | 2 | 599 | 16.86 / 17.50 | 0.00 / 0.00 | 0.000 | 4.96 | 4.96 | 5.58 | 0 | 0 | 1 | 66% | 2 → 2, 0 rises | – |
| virtual-set-50-materials-camera-orbiting | 1 | 601 | 16.54 / 19.60 | 0.00 / 0.00 | 0.000 | 11.33 | 11.33 | 6.16 | 0 | 0 | 1 | 37% | 2 → 2, 0 rises | – |
| virtual-set-50-materials-cubes-moving | 1 | 573 | 17.08 / 27.01 | 0.00 / 0.00 | 0.000 | 16.98 | 16.98 | 8.52 | 25 | 0 | 1 | 40% | 2 → 2, 0 rises | – |
