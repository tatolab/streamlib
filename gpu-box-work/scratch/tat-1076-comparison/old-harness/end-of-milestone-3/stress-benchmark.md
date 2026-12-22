### Stress benchmark

Commit `4e1871bda88e228dd4b5cbf75a0515a3a6ea5c61`, a runtime unit built for release, on NVIDIA GeForce RTX 3090 with driver 595.112.07.

Times in ms, median / p99, or the median alone. CPU wait is each frame's wait on the GPU for its submission; CPU wait / GPU time is the ratio of their medians; CPU off the wait is each frame's whole frame less its wait. Unpaced fps is the frames a second each Scene Render drew on a clock stepped with no pace, reported, not gated.

| stress project | Scene Render | frames | frame period | CPU wait | CPU wait / GPU time | whole frame | CPU off the wait | GPU time | gaps | GPU busy | program epoch | unpaced fps |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| two-scene-renders | 1 | 601 | 16.65 / 17.55 | 0.13 / 0.21 | 0.021 | 4.57 | 4.43 | 6.05 | 0 | 72% | 2 → 2, 0 rises | – |
| two-scene-renders | 2 | 600 | 16.61 / 17.54 | 0.13 / 0.52 | 0.022 | 4.46 | 4.33 | 6.05 | 0 | 72% | 2 → 2, 0 rises | – |
| virtual-set-1080p | 1 | 600 | 16.49 / 17.49 | 0.13 / 0.42 | 0.020 | 4.20 | 4.07 | 6.61 | 0 | 40% | 2 → 2, 0 rises | – |
| virtual-set-4k | 1 | 401 | 17.65 / 33.88 | 0.14 / 0.48 | 0.005 | 4.27 | 4.13 | 24.94 | 200 | 100% | 2 → 2, 0 rises | – |
| virtual-set-50-materials-camera-orbiting | 1 | 601 | 16.50 / 19.31 | 0.23 / 0.49 | 0.033 | 11.25 | 11.03 | 6.95 | 0 | 42% | 2 → 2, 0 rises | – |
| virtual-set-50-materials-cubes-moving | 1 | 364 | 27.55 / 37.31 | 0.23 / 0.53 | 0.022 | 27.47 | 27.24 | 10.54 | 341 | 34% | 2 → 2, 0 rises | – |
| virtual-set-instanced | 1 | 136 | 67.19 / 84.15 | 0.17 / 0.32 | 0.002 | 7.32 | 7.15 | 73.90 | 136 | 101% | 2 → 2, 0 rises | – |
| virtual-set-with-a-depth-model | 1 | 600 | 16.54 / 17.58 | 0.13 / 0.18 | 0.021 | 4.30 | 4.17 | 5.98 | 0 | 39% | 2 → 2, 0 rises | – |
| virtual-set-with-segmentation-and-depth | 1 | 601 | 16.62 / 17.55 | 0.13 / 0.21 | 0.021 | 4.57 | 4.44 | 6.00 | 0 | 42% | 2 → 2, 0 rises | – |
