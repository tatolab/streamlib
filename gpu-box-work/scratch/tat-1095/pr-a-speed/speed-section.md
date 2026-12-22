## Speed

**The first version of this PR slowed Scene Render down. Its frame time is now within about 0.15 ms of `main`'s.** An earlier version of this section said an optimized build showed no clear change. That was wrong: it looked only at one small list's tick answer, and the stress benchmark shows the slowdown plainly.

**Cause:** planning kept one map entry for every level and layer of every texture a pass reads. Each draw of a 50-material scene binds the whole material array, so a frame went through about 38,000 entries and planning took over 1 ms. The last commit keeps one state for a whole image and splits it only when a pass names part of it. It also merges repeated samples of one texture in a pass.

RTX 3090, release builds, 10 s a run. `main` is 852be048f and this PR is c6f9091ac: 3 runs each, alternating on a quiet box. **The middle column, 686e4086, is from earlier rounds**, not from the same session. Each figure is the median of the runs' medians, with the range, in ms. Gaps are counted per run.

| Two scenes | `main` (3 runs) | Before the last commit, earlier rounds (10) | This PR (3) |
|---|---|---|---|
| Whole frame | 4.93 (4.91-4.99) | 5.49 (5.42-5.55) | 4.96 (4.95-5.03) |
| Recording | 0.38 (0.37-0.39) | 0.74 (0.71-0.77) | 0.38 (0.37-0.39) |
| Binding resolution | 0.85 (0.85-0.87) | 0.97 (0.95-0.99) | 0.89 (0.88-0.90) |
| Frame gaps | 0 | 0 | 0 |
| Frame period p99 | 17.42 (17.42-17.44) | 17.59 (17.57-17.60) | 17.48 (17.39-17.48) |

| 50 materials, cubes moving | `main` (3 runs) | Before the last commit, earlier rounds (10) | This PR (3) |
|---|---|---|---|
| Whole frame | 15.48 (15.36-15.86) | 16.83 (16.67-17.01) | 15.62 (15.54-16.05) |
| Recording | 0.94 (0.94-0.95) | 1.95 (1.93-1.97) | 0.88 (0.87-0.89) |
| Binding resolution | 2.35 (2.33-2.45) | 2.66 (2.62-2.70) | 2.49 (2.48-2.60) |
| Frame gaps | 1 (0-2) | 18.5 (1-33) | 7 (3-8) |
| Frame period p99 | 23.48 (22.93-23.61) | 25.59 (24.15-27.67) | 25.03 (24.72-25.38) |

| 50 materials, camera orbiting | `main` (3 runs) | Before the last commit, earlier rounds (4) | This PR (3) |
|---|---|---|---|
| Whole frame | 11.10 (11.02-11.19) | 12.33 (12.28-12.57) | 11.18 (11.08-11.19) |
| Recording | 0.88 (0.88-0.89) | 1.83 (1.82-1.84) | 0.82 (0.81-0.83) |
| Binding resolution | 2.26 (2.22-2.34) | 2.54 (2.50-2.65) | 2.36 (2.34-2.38) |
| Frame gaps | 0 | 0 | 0 (0-1) |
| Frame period p99 | 18.00 (17.97-20.01) | 21.32 (19.16-21.62) | 18.41 (18.23-20.16) |

**What is left**
- **0.03 ms on two scenes, 0.08 ms on camera orbiting and 0.14 ms on cubes moving.** It sits in binding resolution, where each pass's list of accesses is now built. Recording is as fast as on `main`, or slightly faster.
- One camera-orbiting run had 1 gap, where `main` had none.

**Whether gaps rise a little on cubes moving is still open.** These are all 30 runs from the rounds that ran both builds. The first three rounds ran earlier versions of the fix; only the last ran c6f9091ac.

| Round | `main`, gaps per run | This PR, gaps per run |
|---|---|---|
| fix1 | 0 | 10 |
| fix2 | 1, 2, 0 | 3, 8, 2 |
| tail8 | 2, 4, 4, 1, 6, 2, 6, 6 | 4, 0, 3, 2, 1, 3, 5, 1 |
| final1 | 0, 2, 1 | 3, 7, 8 |
| **Mean of 15 runs** | **2.5** | **4.0** |

- **A small rise in gaps is neither shown nor excluded:** the one-sided permutation test gives p of about 0.07. The last round points to a rise, and the longest round points the other way.
- The rest of the frame is close to level: mean p99 is 24.39 ms against 24.09 (p 0.15), and mean whole-frame time 15.66 ms against 15.60 (p 0.19).
- There are no more slow frames than on `main`: about 34 a run in both, each about 7 ms longer than the rest.
- **Those slow frames come from a stall `main` has too.** About every 16 frames, Python's garbage collector stops the Scene Render node for around 7 ms, which leaves the frame close to the 25 ms gap limit. Runs with a longer pause tend to have more gaps: the rank correlation over the 30 runs is 0.52 (0.71 for `main`, 0.30 for this PR). This PR does not change the pause.

The tick answer of one small list, from the first version, 10 rounds each, mean of medians in µs. It was not measured again after the fix:

| Build | Case | `main` | First version |
|---|---|---|---|
| Debug | off the beat | 679 (640-725) | **768 (731-833), slower** |
| Debug | on the beat | 779 (643-854) | 786 (697-916) |
| Optimized | off the beat | 273 (213-389) | 240 (212-266) |
| Optimized | on the beat | 279 (190-428) | 308 (213-448) |

Every run is in `speed-results.txt`.
