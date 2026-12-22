<!-- claude-projects-attribution: {"github_login":"tato123"} -->
_Requested by **Jonathan** · [project thread](https://claude.ai/code/project/chan_015fwti3Hi7QxFstBM5EuxUC?thread=cmsg_015fwti3Hi7QxFstBM5EuxUCQT1RVQ3BASi4QjTEUgWbf2)_

## What changed

This fixes CodeRabbit's Major on #4340 (comment 4946238789), the 128-pass cap, and CodeRabbit's Minor on #4342, the camera-card video test (`test_scene_render_frame_program.py:207`).

### 1. A retained frame program holds any number of passes (engine)

- **The bug.** `refuse_a_program_past_what_a_delta_holds` refused any retained program of more than 128 passes, copies included. A large Scene Render scene reaches that limit, because each instanced object adds 4 passes, each ready MaterialX material 1, and each card slot 8–10. With no cards, about 26 instanced props or about 100 materials are enough. Scene Render then re-declared every frame, was refused every frame, and published nothing.
- **Nothing else is sized by passes.** The delta's only 128-wide field is `pass_enabled`, which is indexed by enable flag, not by pass, and flags are still capped at 128 in the wheel and on the wire.
  - The arena layout, the resolved program, the GPU time records and the wheel all hold passes in growable lists.
  - `FRAME_PROGRAM_DELTA_PASSES` is renamed `FRAME_PROGRAM_DELTA_ENABLE_BITS`; none of its uses were array lengths.
  - The arena layout's pass index is now converted with `u32::try_from`, refused by name if it doesn't fit, and kept as a `u32`.
- **A shared test helper.** `paint_once` and `a_copy` now live in `retained_frame_program_under_test.rs` instead of being copied between test files.

### 2. A refused frame program declaration reports Scene Render not ready (scene, plus one wheel change)

- **The 129th flag.** The 129th distinct enable flag is now refused as `FrameProgramRefused`, carrying `reason`, instead of a bare `ValueError`. No other wheel error changed type.
- **Not ready instead of raising.** `SceneFrameProgram.run` turns a refused declaration into a named `ProgramDeclarationRefused`, and Scene Render reports itself not ready.
  - It warns once per structure.
  - It retries the same structure after `DECLARATION_RETRIED_AFTER_FRAMES = 60` frames, counted in frames with no clock, so a one-off exchange failure can't leave it not ready for good.
- **Real bugs still raise.** Only a `RuntimeError` carrying the wheel's refusal attributes, `reason` and `refused_resource`, counts as a refusal. That is the same check Scene already uses for `ProgramTextureRefused`. A Scene bug, for example a `ValueError` from its own declaration code, still raises. TAT-1126 tracks making `FrameProgramRefused` an SDK-owned type, so both checks can become catch-by-type.

### 3. A per-frame value within a tuple past the arena is declared as it is (scene)

The budget walked tuples, but the as-is replacement didn't. So a `PerFrame` inside a tuple was budgeted out of the arena yet still laid out in it. One shared walker, `_with_each_per_frame`, now rebuilds dicts, lists and tuples for both. No current Scene Render plan nests a `PerFrame` in a tuple; the test uses a hand-built plan.

### 4. A video playing into a camera card keeps changing the last pictures (test)

`ReportsHowManyPicturesDiffer` also reports `changes_in_the_final_stretch`: how many of the last 20 pictures differ from the picture before each. The test requires at least 3, more than the one change a single landed frame can make.

Part of TAT-1091 (step 6c follow-up 2). Production +169/−91; tests +315/−103.

## How it was tested

Each new test was red without its fix:

| Test | Red without the fix |
|---|---|
| `a_retained_program_of_more_passes_than_enable_bits_runs_and_a_129th_bit_is_refused` (GPU; 200 copy passes over 3 flags, four ticks checking every pixel) | "pass 128 is past the 128 passes a retained program holds; the program declares 200" |
| wheel: the 129th distinct flag is `FrameProgramRefused` | `AssertionError: ValueError(…)` |
| scene: a refused declaration reports not ready and warns once per structure | the refusal escapes the frame |
| scene: a refused structure is retried after 60 frames and recovers | 1 declaration, not 2 |
| scene: a `ValueError` from the declaration still raises | swallowed |
| scene: a value within a tuple past the arena is declared as it is | "the largest value is left out of the arena" |
| runtime: the camera-card video keeps changing the last pictures (against a probe that lands one frame and holds) | `assert 0 >= 3` |

**Full verification, on 1a21ff88a (commits 1–3).** That run's base, 063654d1c, has the identical tree to main 4d1585e21, so it applies unchanged to this branch.
- **Gates:** fmt, CI's two clippy invocations, `cargo xtask check-all-source-gates` and `scripts/run-structure-lints.sh` all pass.
- **CI's three nextest profiles,** run with CI's `TEST_BUILD_SELECTION` on bundled lavapipe: `ci` 5113/5113, `ci-synchronization-validation` 3527/3527, `ci-the-validation-layer-reports-an-error` 2/2, and `check_hardware_test_skip_lines.py` passes.
- **Rig sweep** (`ci-synchronization-validation`, RTX 3090): 3527/3527.
- **Runtime tests** on a freshly built runtime under sync validation:
  - `test_scene_render_frame_program.py` 5/5
  - `test_frame_program.py` 6/6
  - stepped pictures 1/1
  - picture read before drawn 1/1
  - kernel dispatch batch 8/8
  - color grade 1/1
  - compute kernel 16/16
  - OCIO 2/2
  - texture ring producer 5/5
  - mesh draw 2/2
  - graphics kernel 19/19
- **Python suites:** wheel 375 passed (stubtest clean), Core Nodes 334 passed.
- **Scene package:** `cargo test`, `cargo clippy --all-targets`, stubtest, and 385 passed.

**Commit 4 (test-only), on its own.**
- The camera-card video test passed 3/3 on the rig, with `changes_in_the_final_stretch` at 18, 20 and 20.
- The scene package passed 385, and stubtest was clean.

Evidence: [test-evidence.txt](https://gh-artifact.tatolab.com/streamlib/tat-1091/step6cfix2/test-evidence.txt) · [sweeps-summary.txt](https://gh-artifact.tatolab.com/streamlib/tat-1091/step6cfix2/sweeps-summary.txt) · [mbox](https://gh-artifact.tatolab.com/streamlib/tat-1091/step6cfix2/tat-1091-step6c-fix2.mbox)

## Notes for the owner

- **Reviews.** Both reviews approve the final commits. Their findings were applied: the catch narrowed to the refusal, the stand-in's refusal text made real, the rename, the shared test helpers and the checked pass place. The last round's two stale docstrings and one wide import line were also fixed (doc and format only, after the verification run).
- **The bounded retry was my call,** so that a transport failure, which also arrives as `FrameProgramRefused`, can't leave Scene Render not ready forever.
- **Filed separately:**
  - TAT-1122: per-pass GPU times past 64 timed passes are dropped and never counted lost. This PR makes programs past 64 passes easier to reach.
  - TAT-1126: an SDK-owned `FrameProgramRefused`.

🤖 Generated with [Claude Code](https://claude.com/claude-code)
