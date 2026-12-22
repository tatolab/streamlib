<!-- claude-projects-attribution: {"github_login":"tato123"} -->
_Requested by **Jonathan** · [project thread](https://claude.ai/code/project/chan_015fwti3Hi7QxFstBM5EuxUC?thread=cmsg_015fwti3Hi7QxFstBM5EuxUCQT1RVQ3BASi4QjTEUgWbf2)_

## What changed and why

Part of TAT-1095. This is the second of three parts; the first (the render graph compile) is merged. The third orders lists across nodes and closes the issue.

- **How a target starts and ends comes from the graph.** A target nothing reads afterwards is not stored, and a declared `DontCare` start loads nothing. An export is always stored, even when its pass declares a discard.
- **Draws into the same targets share one rendering scope**, when no barrier falls between them and the later draw loads what is there. A draw may move up past passes it does not depend on to join the scope before it. Otherwise the declared order stands.
- **A pass whose writes nobody reads is culled.** Only writes to transients can be culled.
- **A retained program keeps its compiles**, up to 16. A kept compile is used again only when the passes, the shape of every resource, and the state each resource enters in are all the same. Uniforms, transforms and which pool slot is bound are not part of that. The list is planned before the submit lock is taken and checked again under it.
- **A copy with a buffer touches only the one level it copies.** It used to be planned as reaching every level and layer. A copy between two textures still reaches the full range, because it does copy every level.
- **A clear reaches every level and layer**, whichever level the pass names, because that is what the recorded command does. Nothing in the tree names a partial clear today, so this changes no picture.
- **Lowered passes and raster lowering moved to files of their own.** That commit only moves code.

### Found and fixed while building this

- **A culled copy left its source marked as written.** A copy from a texture nothing wrote is refused. When such a copy was culled, closing the graph still marked its source as written, so the next tick's copy from it ran and read undefined memory. The source now stays as nothing wrote it, and a two-tick test holds that.

## Tests

On commit `c9ff60ece`, with synchronization validation on and the first validation error stopping the test. The validation layer is 1.4.341, except in the second lavapipe run, which ran on the coordinator's machine with layer 1.3.275 and this commit's patch applied there:

| Run | Result |
|---|---|
| Full engine library with hardware tests, RTX 3090 | 3890 passed, 0 failed, 5 skipped |
| Full engine library, lavapipe, first run | 3633 passed, **1 failed**, 261 skipped |
| Full engine library, lavapipe, second run, on the coordinator's machine | 3808 passed, **10 failed**, 75 skipped |
| Stepped picture hashes, both GPUs | unchanged |

- **The first run's one failure is an existing race that this change does not touch:** `a_lease_taken_while_the_unleased_service_stops_starts_it_once_it_has_stopped`. Stopping the service says it is done before the old supervisor lets go of the lock file. That is TAT-1189, fixed separately. It did not fail in the second run.
- **Nine of the second run's failures are hazards reported in `device_export_and_write_back_tests`**, five read-after-write and four write-after-write. All nine give the same kind of hazard on `main` (232c30aae) in the same setup, and this change does not touch that code. All 15 tests of that file pass with layer 1.4.341, on lavapipe and on the 3090. The host waits for the first copy between the two submissions. That the older layer cannot see this wait is the likely cause, but it is not confirmed.
- **The tenth is a message from the validation layer about itself:** "timeout waiting for timeline semaphore state, most likely a validation bug". That test passes 3 times out of 3 on its own.
- **Both 50-material stress scenes draw the same pictures as before this PR.** They were drawn on a stepped clock at 1080p on the 3090, twice on each commit, and every hash matches: all 241 time codes of the orbiting camera, and all 25 pictures of the moving cubes. The cubes were held at fixed poses instead of swinging.
- **That comparison ran without anti-aliasing**, because its history makes every picture new. The ordinary stepped picture test has anti-aliasing on, but its scene has no MaterialX materials. So no test compares merged draws and anti-aliasing together.
- The compile is tested as data: golden lists, plus random graphs judged by an independent checker written from the Vulkan rules, which now also tracks what each target holds.
- **A producer and its consumer in one compile behave as on `main`.** The same tests ran on this commit and on `main` (232c30aae), on lavapipe on the coordinator's machine. Every printed line is identical, and neither shows a synchronization hazard. On the 3090: 11 of the 12 tests pass on each, with no synchronization hazard, and what each node sees is identical.
  - A linked consumer sees the producer's new picture.
  - In a loop, the reader sees this compile's picture when the producer comes first in node order, and the one before otherwise.
  - Two nodes in a chain behind a loop have the same depth.
  - **One test fails on both, the same way:** a consumer copying a surface its producer first writes in the same compile is refused (`RunRefused`). `main` already does this, and it goes to TAT-1182.

### Revert proof

Each behavior was undone on its own, and the file restored afterwards. **41 reverts fail a test**, 40 on the 3090 and 1 on lavapipe on the coordinator's machine. Reverts that stayed green: none.

- **One was caught by the validation layer**, as a write-after-write hazard: submitting several lists together without recording again a list whose starting states have changed.
- **All the others were caught only by assertions** on the compiled graph, the refusal, the pixels or the counters. The layer reported nothing for them.
- **Two more did not compile and are not counted.** One was corrected and run as `storedeclared2`, the one on lavapipe. The other compared pass names, which only test builds have, so there was no behavior to break.

Each one, with the tests it fails, is in [gate-results.txt](https://gh-artifact.tatolab.com/streamlib/tat-1095/pr-b/gate-results.txt).

## Speed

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

## Gates

`cargo fmt --check`, both workspace clippy runs, `cargo xtask check-all-source-gates`, `scripts/run-structure-lints.sh` and the word check pass on every commit, and so do the graph tests on lavapipe. Every gate and test run is in [gate-results.txt](https://gh-artifact.tatolab.com/streamlib/tat-1095/pr-b/gate-results.txt).

## Notes for the owner

- **Merging helps scenes with many materials, and culling does nothing for Scene Render today.** With 50 materials, 32 MaterialX draws over the same color and depth targets now share one scope (see Speed). A scene without MaterialX materials, like the one the stepped picture test draws, merged nothing in 304 recorded graphs. No recorded Scene Render graph had a culled pass.
- **One limit remains across lists.** A registration holds one state for a whole texture, so a level nothing wrote counts as written once a list has written another level. Within one list the levels are told apart. The same limit lets a list that only samples a never-written texture make the next list accept a copy from it. This is TAT-1188.
- **A culled pass reports no GPU time**, and an error that only its own compile or recording would have raised no longer shows. Missing levels and layers, wrong kinds and wrong formats are still refused, because lowering checks every pass on every tick.
- A refusal from the compile answers `RunRefused` and names the pass in its message, but not in the `refused_by` field.
- **`members_on_the_beat_are_compiled_at_the_clocks_compile_point` can still fail under load**, on `main` too. That is TAT-1187, and it did not fail in these runs.
- **Nothing here was built or run on a Mac**, and the macOS CI job is switched off.

🤖 Generated with [Claude Code](https://claude.com/claude-code)
