### Stress benchmark

Commit `c6f9091aceaf6ed7817a2b91d219ab1254a82217`, a runtime unit built for release, on NVIDIA GeForce RTX 3090 with driver 595.112.07.

Times in ms, median / p99, or the median alone. CPU wait is what the engine waited on the GPU for the node from one frame to the next; CPU wait / GPU time is the ratio of their medians; CPU off the wait is each frame's whole frame less what its submission blocked on the GPU. Ticks not run are those dropped or refused between two frames drawn. Unpaced fps is the frames a second each Scene Render drew on a clock stepped with no pace, reported, not gated.

| stress project | Scene Render | frames | frame period | CPU wait | CPU wait / GPU time | whole frame | CPU off the wait | GPU time | gaps | ticks not run | most in flight | GPU busy | program epoch | unpaced fps |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| two-scene-renders | 1 | 600 | 16.62 / 17.48 | 0.00 / 0.00 | 0.000 | 5.03 | 5.03 | 5.99 | 0 | 0 | 2 | 71% | 2 → 2, 0 rises | – |
| two-scene-renders | 2 | 601 | 16.63 / 17.43 | 0.00 / 0.00 | 0.000 | 5.04 | 5.04 | 5.99 | 0 | 0 | 1 | 71% | 2 → 2, 0 rises | – |
| virtual-set-50-materials-camera-orbiting | 1 | 600 | 16.59 / 20.16 | 0.00 / 0.00 | 0.000 | 11.19 | 11.19 | 6.82 | 0 | 0 | 1 | 41% | 2 → 2, 0 rises | – |
| virtual-set-50-materials-cubes-moving | 1 | 600 | 16.32 / 25.03 | 0.00 / 0.00 | 0.000 | 15.62 | 15.62 | 10.38 | 7 | 0 | 1 | 49% | 2 → 2, 0 rises | – |
