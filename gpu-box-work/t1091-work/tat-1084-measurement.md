# TAT-1084 measured: before 29d91d0c2, after f2f6bae87

## Verdict

TAT-1091 delivered points 1, 3 and 4 on the scenes it was built against. It did **not** deliver
point 2: the 50-material scene breaks on main.

Once the Preview Surface kernels are ready, main's re-declaration of the frame program is refused
for overflowing the 16 KiB delta arena. From then on Scene Render raises on every frame and
publishes nothing. So on main, building plus sending cannot be measured at steady state on 50
materials.

I made one temporary change, not the fix: it moves the Python arena budget so the declaration
fits. With it, building plus sending drops from 14.25 ms to 2.72 ms (5.2x). The fix itself is
small; see the end. I built nothing.

## The 50-material scene

`tests/project-on-runtime/stress-projects/virtual-set-50-materials.comp.json` is uncommitted and
byte-identical in both worktrees (114 KB). It is `virtual-set-1080p` with the Scene node's
`overrides` layer adding:

- 50 cubes in a 10x5 grid in view of the camera;
- 50 `UsdPreviewSurface` materials (`/Set/Looks/Many00..49`), one per cube, each with values of
  its own;
- 12 shaders across those materials. They differ in which inputs a texture feeds (diffuse, normal,
  roughness/metallic channel r/g/b). The textures are the set's own `/Set/Looks/Floor/*` readers,
  connected by path, so the layer names no file and both trees resolve them the same way.

Together with the set's own materials, the frame lays out 54 passes, 33 of them `materialx`.

The generator is `~/worktrees/t1091-work/tat-1084-work/write_50_materials_comp.py`.

Two things shaped it:

- **Fewer shaders than materials.** A first version used 50 distinct shaders. The engine builds
  graphics kernels one after another, about 1.3 s each, and the 46th `register_graphics_kernel`
  missed the 60 s escalate timeout. Preview Surfaces then fall back to the color pass for good,
  with the warning "Scene Render draws its Preview Surfaces in its own shading", so that version
  never draws its materials. That limit is real in its own right, worth an issue; I did not
  pursue it.
- **The comp keeps the 1080p comp's asset id.** A fresh id fails at load with "comps comp X ->
  `main` (X) hold one another as fragments in a cycle".

## 1. No JSON per steady frame

Method: `strace -f -yy -s 400` on every helper of the run, with frames cut at each "Scene Render
drew a frame" record. The counted frames are on the after tree, with the arena budget as on main
unless noted.

| scene | steady frames traced | JSON bytes per frame on any socket | round trips per frame |
|---|---|---|---|
| `virtual-set-1080p` (stress benchmark) | 323 of 323 | 0 | 1 (the tick, over iceoryx2) |
| stepped stand-in (`test_the_frames_after_the_first…`) | 23 (frames 18-40 of 40) | 0 | 1 |
| stand-in with video into a camera card (`test_a_video_playing_into_a_camera_card…`) | 111 of 111 | 0 | 1 |
| 50 materials (**what-if budget, see point 2**) | 220 of 220 | 0 | 1 |
| 50 materials on main as-is | none: no frame is published past the refused declaration | – | – |

- **Debug record.** The only JSON a steady frame sends is the one-way
  `{"rpc":"escalate_request","op":"log"}` debug record, "Scene Render drew a frame". It is sent only
  because `record_each_frame=true`, which the benchmark and tests set in order to measure, and the
  helper reads no answer to it. Turning `record_each_frame` off removes it.
- **Stepped warm-up.** Frames 1-17 of the stepped run each send 3
  `{"op":"claim_table_of_gpu_pool"}` (148 JSON bytes) on the surface-share socket. That is the
  export rings growing one slot per frame (`frame_program_round_trips.rs:115-121`). It stops for
  good afterwards, and the bridge counter cannot see it.
- **Bridge counter.** `bytes_of_the_requests_the_engine_read_from_this_helper` is flat on every
  steady frame:
  - 1080p: 1605 frames at 1744527;
  - 50-material what-if: 3248 frames at 4000473.

  All four `test_scene_render_frame_program.py` tests passed under TAT-1083, and they assert this.

## 2. Building plus sending at least halves (TAT-1089 split, medians over the 10 s measured window)

| scene, tree | frames | pass building ms | wire and hand-off ms | building + wire ms | whole frame ms | GPU ms |
|---|---|---|---|---|---|---|
| 50 materials, **before** | 180 | 9.25 | 4.94 | **14.25** (p99 70.2) | 34.98 | 10.91 |
| 50 materials, **after as on main** | refused | – | – | – | – | – |
| 50 materials, after with the what-if budget | 403 | 2.66 | 0.07 | **2.72** (p99 10.1) | 21.53 | 8.55 |
| 1080p, before | 534 | 3.93 | 2.05 | 5.98 | 17.54 | 6.56 |
| 1080p, after (main as-is) | 621 | 1.64 | 0.06 | 1.71 | 11.36 | 5.88 |

Ratios: 50 materials 14.25 → 2.72 ms, 5.2x (with the what-if budget only); 1080p 5.98 → 1.71 ms,
3.5x (main as-is).

Where the remaining after-time goes on 50 materials (median ms):

| part | ms |
|---|---|
| pass building (laying out 54 passes in Python) | 2.66 |
| engine binding resolution | 2.78 |
| recording | 1.01 |

Whole frame is 21.5 ms with 145 gaps over 24 ms, so the node holds about 46 fps there, not 60.
Before held 18 fps.

### Why main fails on 50 materials

- **Python budget.** `SceneFrameProgram` budgets per-frame values at `ARENA_BYTES_FOR_VALUES = 15 * 1024`
  (`packages/tatolab-scene/python/tatolab/scene/scene_render_frame_program.py:26`). It counts each
  `PerFrame` object **once**: `_per_frame_values_of` dedups by identity (`:232-243`), and
  `_declare_the_largest_as_they_are` (`:249-277`) uses that count.
- **Engine layout.** The engine lays out **one arena slot per pass that takes a value**
  (`runtime/streamlib-engine/src/core/compiler/compiler_ops/subprocess_escalate/pass_lists/frame_program_delta_layout.rs:136-165`,
  arena `FRAME_PROGRAM_DELTA_ARENA_BYTES = 16 * 1024`, `runtime/streamlib-ipc-types/src/frame_program_delta/mod.rs:32`).
  So the shared 124-byte push constants of each `materialx` pass count once in Python and once per
  pass in the engine.
- **Measured at declaration** (temporary log):

  | scene | passes | Python's once-each count | engine's per-pass layout | arena |
  |---|---|---|---|---|
  | 50 materials | 54 | 14192 B (passes the 15360 check) | 18656 B | 16384 |
  | 1080p | 28 | 12384 B | 13520 B, 82% of the arena | 16384 |

  The engine refused the 50-material declaration with: "the per-frame push constants of pass
  `materialx` (pass 25), 124 bytes at byte 16272, ends at byte 16396, past the 16384 bytes of a
  delta's arena".
- **What happens next.** The refused re-declaration (epoch 1 → 2, taken when the kernels became
  ready) is retried every frame: 4168 refusals in the run. Scene Render publishes nothing after the
  first ~960 frames.
- **The what-if.** It lowers `ARENA_BYTES_FOR_VALUES` to `10 * 1024`. That bakes one 4368-byte
  MaterialX uniform buffer into the declaration, bringing the engine layout to 14288 B, which
  fits. It is a measurement device only, and it has a cost: a baked uniform buffer follows the eye
  (`scene_render_preview_surfaces.py:191`), so with a moving camera it would change the structure
  and re-declare every frame. The stress camera is still.

## 3. Same pictures

`test_scene_render_stepped_pictures.py` passed in both trees, run with `-W error::UserWarning` so
that skipping the recorded comparison would fail the run:

- before 13.5 s, after 14.6 s, both 1 passed;
- each run's 40 pictures equal `scene_render_stepped_picture_hashes.json` for "NVIDIA GeForce RTX
  3090 on AMD Ryzen 9 5900X 12-Core Processor";
- that entry is identical in both trees: 40 pictures, first `48bda4d5524eb369…`, last
  `9975979830e60ae0…`, sha256 of the list `1291d4fbc621bc3a…`;
- the hash file is unchanged between 29d91d0c2 and f2f6bae87.

So both trees draw the same 40 pictures.

## 4. No steady re-declaration

I logged `frame_program._program.epoch` in each frame record, temporarily (now removed):

| run | epoch 1 | epoch 2 | counter |
|---|---|---|---|
| 1080p | 352 frames | 1605 frames, the whole rest of the run | flat from the epoch-2 declaration on |
| 50-material what-if | 1207 frames | 3248 frames | flat at 4000473 |
| 50 materials, main | 1163 frames, then the epoch-2 declaration is refused | – | – |

- **The one re-declaration.** It happens when the preview-surface and MaterialX kernels built off
  the frame become ready, which puts the `materialx` passes into the plan. It is the material
  case, and it happens once.
- **The trigger in code.** A re-declaration happens only when `structure_of(plan)` differs
  (`scene_render_frame_program.py:283`, `:323`). The structure covers the kernels, the textures
  held and the non-per-frame arguments; the extent is set per frame (`set_extent`).
- **A picture size change does not re-declare.** That beats the issue's wording, and the resize
  test asserts it.

## Plan, if the owner wants TAT-1084 finished (not built)

The fix is small and engine-side, about 0.5-1 day. Make the Python budget match the engine's
layout and stop counting once:

- count every `PerFrame` once per pass that takes it, plus each pass's fixed per-frame values
  (draw counts, viewport/scissor, group counts), in `_declare_the_largest_as_they_are`;
- or have the engine lay one shared value out once for every pass that names it. That is the
  better fix: it also removes 33 copies of the same 124 B push constants, and 1080p already uses
  82% of the arena.

Either way, add a regression test with a plan of more than 16 KiB counted per pass. Also prefer
baking push constants or splitting values over baking the eye-following MaterialX uniform
buffers, so that a moving camera does not re-declare each frame. Then re-run this measurement:
the what-if says building plus wire lands at about 2.7 ms against 14.25 before.

## Commands

The GPU wait before every run, straced ones included, was `pgrep -x cargo-nextest`,
`pgrep -x stress-benchmar` and also `pgrep -x xtask`. A stress benchmark's process is named
`xtask`, so the `stress-benchmark` name never matches it.

```
# before (tat-1084-before, 29d91d0c2) and after (tat-1083, f2f6bae87), CARGO_TARGET_DIR=$PWD/target
bash scripts/stage_slang_compiler_libraries.sh                # before only
cargo xtask build-runtime --release --machine-directories-under-a-test-root
uv build --wheel --out-dir <work>/sdk-dist-<tree> sdk/tatolab-sdk; (cd tests/project-on-runtime && uv sync --frozen)
python3 <work>/write_50_materials_comp.py tests/project-on-runtime/stress-projects   # then copied to before

# timing (TMPDIR unset)
cargo xtask stress-benchmark virtual-set-50-materials --warm-up-seconds 90 --out …   # both trees
cargo xtask stress-benchmark virtual-set-1080p --out …                               # both trees
python3 <work>/split.py <out>/<project>/frames.tsv

# pictures
(cd tests/project-on-runtime && UV_FIND_LINKS=<sdk-dist> .venv/bin/pytest -v test_scene_render_stepped_pictures.py -W error::UserWarning)

# straced
<work>/strace/run_straced_test.sh stepped the_frames_after_the_first
<work>/strace/run_straced_test.sh card video_playing_into_a_camera_card
<work>/strace/stress_straced.sh <after> virtual-set-1080p v1080p 40
<work>/strace/stress_straced.sh <after> virtual-set-50-materials whatif50 110   # with the what-if budget
python3 <work>/strace/per_frame.py <name>.strace 400
```

`<work>` is `~/worktrees/t1091-work/tat-1084-work`. Its `evidence/` holds
each run's `stress-benchmark.json` and `frames.tsv`, the per-frame tallies, the epoch and counter
tallies, and the refusal with the arena log. I deleted the raw traces, logs and run directories.

## State left

- **Temporary instrumentation is removed.** That covers the epoch field, the arena log and the
  what-if budget; `git status` in both worktrees shows only the untracked
  `virtual-set-50-materials.comp.json`.
- **Nothing was committed or pushed.**
- **One run was stopped early.** A failed smoke run's `xtask` and its `tatolabd` were mine and
  stopped with SIGINT. Its leftover `/tmp/stress-benchmark-root-G3Djsu` was removed.

---

# Re-measured on the new main, 4d1585e21 (PR 4342 merged)

The after worktree was moved to 4d1585e21 (`tat-1084-scene-render-retained-program`, no commits
of its own), and its release runtime rebuilt and re-synced. Before is unchanged: 29d91d0c2.

## Verdict on the new main

Points 1, 3 and 4 hold with a still camera, and point 2 now passes at 4.7x. With a moving camera,
point 4 fails and the frame is slower than before.

- **Still camera:** the 50-material scene draws with no refusal. Building plus wire falls
  14.25 → 3.03 ms (4.7x), and the epoch is flat.
- **Moving camera:** the program is declared again on **every frame**, and the frame is about
  2x **slower** than before.
  - **What PR 4342 now does:** it counts each value once per place it is laid out, which is what
    the engine does. The 50-material frame then lays out to 18656 B, over the 15 KiB budget, so
    Scene Render declares the value taking the most of the arena "as it is". That value is a
    4368-byte MaterialX uniform buffer.
  - **Why that breaks with motion:** that buffer follows the eye
    (`scene_render_preview_surfaces.py:191`), so it changes whenever the camera moves.
  - **The cost:** each moving frame sends one `declare_frame_program` request of **782,774 JSON
    bytes**, on top of the tick: 2 round trips per frame, and the epoch rises by one every frame.

## Numbers (rig RTX 3090; stress benchmark, 10 s measured; medians)

| scene | tree | fps (frames/10 s) | building + wire ms | whole frame ms | epoch over the measured run | arena laid out |
|---|---|---|---|---|---|---|
| 50 materials, still | before 29d91d0c2 | 18.0 | 14.25 (9.25 + 4.94) | 34.98 | n/a (pass list) | n/a |
| 50 materials, still | **after 4d1585e21** | 45.3 | **3.03** (2.94 + 0.07): **4.7x** | 21.16 | 1 → 2 once kernels ready, then flat for 3694 frames | 14288 of 16384 B; one 4368 B uniform declared as it is |
| 50 materials, camera sweeping (time samples, one per frame) | before | 28.8 | 13.81 | 33.59 | n/a | n/a |
| 50 materials, camera sweeping | **after** | **13.1** | 3.38 (does not include the re-declaration) | **74.03** | **+1 every frame** (1148 epochs over 1148 frames) | as above |
| virtual set 1080p | before (earlier run today) | 53.4 | 5.98 | 17.54 | n/a | n/a |
| virtual set 1080p | after | 60.9 | 2.07: 2.9x | 13.71 | 1 → 2, then flat for 1614 frames | 13520 of 16384 B (82.5%); nothing declared as it is |

Notes:

- **The building + wire split misses the moving cost.** It does not count the per-frame
  re-declaration, which happens before the frame opens. The whole-frame column carries it.
- **Moving camera, before vs after: 28.8 → 13.1 fps.** The still 50-material case pays nothing,
  because the value declared as it is never changes there.

## Point 1, 50 materials, after (strace over 8 s of steady frames)

- **Still:** 383 frames, each with 0 JSON bytes on any socket and 1 round trip (the tick). The
  only JSON is the one-way debug record that `record_each_frame` turns on.
- **Sweeping camera:** 119 frames, each sending one `declare_frame_program` of 782,774 JSON bytes
  besides the tick. That is 2 round trips per frame.

## Point 3

`test_scene_render_stepped_pictures.py` passes on 4d1585e21, run with `-W error::UserWarning`.
`scene_render_stepped_picture_hashes.json` is unchanged from 29d91d0c2 to 4d1585e21, so the same
40 pictures are drawn on this device.

## The two fix options, sized (not built)

**A. Scene Render counting correctly: done by 4342, and not enough on its own.**

- Every value over the budget, the 124 B push constants as much as the 4368 B MaterialX uniforms,
  holds the view or the eye, so it changes whenever the camera moves.
- Scene Render therefore has nothing it can declare as it is that stays the same over a moving
  frame. The most it can do alone is cut the per-pass places:
  - merge MaterialX draws: 33 `materialx` passes for 12 shaders plus the set's shapes;
  - or move the eye out of each uniform buffer into a shared binding.

  Each of those is about 1-2 days of shader and layout work in `tatolab-scene`, and does not
  scale with material count.

**B. The engine laying a shared value out once: the fix, about 1-1.5 days.**

- **What already exists:** the helper models a value shared by many passes, with one
  `PythonFrameProgramValue` written at each of its places (`frame_program/frame.rs:143-180`,
  `value_places`).
- **What changes:**
  - the declaration names the value each pass's per-frame bytes come from;
  - `lay_out_the_arena` (`frame_program_delta_layout.rs:136-165`) gives one offset per value,
    with each pass's laid-out entry pointing at it;
  - `FRAME_PROGRAM_DELTA_LAYOUT_VERSION` is bumped;
  - the helper writes each value once.
- **Tests:** layout regression tests, and a wire test with 33 passes sharing one value.
- **Effect on this scene:** the 124 B push constants shared by 33 passes drop from 33 slots to 1,
  about 4 KB, so the frame fits with nothing declared as it is (about 14.5 KB under the 15 KiB
  budget) and a moving camera stops re-declaring.
- **Headroom is thin either way.** At about 70 MaterialX draws each with its own uniform it
  overflows again, so a uniform per draw should probably leave the arena for a per-frame buffer
  the frame writes. That is a follow-up.

## Issue draft: MaterialX shaders build one at a time, and a scene with many shaders falls back to plain shading for good

A Scene Render whose scene holds many distinct Preview Surface shaders, about 46 or more,
never draws them through MaterialX:

- **One queue.** Each shader's kernel is requested with `request_graphics_kernel`, and one helper's
  requests all queue on a single kernel-build worker that answers them in order: `br-bld`,
  `subprocess_bridge_reader_and_escalate_workers.rs:100-107`.
- **About 1.3 s each.** Each build takes about 1.3 s on the rig, a RTX 3090.
- **One shared clock.** Every request is sent at once and waits at most
  `ESCALATE_REQUEST_TIMEOUT_SECONDS = 60.0` (`_parent_process_bridge.py:25`) from its own send,
  so the 46th or so times out while still queued.
- **No recovery.** The timeout marks that kind failed for good (`scene_render_preview_surfaces.py:288-292`),
  so "Scene Render draws its Preview Surfaces in its own shading" and every surface stays on the
  color pass's shading, even though the engine finishes the build later ("the parent answered an
  escalate request this helper is no longer waiting on").

Reproduce: the 50-material stress scene generated with 50 distinct shader shapes (from
`write_50_materials_comp.py`, before it was cut to 12 shaders).

Fix direction, pick one or combine:
- build kernels in parallel, or with a budget per helper;
- time out a queued build from when it starts rather than when it was sent;
- treat a late answer as success, not a permanent failure.

## Video: BEFORE vs AFTER, 50 materials, orbiting camera, 1080p live

**URL:** https://gh-artifact.tatolab.com/streamlib/tat-1084/video/tat-1084-before-after-50-materials-orbit.mp4
(15 s, 1920x540 side by side, H.264, 15.1 MB).

| build | average fps | p95 frame ms | node CPU ms per frame (median) | program epoch over the capture |
|---|---|---|---|---|
| BEFORE, main pre-TAT-1091 (29d91d0c2) | 26.5 | 45.5 | 25.0 | n/a (pass list) |
| AFTER, main now (4d1585e21) | **15.9** | **72.8** | **42.2** | +1 on every frame (255 epochs over 256 frames) |

**What it shows:** AFTER is slower than BEFORE with a moving camera, because it re-declares its
frame program on every frame, as described above.

**How it was made:**

- **Scene and runs.** The scene is `virtual-set-50-materials-orbit.comp.json`: the 50-material
  scene with the camera's translate and rotate time-sampled on a ±50° arc around the desk, and
  Scene Render playing one time code per drawn frame. Each run used the build's own runtime unit,
  under its own `/tmp/tl-*` machine root, one at a time, each on a free GPU, wall-clock paced,
  with 100 s of warm-up so every MaterialX kernel was ready.
- **Capture.** `render` went into an `H264Encoder` (20 Mbit/s, 1080p) and a `MoqTrackSend` to a
  fixture `moq-relay` on 127.0.0.1:14443. `tatolab-read-track` read it for 17 s; the after run
  got 364 objects and the before run 462, all decoded.
- **Real-time playback.** Each decoded frame is held for its real presentation interval (from the
  objects' `timestamp_ns`), so each side plays at the rate the build achieved.
- **Burn-in.** It shows the label, the frames that arrived in that second, and the median of
  Scene Render's own records for that second (`whole_frame_ms − gpu_wait_ms`).
- **Composition.** Both sides are aligned at their first captured frame and composed with
  ffmpeg's `h264_vulkan` (8 Mbit/s).
- **Checked by eye.** I looked at frames from each side: the studio set with the 50-cube grid,
  nothing sensitive.

Departures from the spec, stated plainly:

- **The camera moves per drawn frame, not per project-clock second.** Scene Render's time-sample
  playback steps one time code per frame (`scene_render_time_samples.py:32-56`), so the slower
  side also orbits slower and the two sides show different camera positions at the same instant.
- **The cubes do not rotate or move; only the camera does.** In this engine a single prim moves
  only through Scene's `prim_inputs`, which re-lays the whole stage drawing out every frame. That
  is a scene change, so both builds would spend the frame laying it out, and a re-declaration
  would be correct there. The per-frame values that change on every material are the eye's,
  which the orbit already drives through every MaterialX uniform buffer.
- **No second "AFTER only, scale up" clip.** AFTER does not hold 60 fps even at 50 animated
  materials (15.9 fps) because of the per-frame re-declaration, so there is no "most extreme
  count that still runs smoothly". The limit hit is the arena: values declared as they are,
  re-declared every frame. With a still camera the 50-material scene runs at 45 fps.
- **Burn-in through PIL, not ffmpeg.** ffmpeg on this box has no `drawtext` and no `libx264`, and
  installing an ffmpeg with them was denied by the permission system. The burn-in is drawn with
  the system Python's PIL and the clip encoded with the GPU's `h264_vulkan`, run after the
  captures on a free GPU.

## State and process notes for this round

- **Temporary instrumentation is removed.** Each worktree's `git status` shows only the untracked
  comps `virtual-set-50-materials{,-moving,-orbit}.comp.json`, identical in both.
- **Everything I started is stopped and removed.** The relay was mine and is stopped. Both
  `tatolabd` runs exited 0, and their `/tmp/tl-*` roots are removed.
- **A shared Cargo target corrupted one install.** This shell sets
  `CARGO_TARGET_DIR=~/worktrees/.cargo-target/streamlib`, shared across
  worktrees. `tatolab-scene`, `tatolab-moq` and `streamlib-h264` all name their library
  `_native`, so building one of them into that shared target can pick up another's `.so`. My
  first re-sync of the suite venv installed a `tatolab-scene` whose `_native` was MoQ's, and the
  picture test then failed to import. I rebuilt every wheel with a target dir of its own. That
  first sync wrote into the shared target dir, which I did not create and have not cleaned; tell
  other agents if they see a wrong `_native`.
- **Files kept in `~/worktrees/t1091-work/tat-1084-work/video/`:**
  - the MP4;
  - `numbers-{before,after}.json` and `run-{before,after}.txt`;
  - the scripts: `make_project.py`, `run_video.sh`, `relay.sh`, `clip.py`, `build_wheels.sh`.

  I deleted the decoded frames, tracks and run projects.
- **Nothing was committed or pushed.**

---

# Videos re-recorded with the TAT-1084 fix (after = 7e8e354b4)

## Setup

- **AFTER** is `tat-1084-scene-render-retained-program` at 7e8e354b4.
  - The `target/tatolab-runtime` I found there was a **debug** build: `tatolabd` was 932 MB with
    debug info, the size of `target/debug/tatolabd`.
  - I rebuilt it with `cargo xtask build-runtime --release --machine-directories-under-a-test-root`
    and `CARGO_TARGET_DIR=$PWD/target`; it is now 82 MB, the size of `target/release/tatolabd`.
  - Engine and Scene Render code are the same as c900ca8d8.
- **BEFORE** is 29d91d0c2.
  - Its `target/` had been emptied since my last run: no runtime unit, no staged Slang.
  - I re-staged Slang and rebuilt its release unit the same way.
- **Wheels.** Scene, H.264 and MoQ wheels were built per tree, each with a target directory of its
  own.
- **Projects.** They were staged by hand under `~/worktrees/scratch/tat-1084-video/` the way the
  stress benchmark stages them, and opened on each unit's own `tatolabd` under a `/tmp/tl-*` root.
- **GPU discipline.** Every GPU run, the GPU encodes included, ran under
  `flock ~/worktrees/t1091-work/gpu.lock`, and only after `pgrep -x Runner.Worker` came up empty.

## 1. Headline: 50 materials, orbiting camera, 1080p live, BEFORE | AFTER

https://gh-artifact.tatolab.com/streamlib/tat-1084/video/tat-1084-before-after-50-materials-orbit-fixed.mp4
(15 s, 1920x540 side by side, H.264 via `h264_vulkan`, 15.9 MB).

| build | avg fps | p95 frame ms | CPU ms per frame (median) | epoch during capture |
|---|---|---|---|---|
| BEFORE, main pre-TAT-1091 (29d91d0c2) | 27.1 | 44.9 | 24.5 | n/a (pass list) |
| AFTER, TAT-1084 fix (7e8e354b4) | **38.2** | **33.7** | **15.5** | 2, flat for all 658 frames; per-frame value bytes 1104 |

- **The fix works with motion.** The moving camera no longer re-declares: no epoch change and no
  "declared again" warning. AFTER is 1.4x the fps of BEFORE with 37% less CPU per frame.
- **Why AFTER stays under 60 here:** draws. This scene's materials alternate their 12 shaders,
  cube by cube, and a draw only joins materials whose indices fit its shader's slots, so the frame
  carries 33 `materialx` passes. The same 50 materials grouped by shader hold 61.5 fps; see the
  next clip.

## 2. AFTER scaled: 50 → 200 → 500 objects, orbiting camera, 12 shaders, each its own values

https://gh-artifact.tatolab.com/streamlib/tat-1084/video/tat-1084-after-scaled-objects.mp4
(15 s at 1920x1080: 5 s of each count, upscaled from the 960x540 burn-in; 15.8 MB).

| objects | avg fps | p95 frame ms | CPU ms per frame | per-frame value bytes | epoch | limit hit |
|---|---|---|---|---|---|---|
| 50 (grouped by shader) | 61.5 | 17.9 | 8.2 | 1104 | 2, flat (740 frames) | none; at the 16 ms Scene Render interval |
| 200 (grouped) | 51.1 | 23.3 | 11.6 | 1104 | 2, flat (611) | none |
| 500 (grouped) | 32.9 | 38.2 | 19.2 | 1104 | 2, flat (386) | Scene's `prims` output fails every frame (below); the drawing still updates |
| 200, shaders interleaved | 62.5 | 16.8 | 2.8 | 960 | 1, flat | **MaterialX path refused**: "Scene Render draws its Preview Surfaces in its own shading: those reading no texture take more than 8 draws a frame" (`_MOST_DRAWS_OF_A_KERNEL = 8`, `scene_render_preview_surfaces.py:52,147-153`). Every surface falls back to the color pass's shading, which is why the frame is cheap. |
| 500, shaders interleaved | 62.5 | 16.8 | 4.1 | 960 | 1, flat | as above |

The arena is not a limit at any count: per-frame value bytes stay at 1104. The two real limits:

- **The engine draws one kernel at most 8 times per batch.** Only materials with neighbouring
  indices share a draw, so interleaved shaders need more than 8 draws per kernel once there are
  200 or more objects, and MaterialX is refused for good. Grouping each shader's materials into
  one run of indices avoids it; that is what the clip uses.
- **500 objects: the Scene node's `prims` output is too large.** It encodes to 70,578 bytes, past
  the 65,536 a Records message may hold, so that write raises every frame. Scene Render still
  draws the 500.

## 3. Unpaced max fps: project clock stepped 16 ms, no `pace`

Measured over 20 s after warm-up, as frames per real second.

| scene | BEFORE fps | AFTER fps | AFTER whole frame ms | AFTER CPU ms | AFTER building + wire ms (before) | AFTER GPU ms | AFTER epoch / value bytes |
|---|---|---|---|---|---|---|---|
| virtual-set-1080p | 66.0 | **68.9** | 10.1 | 4.1 | 1.24 (4.34) | 5.95 | 2 flat / 1104 |
| virtual-set-4k | 28.5 | **33.0** | 28.6 | 4.0 | 1.25 (4.37) | 24.4 | 2 flat / 1104 |
| virtual-set-instanced | 11.5 | **11.8** | 80.7 | 7.5 | 1.33 (5.17) | 73.0 | 2 flat / 1232 |
| 50-material orbit | 26.9 | **39.3** | 21.5 | 11.5 | 2.65 (13.65) | 9.7 | 2 flat / 1104 |
| 50-material still | 27.0 | **39.4** | 21.3 | 11.2 | 2.45 (13.61) | 9.8 | 2 flat / 1104 |

- **What bounds each scene:**
  - **4K and instanced are GPU-bound:** GPU 24 ms and 73 ms per frame, so the CPU saving barely
    shows.
  - **The 50-material scenes are CPU-bound** and gain 1.46x.
- **What bounds 1080p is the step, not Scene Render.** Scene Render's whole frame is 10.1 ms,
  yet the project steps only every 14.5 ms (68.9 per second). A stepped clock advances only once
  every node finishes the step, so the remaining ~4.4 ms is outside Scene Render.

## State

- **Untracked comps untouched.** Both worktrees show only their three untracked comps.
- **Nothing committed or pushed.**
- **Processes stopped.** The relay and every `tatolabd` I started are stopped, and the
  `/tmp/tl-*` roots are removed.
- **Raw captures deleted:** tracks, decoded and burned frames, run projects and wheels.
- **Kept in `~/worktrees/scratch/tat-1084-video/`:** the two MP4s, the scripts, the generated
  comps, and `numbers/` (per-run numbers, `run.txt` files and `unpaced.tsv`).

### Another session worked in the after worktree during these runs

The after worktree was changed by another session while I measured. It checked out
`tat-1084-fix1` at 16:45:48 (still 7e8e354b4), committed four fixes between 16:50 and 16:53, and
rebased onto origin/main to 03bbe7e84 at 16:53:37.

- **Scene wheel:** built about 16:35-16:40, from 7e8e354b4.
- **Release runtime unit:** compiled about 16:45-16:47.47. Its first commit landed at 16:50, and
  it touches the helper's frame program declaration code (`3505a3754`, a per-frame value keeps
  its first number across passes). If that edit was already on disk during my build, the AFTER
  unit carries part of it. I can't tell from here.
- **Python SDK:** the runs take `tatolab-sdk` editable from that worktree, so runs from 16:53 on
  used 03bbe7e84's SDK. Its only SDK change is one Protocol type annotation, so no runtime effect.
- **For an exact AFTER:** re-run in a worktree of its own at a pinned commit; the scripts in
  `~/worktrees/scratch/tat-1084-video/` take the tree as an argument.
