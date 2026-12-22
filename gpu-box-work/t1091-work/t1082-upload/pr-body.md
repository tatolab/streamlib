<!-- claude-projects-attribution: {"github_login":"tato123"} -->
_Requested by **Jonathan** · [project thread](https://claude.ai/code/project/chan_015fwti3Hi7QxFstBM5EuxUC?thread=cmsg_015fwti3Hi7QxFstBM5EuxUCQT1RVQ3BASi4QjTEUgWbf2)_

## What

Scene Render no longer makes the CPU wait on the GPU when an object moves, and the stress benchmark now counts every wait, wherever it happens.

Most of TAT-1082 was already on main: frames returning at their submit, retained frame programs, and the shared storage buffer that is only read (TAT-1115). What was left was one needless wait, a benchmark that couldn't see it, and tests with two frames in flight.

- **Moving an object no longer rewrites the draw order** (`scene_render_uploaded_drawing.py`). Each time the scene was taken up again, every index buffer was put back in its laid-out order and then written again in its see-through order. That was two whole rewrites a frame, and the first waited for the frame on the GPU. An index buffer is now written only when the order its view draws in changes.
- **A write that fails is never taken for one that landed.** The buffer or texture is written again the next time.
- **The benchmark counts every CPU wait on the GPU.** The engine times each wait on a fence, a timeline or a device where it calls Vulkan, totals them for the helper it waited for, and sends the total with the helper's next tick. Before, only the frame's own submission was measured, so a wait in a refill or an upload was invisible.
- **The results also show** the ticks not run and the most frames in flight. Their layout is version 4; baselines keep theirs.
- **"CPU off the wait" takes out only time blocked on the GPU.** A frame answered at its submit used to have about 0.3 ms of its own CPU time taken out too.
- **The speed gate lets a missed-beat median land one beat later.** At 4K and in the instanced scene every frame lasts a whole number of beats, so runs of one commit have median periods of 67 or 83 ms with as many frames drawn. The 10% limit on frames drawn still catches a slower run, and a scene that holds 60 fps is held as before.
- **`rig-baseline-of-main.json` is taken again,** as its own commit, because the old one still allowed a 6 ms wait at 1080p.

## Results

RTX 3090, release build, 10 s paced at 60 fps. Moving cubes, 3 runs each way, alternating; only the Scene package differs:

| 50 materials, cubes moving | before | after |
|---|---|---|
| CPU wait on the GPU, median of each run | 21.3–24.3 ms | 0.17–0.18 ms |
| worst single frame | 28.4 ms | 0.61 ms |
| frames drawn in 10 s | 117–119 | 344–353 |
| frame period, median of each run | 90.8–93.8 ms | 28.5–29.2 ms |

The desktop used 6–22% of the GPU during the three runs after and the last run before. Three later runs with an idle GPU drew 367–373 frames; the new baseline holds those.

The GPU's clock ran at about 1,050 MHz before and 1,850 MHz after, so part of the frame-rate gain is the faster clock. The drop in wait is the rewrites being gone: in a separate diagnostic run they took about 90% of the wait.

Every other scene, median of 3 runs, against main's baseline of Dec 16. Those gains are mostly work already on main, not this pull request:

| stress project | CPU wait | frames in 10 s | ticks not run |
|---|---|---|---|
| virtual-set-1080p | 6.24 → 0.00 ms | 624 → 600 | 0 |
| virtual-set-4k | 24.50 → 0.00 ms | 341 → 399 | about 200 |
| two-scene-renders | 6.21 → 0.00 ms | 620 → 600 each | 0 |
| virtual-set-instanced | 73.01 → 0.00 ms | 123 → 135 | about 466 |
| 50 materials, camera orbiting | 7.20 → 0.00 ms | 528 → 600 | 0 |
| with a depth model | 6.06 → 0.00 ms | 622 → 601 | 0 |
| with segmentation and depth | 6.11 → 0.00 ms | 607 → 600 | 0 |

600 frames is the full 60 fps. The old baseline ran at 62.5 Hz.

**How the issue's two goals were measured**
- **CPU wait under 0.5 ms at 1080p:** 0.00 ms, median and 99th percentile.
- **Frame period within 1 ms of the larger of CPU and GPU time:** measured at 4K, as the average frame. At 1080p both are far below the 16.67 ms tick, so the period is only the pacing. At 4K the GPU is the limit: 399 frames in 10 s is 25.1 ms a frame, against 25.1 ms of GPU time. The average is used because frames land on ticks, so single periods are 16.7 or 33.3 ms and their median (32.6 ms) says nothing.

## How it was tested

**Each of these was red without its part of the change:**

| Test | Red without it |
|---|---|
| `test_moving_an_object_writes_no_index_buffer_while_the_order_stays` | two more writes of the index buffer |
| `test_an_index_buffer_whose_write_failed_after_landing_is_written_again` | the buffer keeps the order the failed write left |
| `a_vertex_buffer_refilled_beside_a_tick_in_flight_waits_for_it` | "the next tick carries the refill's wait: 0 ns", with the counting on the bridge left out |
| `a_program_declared_again_beside_a_tick_in_flight_leaves_that_tick_its_textures` | "the textures the new declaration holds are made once the GPU is idle", with the wait after an acquisition left out |
| `a_texture_written_beside_a_tick_in_flight_is_read_as_it_was` | the next tick draws the pixels before, with the copy submitted late |

**Full verification, on f62192569.** This branch is that code rebased onto main, which added only #4358's test and CI files, plus two later commits: the speed gate's beat and the baselines. They touch only `xtask` and the baseline files. On the final commit, fmt, both clippy runs, the source gates, the structure lints, the 121 stress benchmark tests, the Scene and SDK suites and pyright on the SDK pass again.
- **Gates:** fmt, CI's two clippy invocations, `cargo xtask check-all-source-gates` and `scripts/run-structure-lints.sh` pass. pyright on the SDK: 0 errors.
- **CI's three nextest profiles** on bundled lavapipe: `ci` 5204 passed, 5 skipped; `ci-synchronization-validation` 3588 passed, 4 skipped; `ci-the-validation-layer-reports-an-error` 2 passed; `check_hardware_test_skip_lines.py` passes.
- **Rig** (`ci-synchronization-validation`, RTX 3090): 3588 passed, 4 skipped.
- **Runtime tests on the RTX 3090 under synchronization validation, 67 passed, none skipped:** Scene Render's frame program 6, frame program 6, stepped pictures 1, picture read before drawn 1, kernel dispatch batch 8, color grade 1, compute kernel 16, OCIO transform 2, texture ring producer 5, mesh draw 2, graphics kernel 19.
- **Python suites:** Scene 377 passed, 27 skipped; wheel 375 passed, 1 skipped; core nodes 334 passed, 3 skipped; SDK 1081 passed, 1 skipped. Scene's crate: tests, clippy and stubtest pass.

**Skips:** in the validation profile, two are `#[ignore]`d (a benchmark and a printout) and two are the tests that make a validation error on purpose, which run in the third profile. Scene's 27 need `slangc`, which the box lacks (TAT-1146). The rest are outside this change.

## For the reviewer

- **One point of the issue is not built as written.** It asks for the GPU to be drained in each step of a stepped clock. Main lets one frame stay on the GPU across a step and drops none. The stepped pictures still match the recorded hashes exactly, so this keeps main's behavior.
- **Textures written from the CPU are ordered, not drained.** The frame in flight reads the old pixels and the next frame the new ones; a new test holds the GPU back to show it. Writing them without waiting is TAT-1114. In moving cubes they now cost about 0.18 ms a frame.
- **Not counted as waits:** waits inside consumer-rhi, vulkan-video and the helper process itself, and time blocked on a queue lock or on the escalate gate.
- **The baseline moves in this pull request,** though its own note says it moves alone, because this pull request changes what its CPU wait means. The two older baselines still hold the old, narrower measure, and say so now. Moving cubes was taken in a second run, because CI used the GPU during the first.
- **Moving cubes is now limited by the CPU,** about 27 ms a frame. Laying the whole scene out again for one moved object is part of it, which TAT-1128 changes.
- **Dropped ticks at 4K** come from building a frame before knowing whether the GPU has room. That is noted on TAT-1092.

🤖 Generated with [Claude Code](https://claude.com/claude-code)
