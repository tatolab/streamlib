# Stress benchmark: before milestone 2, the milestone-2 merge, the end of milestone 3

RTX 3090, driver 595.112.07, release runtime units. Every stress project ran 3 times at each point, 10 s measured after a 20 s warm-up; each number is the median of the 3 runs. No other process shared the GPU in any run (`gpu_shared_with` is empty in all of them).

- **Before milestone 2:** 29d91d0c2, the committed baseline `rig-baseline-before-the-retained-frame-program.json` (Dec 16).
- **Milestone-2 merge:** 4c08bc4a9 (PR 4319).
- **End of milestone 3:** 4e1871bda, main with TAT-1082 and TAT-1101.

The milestone-2 merge and the end of milestone 3 were measured with the harness of 78893902e, the last whose CPU wait is the submission's alone, as the baseline's is: today's harness needs a record the milestone-2 engine does not write. The end of milestone 3 measured again with today's harness, which counts every engine wait on the GPU, gives the same numbers (CPU wait 0.00 to 0.16 ms).

Frame period is median / p99 ms. CPU wait is median ms. CPU per frame is the whole frame's median ms, the CPU's time from the frame's start to its answer.

| Stress project | Frame period: before → M2 → M3 | CPU wait | CPU per frame: M2 → M3 | GPU time: M2 → M3 | Frames in 10 s |
|---|---|---|---|---|---|
| virtual-set-1080p | 15.91 / 16.97 → 16.17 / 16.79 → 16.49 / 17.52 | 6.27 → 6.27 → 0.13 | 12.37 → 4.20 | 6.15 → 6.61 | 624 → 625 → 600 |
| virtual-set-4k | 31.82 / 33.95 → 30.71 / 32.27 → 32.40 / 34.07 | 24.41 → 24.42 → 0.14 | 30.63 → 4.23 | 24.24 → 25.11 | 314 → 326 → 398 |
| virtual-set-50-materials-camera-orbiting | 33.44 / 44.09 → 30.07 / 37.97 → 16.63 / 19.31 | 11.07 → 11.04 → 0.23 | 29.98 → 11.14 | 10.56 → 6.94 | 292 → 331 → 601 |
| virtual-set-50-materials-cubes-moving | 114.66 / 129.16 → 119.13 / 129.29 → 27.63 / 36.93 | 38.07 → 38.42 → 0.23 | 119.03 → 27.54 | 37.69 → 10.54 | 87 → 84 → 364 |
| virtual-set-instanced | 84.59 / 87.37 → 83.43 / 86.10 → 67.29 / 84.15 | 72.94 → 72.99 → 0.17 | 83.34 → 7.32 | 72.78 → 74.21 | 118 → 120 → 135 |
| two-scene-renders (each) | 16.08 / 17.05 → 16.04 / 16.92 → 16.65 / 17.57 | 6.25 → 6.21 → 0.13 | 13.01 → 4.57 | 6.06 → 6.08 | 622 → 625 → 600 |
| virtual-set-with-a-depth-model | 16.50 / 18.11 → 16.46 / 17.62 → 16.54 / 17.56 | 6.09 → 6.14 → 0.12 | 14.50 → 4.30 | 5.99 → 5.98 | 607 → 607 → 600 |
| virtual-set-with-segmentation-and-depth | 16.55 / 18.56 → 16.62 / 18.01 → 16.63 / 17.55 | 6.13 → 6.17 → 0.13 | 14.41 → 4.57 | 6.00 → 6.00 | 606 → 607 → 601 |

## Reading it

- **The CPU no longer waits on the GPU.** CPU wait was the GPU time itself before milestone 3 (6 ms at 1080p, 24 ms at 4K, 73 ms instanced) and is 0.1 to 0.2 ms at its end, in every stress project.
- **The CPU's time per frame fell 3 to 11 times**, to 4.2 to 4.6 ms on every scene at 60 fps, and to 4.2 ms at 4K from 30.6 ms.
- **The 50-material scenes are much faster.** The orbiting camera went from 30 fps with a gap on every frame to a steady 60 fps with none. The moving cubes went from 8.7 fps to 36 fps (4.3×). Their GPU time fell from 37.7 to 10.5 ms, as the retained frame program stopped re-declaring every frame.
- **GPU-bound scenes draw more frames:** 4K 314 → 398 in 10 s (+27%), instanced 118 → 135 (+14%). With two frames in flight the CPU prepares the next frame while the GPU draws.
- **The 60 fps scenes run at exactly 60.** At the milestone-2 merge Scene Render ran on a fixed 16 ms interval (62.5 fps); it now follows the project's 60/1 beat, so its period is 16.67 ms and it draws 600 frames in 10 s. Its p99 sits about 0.9 ms over the beat, at 17.5 to 17.6 ms on every 60 fps scene. That is a little higher than the milestone-2 merge on 1080p (16.79) and two-scene-renders (16.92), lower on the two AI scenes, and no frame missed its beat (no gaps). At 4K the p99 rose from 32.27 to 34.07 ms while the frames drawn rose 27%.
- **Milestone 2 alone changed no number here**, beyond run-to-run noise; its gains show only once milestone 3's retained frame program and frames in flight land on top of it.

## Worth a look

- **GPU time rose slightly between the two points** on three scenes: 1080p 6.15 → 6.61 ms (+7%), 4K 24.24 → 25.11 ms (+4%), instanced 72.78 → 74.21 ms (+2%). This measurement doesn't say why. Every Scene Render change between 4c08bc4a9 and 4e1871bda is pipelining work (TAT-1090, 1091, 1084, 1082, 1092, 1101); TAT-1153 finds which part costs it.
- **The moving cubes are still CPU-bound** at 27.5 ms per frame, which TAT-1128 owns.
