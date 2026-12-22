### Stress benchmark

Commit `686e40863ecf9e684ae12225f7fe9b1771212631`, a runtime unit built for release, on NVIDIA GeForce RTX 3090 with driver 595.112.07.

Times in ms, median / p99, or the median alone. CPU wait is what the engine waited on the GPU for the node from one frame to the next; CPU wait / GPU time is the ratio of their medians; CPU off the wait is each frame's whole frame less what its submission blocked on the GPU. Ticks not run are those dropped or refused between two frames drawn. Unpaced fps is the frames a second each Scene Render drew on a clock stepped with no pace, reported, not gated.

| stress project | Scene Render | frames | frame period | CPU wait | CPU wait / GPU time | whole frame | CPU off the wait | GPU time | gaps | ticks not run | most in flight | GPU busy | program epoch | unpaced fps |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| two-scene-renders | 1 | 601 | 16.59 / 17.55 | 0.00 / 0.00 | 0.000 | 5.45 | 5.45 | 6.01 | 0 | 0 | 2 | 71% | 2 → 2, 0 rises | – |
| two-scene-renders | 2 | 600 | 16.59 / 17.57 | 0.00 / 0.00 | 0.000 | 5.45 | 5.45 | 6.02 | 0 | 0 | 1 | 71% | 2 → 2, 0 rises | – |
| virtual-set-50-materials-cubes-moving | 1 | 577 | 17.09 / 25.77 | 0.00 / 0.00 | 0.000 | 17.01 | 17.01 | 10.42 | 22 | 0 | 1 | 51% | 2 → 2, 0 rises | – |
