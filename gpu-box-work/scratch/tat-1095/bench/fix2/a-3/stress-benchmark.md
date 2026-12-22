### Stress benchmark

Commit `686e40863ecf9e684ae12225f7fe9b1771212631` with uncommitted changes, a runtime unit built for release, on NVIDIA GeForce RTX 3090 with driver 595.112.07.

Times in ms, median / p99, or the median alone. CPU wait is what the engine waited on the GPU for the node from one frame to the next; CPU wait / GPU time is the ratio of their medians; CPU off the wait is each frame's whole frame less what its submission blocked on the GPU. Ticks not run are those dropped or refused between two frames drawn. Unpaced fps is the frames a second each Scene Render drew on a clock stepped with no pace, reported, not gated.

| stress project | Scene Render | frames | frame period | CPU wait | CPU wait / GPU time | whole frame | CPU off the wait | GPU time | gaps | ticks not run | most in flight | GPU busy | program epoch | unpaced fps |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| two-scene-renders | 1 | 600 | 16.63 / 17.60 | 0.00 / 0.00 | 0.000 | 5.55 | 5.55 | 6.01 | 0 | 0 | 2 | 70% | 2 → 2, 0 rises | – |
| two-scene-renders | 2 | 599 | 16.63 / 17.58 | 0.00 / 0.00 | 0.000 | 5.54 | 5.54 | 6.03 | 0 | 0 | 1 | 70% | 2 → 2, 0 rises | – |
| virtual-set-50-materials-camera-orbiting | 1 | 600 | 16.57 / 21.45 | 0.00 / 0.00 | 0.000 | 12.31 | 12.31 | 6.90 | 0 | 0 | 1 | 42% | 2 → 2, 0 rises | – |
| virtual-set-50-materials-cubes-moving | 1 | 588 | 16.91 / 24.68 | 0.00 / 0.00 | 0.000 | 16.84 | 16.84 | 10.43 | 5 | 0 | 1 | 50% | 2 → 2, 0 rises | – |
