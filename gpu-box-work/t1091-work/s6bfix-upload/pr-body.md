<!-- claude-projects-attribution: {"github_login":"tato123"} -->
_Requested by **Jonathan** · [project thread](https://claude.ai/code/project/chan_015fwti3Hi7QxFstBM5EuxUC?thread=cmsg_015fwti3Hi7QxFstBM5EuxUCQT1RVQ3BASi4QjTEUgWbf2)_

## What changed

This fixes CodeRabbit's Major finding on #4339 (comment 4940531190). The finding is real.

- **The cause.** A claim shares the frame's backing before its generation is checked, and a node output pool counts that share as a holder. The share came only from the pixel-buffer pool cache and the producer's registered textures (`same_process_backing_of_surface`). A tensor storage buffer lives only in the parent-wide buffer map, so a claim on an imported tensor shared nothing.
- **The effect.** The tensor's pool saw no holder, so its producer could hand the slot out again between a frame program's claim and the tick binding it. The tick was then either refused late, or bound the next generation's contents.
- **The fix.** Where neither of those backings holds the frame, the claim now shares the buffer the parent-wide map holds for the frame's slot.
  - The share is taken before the generation check, as the other backings are, and held with the claim until the tick's submission completes.
  - One accessor, `buffer_of_the_slot_in_the_parent_wide_map`, serves both the claim and the binding lookup, which keeps its own generation check.
  - The device export source is unchanged. It already resolves a tensor from the map with its generation checked.
- **Scene Render's face points.** They are imported as a storage buffer each frame and claimed through this path, so step 6c needs no change of its own.

Part of TAT-1091 (step 6b follow-up). Production +26/−7; test +82/−1.

## How it was tested

`a_claimed_tensor_frame_s_slot_is_not_rehanded_to_its_producer` (GPU) publishes a points tensor in a rotation-depth-1 node output pool. It claims it as a tick does, then acquires the next frame as the producer would.

- **Red** on #4339 as merged, and on this commit with the share removed: `the producer is handed the claimed slot again, at generation 2`.
- **Green** with the fix.

**Results on 08b50e82d** (on main 29d91d0c2; rebased onto main 3f94ff989 as b59372189 — see the note below):
- **Gates:** fmt, CI's two clippy invocations, `cargo xtask check-all-source-gates` and `scripts/run-structure-lints.sh` all pass.
- **CI's three nextest profiles** with CI's `TEST_BUILD_SELECTION` on bundled lavapipe: `ci` 5101/5101, `ci-synchronization-validation` 3520/3520, `ci-the-validation-layer-reports-an-error` 2/2, and `check_hardware_test_skip_lines.py` passes.
- **Rig sweep** (`ci-synchronization-validation`, RTX 3090): 3520/3520.
- **Runtime tests** on a freshly built runtime under sync validation: 61/61: `test_frame_program.py` 6/6, stepped pictures 1/1, picture read before drawn 1/1, kernel dispatch batch 8/8, color grade 1/1, compute kernel 16/16, OCIO 2/2, texture ring producer 5/5, mesh draw 2/2, graphics kernel 19/19.
- **Python suites:** wheel 375 passed (stubtest clean), Core Nodes 334 passed.

Evidence: [test-evidence.txt](https://gh-artifact.tatolab.com/streamlib/tat-1091/step6bfix/test-evidence.txt) · [sweeps-summary.txt](https://gh-artifact.tatolab.com/streamlib/tat-1091/step6bfix/sweeps-summary.txt) · [mbox](https://gh-artifact.tatolab.com/streamlib/tat-1091/step6bfix/tat-1091-step6b-fix.mbox)

## Notes for the owner

- **The rebase onto main.** Main moved after this was verified: #4340 (TAT-1091 step 6c) merged. The rebase onto 3f94ff989 applied cleanly. The only file both touched is the test file `a_retained_program_s_imported_storage_buffer_tests.rs`, where #4340 shared some helpers. No production file overlaps. On the rebased commit, fmt is clean and the 11 tests in that file, plus the claim and registration tests, pass on the rig under sync validation.
- **Scene Render.** Its face points (#4340) are imported as a storage buffer each frame and claimed through this path, so they are covered.

- Two iceoryx2 tests (`two_domains_sharing_a_prefix_never_share_a_channel` and `two_test_process_domains_share_neither_files_nor_shared_memory`) need a TMPDIR of about 28 characters or less for their socket paths. They pass with TMPDIR unset, as CI runs them. They fail with any TMPDIR under ~/worktrees, which is a limit of the box layout, not of this change.

🤖 Generated with [Claude Code](https://claude.com/claude-code)
