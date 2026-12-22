### Stress benchmark

Commit `686e40863ecf9e684ae12225f7fe9b1771212631` with uncommitted changes, a runtime unit built for release, on NVIDIA GeForce RTX 3090 with driver 595.112.07.

Times in ms, median / p99, or the median alone. CPU wait is what the engine waited on the GPU for the node from one frame to the next; CPU wait / GPU time is the ratio of their medians; CPU off the wait is each frame's whole frame less what its submission blocked on the GPU. Ticks not run are those dropped or refused between two frames drawn. Unpaced fps is the frames a second each Scene Render drew on a clock stepped with no pace, reported, not gated.

| stress project | Scene Render | frames | frame period | CPU wait | CPU wait / GPU time | whole frame | CPU off the wait | GPU time | gaps | ticks not run | most in flight | GPU busy | program epoch | unpaced fps |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| two-scene-renders | 1 | 599 | 16.78 / 17.48 | 0.00 / 0.00 | 0.000 | 5.00 | 5.00 | 6.03 | 0 | 0 | 1 | 70% | 2 → 2, 0 rises | – |
| two-scene-renders | 2 | 600 | 16.79 / 17.50 | 0.00 / 0.00 | 0.000 | 4.99 | 4.99 | 6.01 | 0 | 0 | 2 | 70% | 2 → 2, 0 rises | – |
| virtual-set-50-materials-camera-orbiting | 1 | 601 | 16.62 / 19.53 | 0.00 / 0.00 | 0.000 | 11.31 | 11.31 | 6.87 | 0 | 0 | 1 | 42% | 2 → 2, 0 rises | – |
| virtual-set-50-materials-cubes-moving | 1 | 598 | 16.37 / 23.27 | 0.00 / 0.00 | 0.000 | 15.52 | 15.52 | 10.41 | 2 | 0 | 1 | 48% | 2 → 2, 0 rises | – |
