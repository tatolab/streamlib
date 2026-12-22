### Stress benchmark

Commit `4c08bc4a9f9790f03a880c6f2c0c43ef92a881fe`, a runtime unit built for an unrecorded profile, on NVIDIA GeForce RTX 3090 with driver 595.112.07.

These timings are of a unit not built for release, so they are not comparable with a release unit's.

Times in ms, median / p99, or the median alone. CPU wait is each frame's wait on the GPU for its submission; CPU wait / GPU time is the ratio of their medians; CPU off the wait is each frame's whole frame less its wait. Unpaced fps is the frames a second each Scene Render drew on a clock stepped with no pace, reported, not gated.

| stress project | Scene Render | frames | frame period | CPU wait | CPU wait / GPU time | whole frame | CPU off the wait | GPU time | gaps | GPU busy | program epoch | unpaced fps |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| two-scene-renders | 1 | 625 | 16.05 / 16.92 | 6.15 / 6.34 | 1.026 | 13.01 | 6.85 | 6.00 | 1 | 75% | – | – |
| two-scene-renders | 2 | 625 | 16.01 / 16.94 | 6.35 / 9.27 | 1.060 | 13.18 | 6.68 | 5.99 | 0 | 75% | – | – |
| virtual-set-1080p | 1 | 625 | 16.18 / 16.76 | 6.25 / 6.68 | 1.020 | 12.37 | 6.09 | 6.13 | 0 | 38% | – | – |
| virtual-set-4k | 1 | 326 | 30.71 / 32.84 | 24.38 / 25.06 | 1.008 | 30.63 | 6.22 | 24.18 | 326 | 79% | – | – |
| virtual-set-50-materials-camera-orbiting | 1 | 331 | 30.07 / 37.97 | 11.15 / 18.29 | 1.043 | 29.98 | 18.73 | 10.69 | 331 | 36% | – | – |
| virtual-set-50-materials-cubes-moving | 1 | 84 | 119.51 / 126.45 | 38.70 / 39.50 | 1.019 | 119.45 | 80.90 | 37.98 | 85 | 32% | – | – |
| virtual-set-instanced | 1 | 121 | 82.71 / 86.29 | 72.46 / 72.88 | 1.003 | 82.62 | 10.16 | 72.22 | 122 | 87% | – | – |
| virtual-set-with-a-depth-model | 1 | 607 | 16.52 / 17.62 | 6.11 / 10.71 | 1.023 | 14.50 | 6.50 | 5.98 | 0 | 46% | – | – |
| virtual-set-with-segmentation-and-depth | 1 | 607 | 16.59 / 17.85 | 6.16 / 10.90 | 1.025 | 14.41 | 6.66 | 6.00 | 0 | 40% | – | – |
