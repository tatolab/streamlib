### Stress benchmark

Commit `4e1871bda88e228dd4b5cbf75a0515a3a6ea5c61`, a runtime unit built for release, on NVIDIA GeForce RTX 3090 with driver 595.112.07.

Times in ms, median / p99, or the median alone. CPU wait is what the engine waited on the GPU for the node from one frame to the next; CPU wait / GPU time is the ratio of their medians; CPU off the wait is each frame's whole frame less what its submission blocked on the GPU. Ticks not run are those dropped or refused between two frames drawn. Unpaced fps is the frames a second each Scene Render drew on a clock stepped with no pace, reported, not gated.

| stress project | Scene Render | frames | frame period | CPU wait | CPU wait / GPU time | whole frame | CPU off the wait | GPU time | gaps | ticks not run | most in flight | GPU busy | program epoch | unpaced fps |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| two-scene-renders | 1 | 599 | 16.70 / 17.52 | 0.00 / 0.00 | 0.000 | 4.66 | 4.66 | 6.04 | 0 | 0 | 1 | 73% | 2 → 2, 0 rises | – |
| two-scene-renders | 2 | 601 | 16.67 / 17.58 | 0.00 / 0.00 | 0.000 | 4.59 | 4.59 | 6.04 | 0 | 0 | 1 | 73% | 2 → 2, 0 rises | – |
| virtual-set-1080p | 1 | 600 | 16.50 / 17.46 | 0.00 / 0.00 | 0.000 | 4.12 | 4.12 | 6.58 | 0 | 0 | 1 | 39% | 3 → 3, 0 rises | – |
| virtual-set-4k | 1 | 397 | 32.56 / 34.20 | 0.00 / 0.00 | 0.000 | 4.50 | 4.50 | 25.13 | 203 | 203 | 2 | 100% | 2 → 2, 0 rises | – |
| virtual-set-50-materials-camera-orbiting | 1 | 601 | 16.57 / 19.84 | 0.00 / 0.00 | 0.000 | 11.17 | 11.17 | 6.96 | 0 | 0 | 1 | 42% | 2 → 2, 0 rises | – |
| virtual-set-50-materials-cubes-moving | 1 | 374 | 26.98 / 35.84 | 0.16 / 0.33 | 0.015 | 26.90 | 26.73 | 10.52 | 352 | 0 | 1 | 36% | 2 → 2, 0 rises | – |
| virtual-set-instanced | 1 | 135 | 67.37 / 84.00 | 0.00 / 0.00 | 0.000 | 7.31 | 7.31 | 74.00 | 136 | 461 | 2 | 100% | 2 → 2, 0 rises | – |
| virtual-set-with-a-depth-model | 1 | 601 | 16.56 / 17.56 | 0.00 / 0.00 | 0.000 | 4.36 | 4.36 | 5.98 | 0 | 0 | 1 | 40% | 2 → 2, 0 rises | – |
| virtual-set-with-segmentation-and-depth | 1 | 600 | 16.61 / 17.55 | 0.00 / 0.00 | 0.000 | 4.49 | 4.49 | 6.01 | 0 | 0 | 2 | 42% | 2 → 2, 0 rises | – |
