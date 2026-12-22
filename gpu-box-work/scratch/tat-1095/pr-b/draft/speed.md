RTX 3090, release builds, 10 s a run. `main` here is 852be048f, from before part A. The three builds alternate within each round. Each figure is the median of the runs' medians, with the range, in ms.

| 50 materials, cubes moving (8 rounds) | `main` | Part A | This PR |
|---|---|---|---|
| **GPU time** | 10.43 (10.32-10.48) | 10.43 (10.32-10.44) | **8.62 (8.55-8.64)** |
| Whole frame, CPU | 16.52 (15.93-16.95) | 16.29 (16.00-17.03) | 16.32 (15.69-16.72) |
| Recording | 1.01 (0.96-1.04) | 0.93 (0.91-0.96) | 0.80 (0.75-0.83) |
| Binding resolution | 2.48 (2.44-2.55) | 2.58 (2.51-2.67) | 2.58 (2.54-2.63) |
| Frame gaps, each run | 2, 1, 3, 8, 7, 8, 8, 15 | 5, 5, 1, 9, 0, 21, 14, 17 | 15, 2, 13, 4, 4, 4, 16, 4 |

| 50 materials, camera orbiting (3 rounds) | `main` | Part A | This PR |
|---|---|---|---|
| **GPU time** | 7.19 (7.18-7.21) | 7.18 (7.17-7.18) | **5.78 (5.75-5.81)** |
| Whole frame, CPU | 11.89 (11.71-12.07) | 12.03 (11.86-12.03) | 11.90 (11.46-12.01) |
| Recording | 0.95 (0.95-0.98) | 0.91 (0.90-0.92) | 0.77 (0.72-0.77) |
| Binding resolution | 2.40 (2.34-2.41) | 2.51 (2.49-2.53) | 2.51 (2.51-2.56) |
| Frame gaps, each run | 0, 0, 1 | 0, 0, 0 | 0, 0, 0 |

| Two scenes, the first of the two (3 rounds) | `main` | Part A | This PR |
|---|---|---|---|
| GPU time | 6.06 (6.03-6.06) | 6.04 (6.03-6.08) | 5.87 (5.86-5.91) |
| **Whole frame, CPU** | 5.49 (5.38-5.63) | 5.65 (5.34-5.68) | **5.70 (5.65-5.80), slower** |
| Recording | 0.40 (0.39-0.41) | 0.42 (0.41-0.43) | 0.39 (0.38-0.40) |
| Binding resolution | 0.88 (0.86-0.88) | 0.93 (0.89-0.93) | 0.98 (0.95-1.03) |
| Frame gaps, each run | 0, 0, 0 | 0, 0, 0 | 0, 0, 1 |

- **The GPU saving is 1.8 ms with cubes moving and 1.4 ms with the camera orbiting**, in every round. It comes from merging: 32 MaterialX draws over the same color and depth targets now share one rendering scope. Before this PR each one loaded and stored both targets behind its own barriers. Per frame that is 53 scopes down to 22 and 120 barriers down to 58. No pass is culled there.
- **Two scenes is slower than `main` on the CPU in all three rounds:** 5.49 to 5.65, 5.38 to 5.80 and 5.63 to 5.70. The second of the two scenes shows the same.
- **Binding resolution is about 0.1 ms over `main` in all three scenes.** In the two 50-material scenes all of that was already there in part A, and shorter recording makes up for it. In the two-scenes project this PR adds part of it, and recording saves too little to make up for it. The cause is not known yet, and it will be followed up.
- **With cubes moving, the frame's CPU time shows no clear change.** This PR was faster than `main` in 7 of 8 rounds, by 0.02 to 0.68 ms, and slower in one, by 0.79 ms. From about round 4 all three builds got about 0.5 ms slower, when Chrome was in use on the desktop, so only compare within a round.
- **Frame gaps vary too much to claim either way.** `main` has the same stalls: Python's garbage collector stops the Scene Render node about every 16 frames, measured earlier on `main` and part A, not on these runs. That is TAT-1150.
- **A retained program compiles only while the project settles.** The last compile came 6 s into the run with two scenes, 15 s with the camera orbiting and 16 s with cubes moving. After that, every tick of a retained program used a kept compile: 2,924 of 2,924 with two scenes, 1,095 of 1,095 with the camera orbiting and 813 of 813 with cubes moving. With cubes moving, about two one-shot lists of one pass each are still compiled every frame, since a one-shot list never keeps its compile.
- **Not measured for this PR:** a helper's wait for its tick answer, and planning time on its own.

Every run is in [speed-results.txt](https://gh-artifact.tatolab.com/streamlib/tat-1095/pr-b/speed-results.txt).
