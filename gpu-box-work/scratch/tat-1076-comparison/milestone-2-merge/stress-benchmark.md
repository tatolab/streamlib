### Stress benchmark

Commit `4c08bc4a9f9790f03a880c6f2c0c43ef92a881fe`, a runtime unit built for an unrecorded profile, on unknown with driver 595.112.07.

These timings are of a unit not built for release, so they are not comparable with a release unit's.

Times in ms, median / p99, or the median alone. CPU wait is what the engine waited on the GPU for the node from one frame to the next; CPU wait / GPU time is the ratio of their medians; CPU off the wait is each frame's whole frame less what its submission blocked on the GPU. Ticks not run are those dropped or refused between two frames drawn. Unpaced fps is the frames a second each Scene Render drew on a clock stepped with no pace, reported, not gated.

| stress project | Scene Render | frames | frame period | CPU wait | CPU wait / GPU time | whole frame | CPU off the wait | GPU time | gaps | ticks not run | most in flight | GPU busy | program epoch | unpaced fps |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|

- **two-scene-renders** failed; the end of why:

```text
Pcnoz5p8l13yr0o4srom5eepl's CPU wait on the GPU, host_waits_on_gpu_work_ms in the records over the window: there are no frame times to spread
```
- **virtual-set-1080p** failed; the end of why:

```text
Pia8ko8al3a7xvafupqobxczk's CPU wait on the GPU, host_waits_on_gpu_work_ms in the records over the window: there are no frame times to spread
```
- **virtual-set-4k** failed; the end of why:

```text
Phloqzc4u2fsqqpyh87yhgy4a's CPU wait on the GPU, host_waits_on_gpu_work_ms in the records over the window: there are no frame times to spread
```
- **virtual-set-50-materials-camera-orbiting** failed; the end of why:

```text
Pn11mldwa0neo3mrugl1niwn9's CPU wait on the GPU, host_waits_on_gpu_work_ms in the records over the window: there are no frame times to spread
```
- **virtual-set-50-materials-cubes-moving** failed; the end of why:

```text
Pajbx4533yh48n5oflplfqmfl's CPU wait on the GPU, host_waits_on_gpu_work_ms in the records over the window: there are no frame times to spread
```
- **virtual-set-instanced** failed; the end of why:

```text
Pggc9k2kb20onc3pwcu3t6k9w's CPU wait on the GPU, host_waits_on_gpu_work_ms in the records over the window: there are no frame times to spread
```
- **virtual-set-with-a-depth-model** failed; the end of why:

```text
Pq7tor2do87w5fkhrf1eci5lg's CPU wait on the GPU, host_waits_on_gpu_work_ms in the records over the window: there are no frame times to spread
```
- **virtual-set-with-segmentation-and-depth** failed; the end of why:

```text
Pxsksrq4roop3j8w39ivska3c's CPU wait on the GPU, host_waits_on_gpu_work_ms in the records over the window: there are no frame times to spread
```
