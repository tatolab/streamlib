### Stress benchmark

Commit `c6f9091aceaf6ed7817a2b91d219ab1254a82217`, a runtime unit built for release, on NVIDIA GeForce RTX 3090 with driver 595.112.07.

Times in ms, median / p99, or the median alone. CPU wait is what the engine waited on the GPU for the node from one frame to the next; CPU wait / GPU time is the ratio of their medians; CPU off the wait is each frame's whole frame less what its submission blocked on the GPU. Ticks not run are those dropped or refused between two frames drawn. Unpaced fps is the frames a second each Scene Render drew on a clock stepped with no pace, reported, not gated.

| stress project | Scene Render | frames | frame period | CPU wait | CPU wait / GPU time | whole frame | CPU off the wait | GPU time | gaps | ticks not run | most in flight | GPU busy | program epoch | unpaced fps |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| two-scene-renders | 1 | 600 | 16.58 / 17.52 | 0.00 / 0.00 | 0.000 | 5.34 | 5.34 | 6.04 | 0 | 0 | 2 | 74% | 2 → 2, 0 rises | – |
| two-scene-renders | 2 | 601 | 16.58 / 17.49 | 0.00 / 0.00 | 0.000 | 5.32 | 5.32 | 6.04 | 0 | 0 | 1 | 74% | 2 → 2, 0 rises | – |
| virtual-set-50-materials-camera-orbiting | 1 | 601 | 16.68 / 21.02 | 0.00 / 0.00 | 0.000 | 11.86 | 11.86 | 7.18 | 0 | 0 | 1 | 43% | 2 → 2, 0 rises | – |

- virtual-set-50-materials-camera-orbiting was measured on a GPU shared with gnome-shell (pid 5618) at 30% GPU utilization, --cr (pid 1932877) at 5% GPU utilization, --cr (pid 4160537) at 11% GPU utilization.
