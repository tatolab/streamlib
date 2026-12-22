### Stress benchmark

Commit `c6f9091aceaf6ed7817a2b91d219ab1254a82217`, a runtime unit built for release, on NVIDIA GeForce RTX 3090 with driver 595.112.07.

Times in ms, median / p99, or the median alone. CPU wait is what the engine waited on the GPU for the node from one frame to the next; CPU wait / GPU time is the ratio of their medians; CPU off the wait is each frame's whole frame less what its submission blocked on the GPU. Ticks not run are those dropped or refused between two frames drawn. Unpaced fps is the frames a second each Scene Render drew on a clock stepped with no pace, reported, not gated.

| stress project | Scene Render | frames | frame period | CPU wait | CPU wait / GPU time | whole frame | CPU off the wait | GPU time | gaps | ticks not run | most in flight | GPU busy | program epoch | unpaced fps |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| two-scene-renders | 1 | 599 | 16.90 / 17.48 | 0.00 / 0.00 | 0.000 | 4.95 | 4.95 | 5.95 | 0 | 0 | 2 | 70% | 2 → 2, 0 rises | – |
| two-scene-renders | 2 | 600 | 16.90 / 17.37 | 0.00 / 0.00 | 0.000 | 4.95 | 4.95 | 5.96 | 0 | 0 | 1 | 70% | 2 → 2, 0 rises | – |
| virtual-set-50-materials-camera-orbiting | 1 | 601 | 16.75 / 18.41 | 0.00 / 0.00 | 0.000 | 11.08 | 11.08 | 6.83 | 1 | 0 | 1 | 41% | 2 → 2, 0 rises | – |
| virtual-set-50-materials-cubes-moving | 1 | 601 | 16.35 / 24.72 | 0.00 / 0.00 | 0.000 | 15.54 | 15.54 | 10.36 | 3 | 0 | 1 | 48% | 2 → 2, 0 rises | – |
