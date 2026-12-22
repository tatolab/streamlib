<!-- claude-projects-attribution: {"github_login":"tato123"} -->
_Requested by **Jonathan** · [project thread](https://claude.ai/code/project/chan_015fwti3Hi7QxFstBM5EuxUC?thread=cmsg_015fwti3Hi7QxFstBM5EuxUCQT1RVQ3BASi4QjTEUgWbf2)_

## What changed

Scene Render's stage-camera frame now runs on one retained frame program. The program is declared once. Each frame then sends only what changed, through shared memory, and asks the engine nothing over the node's socket. This is the last step of TAT-1091.

Closes TAT-1091.

### Commit 1: a node holds the textures a frame program copies into, under a limit of their own
- **The limit.** A texture acquired with `copied_into_by_a_frame_program=True` is counted apart from the node's other one-offs.
  - A node may hold 32 of one shape: room for four live inputs, each landing its eight newest frames.
  - The 33rd is refused, naming the shape and the limit.
  - Other one-offs keep their limit of 16.
- **Wire and wheel.**
  - The flag rides `acquire_texture` on the wire, omitted when false.
  - It is refused on a node output pool, a mip chain, a cube or a volume.
  - Both GPU contexts take it as a keyword.
- **Known property.** The flag is the node's own declaration. The engine does not check that a frame program actually copies into the texture, so a node may hold up to 32 flagged plus 16 other one-off textures of one shape. Its memory budget bounds that. Acquires happen before the declaration, so a declare-time check would be awkward, and the node is the project's own code.

### Commit 2: Scene Render declares its frame program once and runs each frame from a delta
- **Passes.** Shadows, card shadows, depth and normals, occlusion, reflections, color, MaterialX, anti-aliasing, the bloom chain, light wrap, tone map, cards through the view, the scene-linear tone map, the card landing copies and the copy-outs are one program.
- **Per-frame changes.**
  - Push constants and uniform blocks are per-frame bytes.
  - Instanced counts are per-frame draw counts.
  - Bindings that choose between candidates are selectors.
  - Parts that come and go are enable flags: `shadows` while the atlas is stale, `reflections` once there is a frame before, and `bloom`.
  - Rings are exports: `render`, `scene_linear`, `depth`.
- **Extent.** The frame targets, histories, bloom chain and light-wrap steps follow the program's extent, so a resize declares nothing.
- **Cards.** Each slot imports its video, mask and depth frames per tick, and copies each into one of the textures the node holds for it: 8 per video, 1 each for mask and depth. Each copy sits behind its own flag, and the passes choose the frame with a selector.
  - A playing video declares nothing.
  - A new size, or an element naming another card, does.
  - A frame that publishes nothing undoes its landing.
- **Face points.** Face points are imported as a storage buffer, declared `float32 [478, 3]`.
  - The vertex stage's binding is a selector between the imported points and a "no points" buffer, so points arriving declare nothing, the first ones included.
  - Points of another count declare again.
- **Editor view.** The editor view and its pick stay on a pass list, binding the same landing textures and points.
- **Engine and wheel, in support.**
  - `ResourceNotHeld = 13` names the resource a tick could not hold, and a failed reallocation at a new shape lets go of what it reallocated.
  - The answer gains the engine's handling and decode time, the whole-tick GPU time, and the bytes of requests read from the helper's socket.
  - `FrameProgramRefused` gains `reason` and `refused_resource`.
  - One `SubmissionSplit` serves pass lists and frame programs alike.
  - Engine-held textures are numbered first.

### Departures from the issue, and why
- **Four toggles re-declare.** TAT-1091 says both "a resize, a toggle or a scene change re-declares" and "toggles never re-declare". Turning ambient occlusion, reflections, anti-aliasing or light wrap on or off declares again, so the program lets go of that part's pictures. These existing assertions require it:
  - `test_turned_off_the_occlusion_is_not_drawn_its_targets_are_let_go_and_the_dome_is_left_whole`: `assert occlusion.closed and scanned.closed`
  - `test_turned_off_the_reflections_are_not_drawn_their_pictures_let_go_and_the_dome_left_whole`: `assert traced.closed and smoothed.closed and kept.closed`
  - `test_turning_anti_aliasing_off_lets_go_of_its_pictures_and_on_again_starts_afresh`: `assert all(picture.closed for picture in pictures)`
  - `test_a_strength_of_0_draws_no_light_wrap_and_lets_its_pictures_go`: `assert half.closed`
- **Bloom keeps its chain.** Once bloom has been turned on, the program keeps its chain, and turning bloom on and off declares nothing. Its memory is held by design, and a test locks it.
- **The card light has no selector.** The card pass exists exactly while its view's OCIO kernel is ready. The kernel's identity is part of the plan's structure, so there is no per-frame choice to make (`test_scene_render_card_view.py:88`).
- **Reflections without anti-aliasing re-declare on resize.** The light kept for reflections while the picture is not anti-aliased is one texture the node holds, so a resize declares again while it is in use. Anti-aliasing is on by default.

## How it was tested

**Runtime byte budget,** in `tests/project-on-runtime/test_scene_render_frame_program.py`, on the RTX 3090:
- **Stepped scene:** steady frames send no declaration bytes, and every picture still matches the recorded hashes.
- **Resize** (320→400 while playing): no declaration crosses it, and the steady picture equals one from a Scene Render started at 400.
- **Playing card video:**
  - Red on the old landing: 24,356 request bytes every frame, a declaration each frame.
  - Green: 0 bytes on every frame after the 4th. The one declaration at frame 4 is a kernel built off the frame being taken up.
  - 3 distinct pictures over 120 frames, one per color.
- **Face points arriving each tick:** the request count holds steady, and every one of the last 30 frames drew over 478 imported points.
  - Red with the points refused: `[0, 0, 0, …]`.

**Package tests** (scene package, 377 passing), each red without its fix:
- a card video playing runs from one declaration (red: 16 declarations in 16 frames);
- points arriving run from one declaration (red: 6);
- bloom on, off, on is 1 declaration (red: 3);
- a frame whose targets are refused after its landing undoes the landing;
- the editor view binds the very landing texture the frame shows;
- a part refused again once left out raises (red: laid out up to the test's limit of 10).

**Engine:**
- the per-node limit of 32 (red at 16 or with the flag ignored);
- the flag refused on a pool, mip, cube and volume;
- a selector on a storage-buffer binding choosing an imported tensor or a node tensor across ticks under one declaration;
- `ResourceNotHeld` with rollback;
- `decode_ns` on a refused delta.

**Timing.** Virtual set, 1920×1080, RTX 3090, 25 s each, GPU quiet, both runtime units built by `cargo xtask build-runtime`:

| median ms | before (8a794d81c), 404 frames | after, 1264 frames |
|---|---|---|
| node CPU per frame (whole frame minus wait on GPU) | **39.2** | **11.6** |
| frame period | 61.7 | 19.4 |
| pass building | 7.75 | 1.81 |
| wire and hand-off | 7.63 | 0.14 |
| engine decode | 3.32 | 0.01 |
| binding resolution | 16.50 | 5.56 |

GPU times are not comparable between the two runs. The old path's longer frames left the GPU at P5 (SM 705–750 MHz, memory 810 MHz), and the new path held it at P2/P3 (SM 1500–1560 MHz, memory 5001–9501 MHz). The steady picture hashes the same on both, with anti-aliasing off.

**Results on a2595a277:**
- **Gates:** fmt, CI's two clippy invocations, `cargo xtask check-all-source-gates` and `scripts/run-structure-lints.sh` (file size included) all pass.
- **CI's three nextest profiles** with CI's `TEST_BUILD_SELECTION` on bundled lavapipe: `ci` 5111/5111, `ci-synchronization-validation` 3525/3525, `ci-the-validation-layer-reports-an-error` 2/2, and `check_hardware_test_skip_lines.py` passes. The first `ci` run had 11 failures: 10 audio-capture tests and one load flake. They were traced to the box, not this change. The machine's USB microphone had come back from a re-plug with its audio profile off, so the default capture device delivered nothing. The same 10 failed identically on main 29d91d0c2, this PR changes no audio file, and the thread test passed when run alone. Once the microphone was restored, the capture tests passed alone (24/24) and the full `ci` profile passed (5111/5111). Both runs are in the evidence.
- **Three rig sweeps** (RTX 3090): 3525/3525 each (`ci-synchronization-validation`).
- **Runtime tests** on a freshly built runtime under sync validation: 65/65: `test_scene_render_frame_program.py` 4/4, `test_frame_program.py` 6/6, stepped pictures 1/1, picture read before drawn 1/1, kernel dispatch batch 8/8, color grade 1/1, compute kernel 16/16, OCIO 2/2, texture ring producer 5/5, mesh draw 2/2, graphics kernel 19/19.
- **Python suites:** wheel 375 passed (stubtest clean), Core Nodes 334 passed.
- **Scene package:** `cargo test`, `cargo clippy --all-targets`, stubtest, and 377 passed.

Evidence: [test-evidence.txt](https://gh-artifact.tatolab.com/streamlib/tat-1091/step6c/test-evidence.txt) · [sweeps-summary.txt](https://gh-artifact.tatolab.com/streamlib/tat-1091/step6c/sweeps-summary.txt) · [mbox](https://gh-artifact.tatolab.com/streamlib/tat-1091/step6c/tat-1091-step6c.mbox)

## Notes for the owner

- **Reviews.** Both reviews approve after three rounds.
- **Size.**
  - Commit 1: 23 files, +308/−9.
  - Commit 2: 64 files, +4338/−868.
  - `pass_list.rs` was split into `submission_split.rs` to stay under 1000 lines.
- **Next CPU cost.** Binding resolution, at 5.5 ms per tick, is now the largest remaining CPU cost per frame.
- **Lost history on refused ticks.** Step 6a follow-up 2 (a separate PR) keeps a refused tick's last accepted history. It is independent of this PR.
- **Claims on imported tensors.** The 6b follow-up PR (CodeRabbit 4940531190) makes a claim on an imported tensor hold its slot against the producer's reuse. Scene Render's face points go through that same claim, so they are covered by that engine fix with no change here.

🤖 Generated with [Claude Code](https://claude.com/claude-code)
