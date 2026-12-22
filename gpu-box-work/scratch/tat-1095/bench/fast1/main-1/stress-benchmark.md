### Stress benchmark

Commit `852be048fdc4b659de08907680cd4206af0fba1f`, a runtime unit built for release, on NVIDIA GeForce RTX 3090 with driver 595.112.07.

Times in ms, median / p99, or the median alone. CPU wait is what the engine waited on the GPU for the node from one frame to the next; CPU wait / GPU time is the ratio of their medians; CPU off the wait is each frame's whole frame less what its submission blocked on the GPU. Ticks not run are those dropped or refused between two frames drawn. Unpaced fps is the frames a second each Scene Render drew on a clock stepped with no pace, reported, not gated.

| stress project | Scene Render | frames | frame period | CPU wait | CPU wait / GPU time | whole frame | CPU off the wait | GPU time | gaps | ticks not run | most in flight | GPU busy | program epoch | unpaced fps |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| two-scene-renders | 1 | 599 | 16.87 / 17.48 | 0.00 / 0.00 | 0.000 | 4.97 | 4.97 | 5.93 | 0 | 0 | 2 | 70% | 2 → 2, 0 rises | – |
| two-scene-renders | 2 | 600 | 16.84 / 17.48 | 0.00 / 0.00 | 0.000 | 4.97 | 4.97 | 5.94 | 0 | 0 | 2 | 70% | 2 → 2, 0 rises | – |
| virtual-set-50-materials-cubes-moving | 1 | 599 | 16.28 / 24.45 | 0.00 / 0.00 | 0.000 | 15.55 | 15.55 | 10.36 | 3 | 0 | 1 | 48% | 2 → 2, 0 rises | – |
