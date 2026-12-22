### Stress benchmark

Commit `852be048fdc4b659de08907680cd4206af0fba1f`, a runtime unit built for release, on NVIDIA GeForce RTX 3090 with driver 595.112.07.

Times in ms, median / p99, or the median alone. CPU wait is what the engine waited on the GPU for the node from one frame to the next; CPU wait / GPU time is the ratio of their medians; CPU off the wait is each frame's whole frame less what its submission blocked on the GPU. Ticks not run are those dropped or refused between two frames drawn. Unpaced fps is the frames a second each Scene Render drew on a clock stepped with no pace, reported, not gated.

| stress project | Scene Render | frames | frame period | CPU wait | CPU wait / GPU time | whole frame | CPU off the wait | GPU time | gaps | ticks not run | most in flight | GPU busy | program epoch | unpaced fps |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| two-scene-renders | 1 | 601 | 16.81 / 17.44 | 0.00 / 0.00 | 0.000 | 4.99 | 4.99 | 5.99 | 0 | 0 | 2 | 71% | 2 → 2, 0 rises | – |
| two-scene-renders | 2 | 600 | 16.85 / 17.44 | 0.00 / 0.00 | 0.000 | 4.99 | 4.99 | 5.96 | 0 | 0 | 2 | 71% | 2 → 2, 0 rises | – |
| virtual-set-50-materials-camera-orbiting | 1 | 600 | 16.82 / 17.97 | 0.00 / 0.00 | 0.000 | 11.02 | 11.02 | 6.89 | 0 | 0 | 1 | 42% | 2 → 2, 0 rises | – |
| virtual-set-50-materials-cubes-moving | 1 | 597 | 16.40 / 23.48 | 0.00 / 0.00 | 0.000 | 15.48 | 15.48 | 10.44 | 1 | 0 | 1 | 48% | 2 → 2, 0 rises | – |
