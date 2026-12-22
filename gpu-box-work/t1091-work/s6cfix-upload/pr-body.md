<!-- claude-projects-attribution: {"github_login":"tato123"} -->
_Requested by **Jonathan** · [project thread](https://claude.ai/code/project/chan_015fwti3Hi7QxFstBM5EuxUC?thread=cmsg_015fwti3Hi7QxFstBM5EuxUCQT1RVQ3BASi4QjTEUgWbf2)_

## What changed

This fixes eight of CodeRabbit's findings on #4340 (TAT-1091 step 6c). All of them are real. The ninth, the 128-pass cap (4946238789), is fixed separately in step 6c follow-up 2.

### Commit 1: the macOS-only node output pool tests name every field of the acquire they send
- **4946238820 (Major).** A macOS-only test in `node_output_pool_slot_tests.rs` put `copied_into_by_a_frame_program` on `EscalateRequestNodeOutputPool` instead of `EscalateRequestAcquireTexture`, so it does not compile on macOS.
- **Found in review.** Both macOS-only acquire literals in that file (about :74 and :215) also lacked `texture_shape`. TAT-928 added that field, and the struct has no default, so macOS would still have failed with E0063. They now name it.
- **Not compiled.** Linux never compiles these tests, and CI's macOS jobs are off. A cross-check from Linux (`cargo check --tests --target aarch64-apple-darwin -p streamlib-engine`) can't run, because `objc2-exception-helper`'s build script needs Apple's toolchain. So this fix is checked by reading, not by a compiler:
  - Every `EscalateRequestAcquireTexture {` literal in the tree was checked against the struct's ten fields; only these two were missing one.
  - The wheel's macOS texture client and its one caller pass the new flag in the same position as Linux.
  - TAT-1124 tracks getting macOS-gated code compiled again.

### Commit 2: Scene Render keeps a card's landing until its replacement is held, charges the arena once for each pass taking a value, and lets go of a refused bloom chain turned off
- **4946238745: card landing.** A card's new-size landing textures are now acquired before the old ones are let go. A refused size keeps the frame before it, as `land` promises. This applies to the video's 8 textures as well as mask and depth.
- **4946238754: arena budget.**
  - The engine lays a per-frame value out once for each pass that takes it (`PerFrameValueLaidOut.pass`). The budget now charges it the same way.
  - Values are declared as they are in order of how much of the arena they take.
  - The function is renamed `_declare_those_taking_the_most_of_the_arena_as_they_are` to match.
- **4946238776: refused bloom chain.** A bloom chain refused while bloom is off is let go, instead of being retried every frame at two declarations a frame.
- **4946238801: test stand-in exports.** The stand-in program clears its exports when a declaration lands, as the wheel does. `exported()` raises for a ring nothing was exported through.
- **4946238811: timing test.** The timing test asks the queue through the RHI whether it writes timestamps (`time_each_recording_on_the_gpu`), the same check the engine makes. It accepts empty timings only where the queue writes none.
- **4946238828: resize test.** The resize test keeps the last request count before the resize as its baseline, through a `counts_past` helper with its own unit test.
- **4946238836: video test.** The video test requires the card to change in the later half of its pictures, not just once at startup.

Part of TAT-1091 (step 6c follow-up).

## How it was tested

Each new test was red without its fix:
- the slot keeps the mask before the one refused;
- the value shared by twenty passes is declared as it is;
- each later frame is laid out once, without the chain;
- `DID NOT RAISE` for the stand-in's stale export;
- the timing test fails with GPU times turned off;
- `counts_past` on 100, then [108, 108, 108];
- the first-frame-only video landing.

A reviewer also reverted the Python fixes in a scratch copy, and the three production tests went red.

**Results on 063654d1c**, on main f2f6bae87:
- **Gates:** fmt, CI's two clippy invocations, `cargo xtask check-all-source-gates` and `scripts/run-structure-lints.sh` all pass.
- **CI's three nextest profiles,** run with CI's `TEST_BUILD_SELECTION` on bundled lavapipe: `ci` 5112/5112, `ci-synchronization-validation` 3526/3526, `ci-the-validation-layer-reports-an-error` 2/2, and `check_hardware_test_skip_lines.py` passes.
- **Rig sweep** (`ci-synchronization-validation`, RTX 3090): 3526/3526.
- **Runtime tests** on a freshly built runtime under sync validation:
  - `test_scene_render_frame_program.py` 5/5
  - `test_frame_program.py` 6/6
  - picture read before drawn 1/1
  - kernel dispatch batch 8/8
  - color grade 1/1
  - compute kernel 16/16
  - OCIO 2/2
  - texture ring producer 5/5
  - mesh draw 2/2
  - graphics kernel 19/19
  - `test_scene_render_stepped_pictures.py`: 6 of 6 when rerun alone, after one failure under load (below)
- **Python suites:** wheel 375 passed (stubtest clean), Core Nodes 334 passed.
- **Scene package:** `cargo test`, `cargo clippy --all-targets`, stubtest, and 381 passed.

**One failure under load, explained.**
- **What failed:** in the verification run, `test_scene_render_stepped_pictures.py` failed once. Its pictures were fine; its second runtime's teardown abandoned Scene Render's node thread past the shutdown budget, so `tatolabd` exited 1.
- **The load:** the box was heavily loaded at the time, with another branch's build and GPU tests running alongside. The runtime tests in that run took 2–3× their usual time (graphics kernel 222 s against about 80 s), and this test took 70 s against about 16 s.
- **Rerun alone:** the same test, run alone six times on the same build, passed 6/6 in 15–17 s.
- **Not this change:** the commit changes no teardown or shutdown code. The stepped scene has no cards, so the one changed release order (card landing) doesn't run.

Evidence: [test-evidence.txt](https://gh-artifact.tatolab.com/streamlib/tat-1091/step6cfix/test-evidence.txt) · [sweeps-summary.txt](https://gh-artifact.tatolab.com/streamlib/tat-1091/step6cfix/sweeps-summary.txt) · [mbox](https://gh-artifact.tatolab.com/streamlib/tat-1091/step6cfix/tat-1091-step6c-fix.mbox)

## Notes for the owner

- **Reviews.** The correctness and Rust craftsmanship reviews approve. The macOS `texture_shape` gap and the arena-ranking rename came from review.
- **The tuple walker.** A `PerFrame` inside a tuple could be budgeted out of the arena yet still laid out. That is fixed in step 6c follow-up 2, which also fixes the 128-pass cap (4946238789).
- **Filed separately:**
  - TAT-1122: per-pass GPU times past 64 timed passes are dropped and never counted lost.
  - TAT-1124: macOS-gated code has no compiler while the macOS lane is off.

🤖 Generated with [Claude Code](https://claude.com/claude-code)
