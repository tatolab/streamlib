### Stress benchmark

Commit `c47e7e1e67baa7649bba127980b73a3c098d4670`, a runtime unit built for release, on NVIDIA GeForce RTX 3090 with driver 595.112.07.

Times in ms, median / p99, or the median alone. CPU wait is what the engine waited on the GPU for the node from one frame to the next; CPU wait / GPU time is the ratio of their medians; CPU off the wait is each frame's whole frame less what its submission blocked on the GPU. Ticks not run are those dropped or refused between two frames drawn. Unpaced fps is the frames a second each Scene Render drew on a clock stepped with no pace, reported, not gated.

| stress project | Scene Render | frames | frame period | CPU wait | CPU wait / GPU time | whole frame | CPU off the wait | GPU time | gaps | ticks not run | most in flight | GPU busy | program epoch | unpaced fps |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| two-scene-renders | 1 | 601 | 16.85 / 17.43 | 0.00 / 0.00 | 0.000 | 4.99 | 4.99 | 5.98 | 0 | 0 | 1 | 71% | 2 → 2, 0 rises | – |
| two-scene-renders | 2 | 600 | 16.83 / 17.42 | 0.00 / 0.00 | 0.000 | 5.00 | 5.00 | 5.97 | 0 | 0 | 2 | 71% | 2 → 2, 0 rises | – |
| virtual-set-50-materials-camera-orbiting | 1 | 600 | 16.62 / 19.97 | 0.00 / 0.00 | 0.000 | 11.32 | 11.32 | 6.86 | 0 | 0 | 1 | 42% | 2 → 2, 0 rises | – |
| virtual-set-50-materials-cubes-moving | 1 | 600 | 16.38 / 23.72 | 0.00 / 0.00 | 0.000 | 15.55 | 15.55 | 10.38 | 2 | 0 | 1 | 49% | 2 → 2, 0 rises | – |
