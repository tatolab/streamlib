### Stress benchmark

Commit `232c30aae891f7c8e0ab6ccbabaab06e0efb8e2c` with uncommitted changes, a runtime unit built for release, on NVIDIA GeForce RTX 3090 with driver 595.112.07.

Times in ms, median / p99, or the median alone. CPU wait is what the engine waited on the GPU for the node from one frame to the next; CPU wait / GPU time is the ratio of their medians; CPU off the wait is each frame's whole frame less what its submission blocked on the GPU. Ticks not run are those dropped or refused between two frames drawn. Unpaced fps is the frames a second each Scene Render drew on a clock stepped with no pace, reported, not gated.

| stress project | Scene Render | frames | frame period | CPU wait | CPU wait / GPU time | whole frame | CPU off the wait | GPU time | gaps | ticks not run | most in flight | GPU busy | program epoch | unpaced fps |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| tat1166-2-segmentation | 1 | 3601 | 16.72 / 17.48 | 0.00 / 0.00 | 0.000 | 5.00 | 5.00 | 6.05 | 0 | 0 | 1 | 37% | 3 → 3, 0 rises | – |

- tat1166-2-segmentation was measured on a GPU shared with gnome-shell (pid 5618) at 8% GPU utilization, --cr (pid 4160537) at 16% GPU utilization.
