### Stress benchmark

Commit `686e40863ecf9e684ae12225f7fe9b1771212631` with uncommitted changes, a runtime unit built for release, on NVIDIA GeForce RTX 3090 with driver 595.112.07.

Times in ms, median / p99, or the median alone. CPU wait is what the engine waited on the GPU for the node from one frame to the next; CPU wait / GPU time is the ratio of their medians; CPU off the wait is each frame's whole frame less what its submission blocked on the GPU. Ticks not run are those dropped or refused between two frames drawn. Unpaced fps is the frames a second each Scene Render drew on a clock stepped with no pace, reported, not gated.

| stress project | Scene Render | frames | frame period | CPU wait | CPU wait / GPU time | whole frame | CPU off the wait | GPU time | gaps | ticks not run | most in flight | GPU busy | program epoch | unpaced fps |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| two-scene-renders | 1 | 600 | 16.92 / 17.44 | 0.00 / 0.00 | 0.000 | 4.96 | 4.96 | 6.01 | 0 | 0 | 2 | 71% | 2 → 2, 0 rises | – |
| two-scene-renders | 2 | 601 | 16.92 / 17.47 | 0.00 / 0.00 | 0.000 | 4.96 | 4.96 | 6.02 | 0 | 0 | 1 | 71% | 2 → 2, 0 rises | – |
| virtual-set-50-materials-camera-orbiting | 1 | 601 | 16.71 / 19.80 | 0.00 / 0.00 | 0.000 | 11.24 | 11.24 | 6.85 | 0 | 0 | 1 | 42% | 2 → 2, 0 rises | – |
| virtual-set-50-materials-cubes-moving | 1 | 598 | 16.51 / 25.42 | 0.00 / 0.00 | 0.000 | 15.87 | 15.87 | 10.42 | 8 | 0 | 1 | 48% | 2 → 2, 0 rises | – |
