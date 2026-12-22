# 6c follow-up: CodeRabbit on PR 4340

Worktree: `~/worktrees/streamlib/t1091s6cfix`, branch `tat-1091-step6c-fix`, on `2b9fec472`.

## Verdicts

### Minors: all 7 are real

**4946238745 (card mask and depth landing): real.**
- `CardImages._landings_for` (`scene_render_card_images.py:228-251`) called `_let_go_of(slot, kind)`, which closes the old landing textures and clears what the slot shows, before acquiring the new size's textures.
- A refused acquire then left the slot holding nothing. That contradicts `land`'s own promise that "the slot keeps the frame before it".
- The same order applied to the video's 8 textures, not only to the mask and depth.
- **Fix:** acquire every new texture first, then let go of the old ones. A refusal closes only the new textures already acquired.

**4946238754 (PerFrame budget charged once per handle): real.**
- The engine lays a value out in the arena once for each pass that takes it. Every `PerFrameValueLaidOut` carries its `pass` (`frame_program_delta_layout.rs:103-110`, `lay_out_the_arena`).
- Python's `_declare_the_largest_as_they_are` counted each `PerFrame` once, however many passes took it.
- In Scene Render, the frame's push-constant `constants` is shared by the depth pass, the shadow passes and each instanced object's copy draws. The budget therefore under-counts it, and the engine's own 16 KiB check can refuse the declaration. That refusal is not a `ProgramTextureRefused`.
- **Fix:** charge each value's aligned size once for each place a pass takes it, and declare as they are the values taking the most.

**4946238776 (refused bloom chain retried every frame after bloom turned off): real.**
- `bloom_held` stays true once bloom has been on (`scene_render.py:866`), so `PictureFinish.BLOOM` is wanted every frame.
- If the chain is refused while bloom is off, each later frame lays the frame out with the chain, has it refused, and lays it out again without. That is two declarations a frame, for a part the user has turned off.
- **Fix:** a refusal of the bloom chain while bloom is off stops holding it.

**4946238801 (stand-in program keeps its exports across a declaration): real.**
- The wheel resets `latest_exported` when a declaration lands (`declaration_sent.rs:355`). `exported()` then has nothing to answer until a frame of the new declaration runs.
- `FrameProgramStandIn.declared` kept `exported_frames`, so a node reading an export back before the next frame would pass in the stand-in and fail at runtime.
- **Fix:** `declared` clears the exports, and `exported` raises for a ring nothing was exported through.

**4946238811 (timing test accepts empty timings): real.**
- `an_answer_carries_the_gpu_time_of_a_whole_tick_beside_each_pass` returned early whenever no pass time was carried. On a queue that writes timestamps, a regression carrying no times at all passed it.
- **Fix:** the test asks the queue through the RHI: `GpuContext::create_command_recorder(..).time_each_recording_on_the_gpu()`. That is the same check the pass lists use (`command_recorder_gpu_timing.rs:45-85`, `pass_lists_in_flight.rs:421`). Empty timings are accepted only where the queue writes no timestamps; otherwise the test requires both the pass times and the whole tick.

**4946238828 (resize test drops the pre-resize count): real.**
- The count of request bytes is cumulative. The test compared only the counts recorded after the first steady picture with each other.
- A request made before the first record after the resize would leave those records all equal to one another, and the test would pass.
- **Fix:** keep the last count recorded before the resize, and require every count after it to equal that baseline. A helper, `counts_past`, has its own unit test, using CodeRabbit's example of 100, then [108, 108, 108].

**4946238836 (video-change check passes on one startup transition): real.**
- `ReportsHowManyPicturesDiffer` counts every non-transparent picture, including the scene drawn before the first video frame lands.
- A card that landed only its first video frame would give 2 distinct pictures and pass `distinct > 1`.
- **Fix:** the probe also reports the distinct pictures in the later half (the last 60 of 120), and the test requires more than one there.

### Major 4946238789 (128-pass cap): confirmed, investigated, not fixed

**The error path is confirmed.**
1. `refuse_a_program_past_what_a_delta_holds` (`frame_program_declared.rs:388-398`) refuses a retained program (`program: Some(_)`, `:320-327`) declaring more than `FRAME_PROGRAM_DELTA_PASSES` = 128 passes. Copies count as passes. The error is `Error::GpuError("pass 128 is past the 128 passes a retained program holds; the program declares N")`.
2. The wheel raises it from the declaration's `__exit__` as `FrameProgramRefused`, with no `refused_resource`.
3. `SceneFrameProgram.run` calls `self._declare(plan, marked)` (`scene_render_frame_program.py:323-325`) before its `try`, so the refusal is never turned into `ProgramTextureRefused`. It leaves `run` as it is.
4. The part loop in `scene_render.py` (~:912-935) catches only `ProgramTextureRefused`, so the refusal leaves `draw_one_frame`. `each_frame` undoes the card landing and raises again.
5. The helper's `process_from_the_scheduling_loop` reports the node as raising, and the node keeps running.
6. `self._structure` keeps the old structure, so every later frame declares again, is refused again, and publishes nothing. That costs one socket round trip a frame and gives no picture.
7. The one-shot path the base used (`program: None`) skips this check, so the base had no cap.

**What reaches 128.** Measured with the stand-ins on the test room, every optional part on (occlusion, reflections, anti-aliasing, bloom, light wrap), no cards, no copies, no MaterialX: 19 passes. That is bloom 7, occlusion 2, reflections 2, light wrap 2, tone maps 2, depth 1, color 1, anti-aliasing 1, copy out 1. From the code, what is added to that:
- **Fixed:** +1 shadow pass while the atlas is stale, +1 card shadows, +1 card view (OCIO) pass, +1 laid-over color pass once any Preview Surface or MaterialX material draws, +1 light-kept copy while reflections are on without anti-aliasing.
- **Per instanced object** (an object with copies, counted per object, not per copy; `InstancedCopies.with_the_copies`, `scene_render_instances.py:175-208`): +4 passes, a copy draw after each of the shadow, depth, color and laid-over color passes.
- **Per ready MaterialX material:** +1 (`scene_render_materialx.py`, one `FramePass("materialx", …)` each).
- **Per Preview Surface draw group:** +1 (`scene_render_preview_surfaces.py`).
- **Per card slot:** +10 landing copies with video, mask and depth wired (8 video + 1 + 1), +8 with video alone. Four slots: +40.

**Thresholds:**
- With no cards: 128 − 23 = 105 left. That is about 26 instanced objects, or about 100 MaterialX materials and Preview Surface groups, or a mix at 4 a prop plus 1 a material.
- With four fully wired cards: 128 − 63 = 65 left. That is 16 instanced props, or about 65 materials.
- The shipped virtual set (11 materials, no instancing, 1 card) is at about 35-45 passes, far below.
- A large studio set, with a few dozen distinct instanced props or many MaterialX looks, does reach it.

**The 128 counts passes, but nothing per pass is bounded by the enable mask.**
- A delta's `pass_enabled` is indexed by an enable flag, not by a pass. The wheel gives each distinct flag name one bit (`declaration_pass_recording.rs::enable_bit_of`), and many passes share a bit. A pass without a flag has none.
- The flag count is already capped at 128 on its own, in the wheel (`enable_bit_of`) and on the wire (`escalate_request/frame_program.rs:233`, a bit below `FrameProgramPassEnableBits::BITS`).
- The only per-pass use of `FRAME_PROGRAM_DELTA_PASSES` is the declaration check above. Nothing in the delta, the arena layout or the resolved program is an array per pass.
- Per-pass GPU times degrade rather than fail: an answer carries 64 entries, a pass past them is counted in `gpu_times_lost`, and pass indices are `u16` below the whole-tick sentinel.
- Scene Render's flags: about 5, plus one per landing texture, so at most about 45.

**Option sizes:**

**(a) Widen the enable mask** (for example to 256 bits).
- Touches: `FrameProgramPassEnableBits` (`[u64; 2]` → `[u64; 4]`), `FRAME_PROGRAM_DELTA_PASSES`, the delta's `#[repr(C)]` layout and offsets (imported at 80, arena at 592, total 16,976), the layout regression tests, and the wheel's delta writer.
- About 6-8 files, 100-200 lines, plus a wire-layout change to every delta.
- It raises the cliff from 128 to 256 passes but keeps it, and it widens something that isn't the constraint.

**(b) Split into two programs.**
- Scene Render declares two `SceneFrameProgram`s and splits the plan at a pass boundary under the cap.
- Each program holds its own transients, histories, exports, selectors and imports. Textures that cross the split must become something both can name: exports, or node-held textures.
- Two ticks a frame: two delta writes, two submissions, and an ordering between them.
- Python only, but large, about 300-500 lines across the plan layer and `scene_render.py`, with real risk around histories and the card imports.

**(c) A refusal that falls back to the pass-list path for that frame.**
- Catch the declaration's refusal and draw that frame through `draw_the_passes`.
- Step 6 removed the pass-list path for the stage camera. It doesn't hold the program's temporal histories, imports (card landings, face points) or exports.
- A fallback frame would need its own landing, history handling and exports, which is a second full frame path again, or it would draw without those parts.
- Large, about 400+ lines, and it rebuilds the parallel path step 6 removed.

**(d) Not asked for, but the smallest: drop the pass-count check.**
- Remove the check in `refuse_a_program_past_what_a_delta_holds` and keep the flag cap that already holds in the wheel and on the wire.
- About 1 engine file plus a GPU test: a program of 200 passes over 3 flags declares and runs, and a 129th flag is still refused by name. That is 30-60 lines.
- Only GPU timing degrades past 64 passes (counted lost).
- Separately, `SceneFrameProgram.run` should turn a declaration refusal into a named not-ready report rather than a raise every frame, whichever option is chosen. That is about 10 lines plus a package test.

**My recommendation for the coordinator's decision:** (d), plus the not-ready handling.

## Hashes
Branch `tat-1091-step6c-fix`, rebased with `git fetch origin main && git rebase --onto origin/main 2b9fec472`. `origin/main` is now `f2f6bae87`: it moved past `3f94ff989`, and its 3 new files don't overlap these commits.
1. `94adf6128` fix(engine): a macOS-only node output pool test names the frame-program flag on the acquire, not the pool (TAT-1091)
2. `764f26891` fix(scene): Scene Render keeps a card's landing until its replacement is held, charges the arena once for each pass taking a value, and lets go of a refused bloom chain turned off (TAT-1091)

Both commits end with "Part of TAT-1091 (step 6c follow-up)." and the Co-Authored-By line.

## Red and green
Every new test passes with its fix. Each red result below comes from the test run without its fix: the source restored from the commit before, or a mutation that was put back afterwards.

**4946238745:** `test_a_mask_of_a_new_size_the_gpu_refuses_leaves_the_slot_showing_the_mask_before_it`
- Red: `AssertionError: the slot keeps the mask before the one refused`. The binding was a different texture: the old one closed and the stand-in bound.

**4946238754:** `test_a_value_shared_by_many_passes_takes_the_arena_once_for_each_and_is_declared_as_it_is`
- Red: `AssertionError: the value shared by twenty passes is declared as it is`. The old budget saw 1 KiB plus 64 bytes and kept the shared value in the arena, though twenty passes take it.

**4946238776:** `test_a_bloom_chain_refused_while_bloom_is_off_is_not_tried_again_each_frame`
- Red: `assert [True, False, True, False] == [False, False]`. Each later frame was laid out twice, with the chain and then without.

**4946238801:** `test_the_stand_in_program_answers_no_frame_exported_by_a_declaration_no_frame_of_has_run`
- Red: `Failed: DID NOT RAISE RuntimeError`. The stale export was answered.

**4946238811:** `an_answer_carries_the_gpu_time_of_a_whole_tick_beside_each_pass`, on the rig
- Green: passes with the fix.
- Mutation: `carry_the_gpu_times_found_complete` carries no GPU times (`ticks_awaiting.clear()`).
- Under it, the new test fails (red, at :286, the assertion that each pass is timed), while the old test passes. That is the false green CodeRabbit described.

**4946238828:** `counts_past` and its unit test, `test_a_request_made_before_the_first_count_after_it_is_counted_past_the_count_before`
- On CodeRabbit's example (100 before, then [108, 108, 108]), the old check `len(set(across_the_resize)) == 1` holds, so it passes. `counts_past(100, [108, 108, 108])` returns all three.
- The runtime resize test passes with the baseline.

**4946238836:** `test_a_video_playing_into_a_camera_card_lands_each_frame_asking_the_engine_nothing`
- Mutation: the suite venv's installed `scene_render_card_images.py` lands only a card's first video frame. It was restored afterwards.
- Red: `assert 1 > 1`, with `reported = {'pictures': 120, 'distinct': 1, 'distinct_in_the_later_half': 1}`.
- In this run, the first counted picture already showed the video, so the old `distinct > 1` would also have failed. CodeRabbit's startup-transition case depends on timing. The later-half window doesn't.

**Runtime tests:** `tests/project-on-runtime/test_scene_render_frame_program.py` passes 5 of 5 (the 4 runtime tests and the `counts_past` unit test), on a fresh `build-runtime`.

**Scene package suite:** 381 pass (377 before, plus 4 new).

## Gates (on the fix tree, before the rebase onto f2f6bae87; rechecked after it)
**`cargo fmt --all --check`:** exit 0. It passes again after the rebase.

**`cargo clippy --locked --keep-going --workspace --lib --bins --no-deps <excludes> -- -D warnings`:** exit 0

**`cargo clippy --locked --keep-going --workspace --tests --examples --benches --no-deps <excludes> -- -A clippy::disallowed_macros -D warnings`:** exit 0

**`cargo xtask check-all-source-gates`:**
```
 INFO PASS  check-boundaries
 INFO PASS  check-vendored-trees
 INFO PASS  check-module-host-table-surface
 INFO PASS  generate-module-host-table-c-header --check
 INFO PASS  check-workspace-version-pins
 INFO PASS  check-no-tatolab-namespace-package-init
 INFO PASS  check-graph-document-node-types
 INFO PASS  check-american-spelling
 INFO all 8 source-walking gates passed
exit 0
```

**`scripts/run-structure-lints.sh`:**
```
PASS  ast-grep sees every tracked source
PASS  ast-grep rules
PASS bounded-apt-install-step-without-timeout  ...........
PASS no-iceoryx2-global-config  .....
PASS no-ash  ..........
PASS no-directory-made-beside-a-listener-bind  ........
PASS no-todo-macro  ........
PASS no-escalate-in-lifecycle  ..............
PASS no-unbounded-cstr-from-ptr  .........
PASS no-engine-bridge-reach-in-packages  ...........
PASS no-inheritable-descriptor  ......................
PASS no-device-api-version-read  ...........
PASS no-iceoryx2-node-outside-the-domain-constructor  ..
PASS no-print-macro  .................
PASS no-unbounded-apt-install-in-ci-shell  ......
PASS no-print-in-python  ..............
PASS no-streamlib-engine-outside-the-engine  ......
PASS no-plain-temporary-directory-beside-a-listener-bind  .............
PASS no-wall-clock-read-in-python  ...............
PASS no-vulkanalia-outside-the-rhi  ........
PASS no-wall-clock-read  ................
PASS no-raw-device-wait-idle  ............
PASS no-iceoryx2-node-outside-the-engine-owned-domain  .......
PASS no-streamlib-top-level-shortcut  ......................
PASS no-unbounded-apt-install-in-ci  .................
PASS no-privileged-vulkan-call-outside-the-rhi  ........
PASS no-table-in-doc-comment  ...............
PASS no-unwrap  .................
PASS no-publish-subscribe-service-outside-the-engine-wrapper  ........
PASS no-example-or-usage-section-in-doc-comment  .................
test result: ok. 28 passed; 0 failed;
PASS  ast-grep rule tests
PASS  scripts/test_check_ast_grep_suppressions.py
PASS  scripts/test_check_ast_grep_required_matches.py
PASS  scripts/ci/test_check_in_tree_projects_node_code.py
PASS  scripts/ci/test_check_hardware_test_skip_lines.py
PASS  ast-grep suppressions
PASS  ast-grep required matches
PASS  file size
PASS  module files
PASS  workspace lint table
exit 0
```

**The scene package's CI step** (`packages/tatolab-scene`, built with `CARGO_TARGET_DIR` set to its own target):
- `cargo test --locked`: exit 0, 187 passed, 0 failed.
- `cargo clippy --locked --all-targets -- -D warnings`: exit 0.
- `python -m mypy.stubtest tatolab.scene._native`: `Success: no issues found in 1 module`.
- pytest: 381 passed. It passes again after the rebase, and `cargo check` of the engine and the wheel with tests is clean.

## Environment notes
- **`CARGO_TARGET_DIR`** is set machine-wide to `~/worktrees/.cargo-target/streamlib`, a target shared by every worktree.
  - `tatolab-h264` and `tatolab-scene` both build a cdylib named `_native`, so in that shared target one overwrites the other.
  - `uv sync --reinstall-package tatolab-scene` installed the H.264 module as `tatolab.scene._native` (`AttributeError: … no attribute 'DrawingTextures'`).
  - I rebuilt the scene package with `CARGO_TARGET_DIR` pointed at the worktree's `target/scene-native`. The same collision will bite anyone syncing the suite venv on this machine.
- **maturin** (`uvx maturin develop`) wrote its temporary wheel under `/tmp` by default (`/tmp/.tmpCxpfrJ/…whl`) and removed it. Next time I'll point its temp directory under `~/worktrees`, or ask first.
- **Scratch:** logs and scripts are in `~/worktrees/t1091-work/s6cfix-scratch`. The venvs are inside the worktree: `packages/tatolab-scene/.venv` and `tests/project-on-runtime/.venv`, with the caches under `target/`.

## After the rebase onto f2f6bae87
- `an_answer_carries_the_gpu_time_of_a_whole_tick_beside_each_pass`, under synchronization validation, each run started with no other `cargo-nextest` running: passes on the RTX 3090 and on lavapipe.
- The branch is not pushed. The tree is clean and nothing of mine is running.
