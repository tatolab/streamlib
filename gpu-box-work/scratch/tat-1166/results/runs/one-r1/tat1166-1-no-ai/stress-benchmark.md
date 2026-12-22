### Stress benchmark

Commit `232c30aae891f7c8e0ab6ccbabaab06e0efb8e2c` with uncommitted changes, a runtime unit built for release, on NVIDIA GeForce RTX 3090 with driver 595.112.07.

Times in ms, median / p99, or the median alone. CPU wait is what the engine waited on the GPU for the node from one frame to the next; CPU wait / GPU time is the ratio of their medians; CPU off the wait is each frame's whole frame less what its submission blocked on the GPU. Ticks not run are those dropped or refused between two frames drawn. Unpaced fps is the frames a second each Scene Render drew on a clock stepped with no pace, reported, not gated.

| stress project | Scene Render | frames | frame period | CPU wait | CPU wait / GPU time | whole frame | CPU off the wait | GPU time | gaps | ticks not run | most in flight | GPU busy | program epoch | unpaced fps |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| tat1166-1-no-ai | 1 | 3601 | 16.74 / 17.52 | 0.00 / 0.00 | 0.000 | 4.78 | 4.78 | 6.38 | 0 | 0 | 1 | 39% | 2 → 2, 0 rises | – |

- tat1166-1-no-ai was measured on a GPU shared with gnome-shell (pid 5618) at 11% GPU utilization, --cr (pid 4160537) at 8% GPU utilization.
