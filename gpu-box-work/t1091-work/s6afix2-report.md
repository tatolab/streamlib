# TAT-1091 step 6a follow-up 2: rebased onto origin/main `f2f6bae87` (after 6c, PR 4340)

The earlier report for this follow-up was under `~/tat-1029`, which was deleted, so this file starts with the rebase.

## Commit
- `c764800ac` on `tat-1091-step6a-fix2`, in `~/worktrees/streamlib/t1091s6afix2`.
- It is one commit on origin/main `f2f6bae87`, rebased from `223fc4fb1`.
- The gates below ran on `87cfd3f73`. The final hash only adds a commit-body paragraph on how the guard composes with 6c's `ResourceNotHeld` memory policy; the tree is identical, so the results hold for it.
- Not pushed.

## Size against main
- **Production: +368/−94.**
  - The −94 includes 6c's three `#[cfg(test)]` escalate failure-hook methods. They moved out of `handle_lifecycle/mod.rs` into the new test-only `handle_lifecycle/failures_a_test_injects.rs`, so `mod.rs` stays under 1000 lines; they are counted with the tests below.
- **Tests: +1011/−97.**
- **The merge resolution itself is small,** well under the original change:
  - two conflicted files;
  - five hunks in `resources_of_a_list.rs`;
  - one in `handle_lifecycle/mod.rs`;
  - the hook move.

## Semantic merge decisions
1. **One settlement owns what a tick that doesn't complete leaves.** That is the `TickInFlight` guard and its single commit point at the submit.
   - 6c's `TextureNotHeld` comes out of resolution and becomes the `ResourceNotHeld` refusal, returned as an `Err` from `run_one_tick` while the guard is armed. So it goes through the guard's `Drop`, like every `WhatRefusedATick` variant:
     - `Pass`;
     - `PassReadingAnImportNamingNoFrame`;
     - `ResourceNotHeld`;
     - and `None` from any `?`.
   - Every exit before the submit puts back what the tick replaced, and has the program follow its extent back.
2. **6c's memory policy on a resize the GPU can't hold is kept, and composes with the guard instead of duplicating it.**
   - 6c's `held_or_let_go` still lets go of the names this resolution allocated (`allocated_under`) when the name it failed on was held at another shape, so nothing is held at a size the list can't draw at.
   - It runs before the guard settles. The guard's put-back restores a name only if the name still holds what this tick put there (the generation check). So for those names it lets go of the old textures as well, instead of restoring them.
   - The result is 6c's: the names hold nothing. Restoring them would keep the old textures' memory held while the GPU had just refused the resize.
   - Everywhere else (a refused pass, an unnamed import, a selector, a lowering or submit failure, `EveryOutputSlotHeld`), the guard puts back the last accepted textures.
   - The resolution docs say how the two compose.
   - The guard does not release textures itself. It only puts back what this tick replaced, or lets it go.
3. **A name 6c's rule keeps is kept by the guard too.** When a name held for the first time can't be held, the names the resolution allocated before it stay held, as in 6c: they have no replaced entry, and the guard leaves them alone.
4. **The cap give-way is unchanged and works with 6c's limits.**
   - It reserves through `reserve_one_more_of_shape`, which now checks 6c's `shape.limit()`, and retries after a kept texture of the same shape gives way.
   - 6c's separate `TextureAFrameProgramCopiesInto` limit applies only to helper `acquire` one-offs (`acquisition/mod.rs:180`), never to the transients and histories a tick replaces. The give-way never meets it, and it is counted apart as 6c intended.
5. **6c's `SubmissionSplit` is a wheel-side timing record.** The engine still submits once per tick, so the guard's commit point stays right after `drop(geometry_buffers)`.
6. **The registry's test failure hooks moved to `handle_lifecycle/failures_a_test_injects.rs`:** 6c's counted escalate failure (`fail_the_escalate_holding_textures_…(which)`) and this follow-up's `fail_the_next_tick_once_submitted`. The fields stay in the registry; `mod.rs` went from 1011 lines to 946.
7. **6c's release helpers are used as they are:** `release_each_handle_let_go_of` and `let_go_of_what_the_pass_lists_hold_under` in `handle_lifecycle/textures_the_pass_lists_let_go_of.rs`. The guard's own release loop does the same per-handle release.

## 6c tests and their meaning under this change
- **`a_retained_program_s_texture_not_held_tests::a_tick_refused_for_a_texture_not_held_lets_go_of_what_it_allocated`:** unchanged, and its assertions mean what they did.
  - On the resize refused at the second transient, the first is let go of. 6c's policy, as above: the guard then also lets go of its old texture.
  - The refused name holds what its failed escalate held. The guard now puts back its old texture, so it is held, at the last accepted size.
  - The next tick at the new extent holds both and runs.
  - On the re-declared program's first tick, the first-time names stay held.
- **Red check on how the two compose:** dropping the generation check from put-back makes this 6c test fail at `the first transient, reallocated before the refusal, is let go of`. The guard and 6c's memory policy agree only through that check, and this test pins it.
- **No 6c test needed updating.**
  - None asserts the old immediate release of a replaced texture at resolution: 6c's tests exercise refusals, and their assertions hold under the guard's put-back.
  - This follow-up's own tests that asserted the old behavior were already rewritten in this commit: the holder's shape-change test and the failed-escalate test.

## Tests on `87cfd3f73` (rig, sync validation with abort on error, `TMPDIR` unset)
56 passed, filtered to this follow-up's tests and 6c's resolution and refusal tests:
- `a_refused_tick_keeps_its_histories_tests` (5): unnamed import, `EveryOutputSlotHeld`, failing once submitted, one-shot during a retained tick;
- the holder's `held_for_the_pass_lists_tests` (13), with the cap give-way;
- `textures_the_engine_holds_for_a_list_tests`;
- 6c's `a_retained_program_s_texture_not_held_tests` (3);
- unnamed-import, across-frames, delta-refused, imported-storage-buffer, imported-frame and frame-past-the-budget tests.

## Gate output on `87cfd3f73` (same tree as `c764800ac`, pasted)
Lint gates. The `gates=` and `structure=` lines print empty because my wrapper read `PIPESTATUS` under zsh, which doesn't set it; the PASS lines above them are the result.
```
commit=87cfd3f73
fmt=0
clippy1=0
clippy2=0
----- check-all-source-gates -----
 INFO PASS  check-boundaries
 INFO PASS  check-vendored-trees
 INFO PASS  check-module-host-table-surface
 INFO PASS  generate-module-host-table-c-header --check
 INFO PASS  check-workspace-version-pins
 INFO PASS  check-no-tatolab-namespace-package-init
 INFO PASS  check-graph-document-node-types
 INFO PASS  check-american-spelling
 INFO all 8 source-walking gates passed
gates=
----- run-structure-lints -----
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
structure=
```
GPU filter, build-runtime and `test_frame_program.py`:
- Every GPU step waited until no other `cargo-nextest` or `stress-benchmar` was running.
- `TMPDIR` was unset for every test, as you asked, so tests used the default `/tmp`.
- Logs are in `~/worktrees/t1091-work/s6afix2-logs`.
```
commit=87cfd3f73
----- GPU filter, rig -----
rig=0
     Summary [ 179.607s] 994 tests run: 994 passed, 6426 skipped
----- GPU filter, lavapipe -----
lvp=0
     Summary [ 100.738s] 994 tests run: 994 passed, 6426 skipped
build=0
----- test_frame_program.py rig -----
test_frame_program.py::test_a_hundred_frames_send_nothing_on_the_nodes_socket_after_the_first_and_each_draws PASSED [ 16%]
test_frame_program.py::test_a_declaration_the_engine_refuses_raises_in_the_node_naming_why PASSED [ 33%]
test_frame_program.py::test_a_render_area_following_the_extent_draws_after_a_resize_and_after_a_declaration_again PASSED [ 50%]
test_frame_program.py::test_a_frame_an_upstream_node_published_is_imported_and_drawn_each_frame PASSED [ 66%]
test_frame_program.py::test_a_previous_view_reads_its_fallback_until_written_and_again_once_reset PASSED [ 83%]
test_frame_program.py::test_a_frame_draws_what_torch_wrote_on_the_cuda_device_just_before_it PASSED [100%]
============================== 6 passed in 28.73s ==============================
----- test_frame_program.py lavapipe -----
test_frame_program.py::test_a_hundred_frames_send_nothing_on_the_nodes_socket_after_the_first_and_each_draws PASSED [ 16%]
test_frame_program.py::test_a_declaration_the_engine_refuses_raises_in_the_node_naming_why PASSED [ 33%]
test_frame_program.py::test_a_render_area_following_the_extent_draws_after_a_resize_and_after_a_declaration_again PASSED [ 50%]
test_frame_program.py::test_a_frame_an_upstream_node_published_is_imported_and_drawn_each_frame PASSED [ 66%]
test_frame_program.py::test_a_previous_view_reads_its_fallback_until_written_and_again_once_reset PASSED [ 83%]
test_frame_program.py::test_a_frame_draws_what_torch_wrote_on_the_cuda_device_just_before_it PASSED [100%]
============================== 6 passed in 23.85s ==============================
ALL-DONE
```

## Notes
- **Rig wait:** the rig was busy for a long stretch. `main-repro-shutdown`, `pr4341-repro-shutdown`, `t1091s6cfix`, `t1091s6cfix2` and a CI runner each held a `cargo-nextest` in turn, and my runs waited.
- **Denied command:** I tried to stop my own waiting test loop so it would stop also waiting on an unrelated `xtask`. That was denied, and rightly: my command used `pgrep -f`. I let it wait instead.
- **Scratch:** under `~/worktrees/t1091-work/s6afix2-logs`. Kept: the gate logs. Removed: the sdk wheel, the pytest roots and the worktree's runtime-suite `.venv`.

---

# Amend: one owner undoes a tick (`e5de355b7`, replaces `c764800ac`)

## Commit
- `e5de355b7` on `tat-1091-step6a-fix2`, one commit on `f2f6bae87`. Not pushed.
- **origin/main has since merged PR 4342 (`4d1585e21`).** It edits 6c's `a_retained_program_s_texture_not_held_tests.rs`, the file this amend rewrites, but only the whole-tick timing test (`an_answer_carries_the_gpu_time_of_a_whole_tick_beside_each_pass`). The hunks are separate, so the next rebase should merge cleanly. I didn't rebase, since you didn't ask.

## What changed, per your decision
- **`TickInFlight` and `ReplacedByOneTick` are the only owner of undoing a tick.**
  - Deleted from resolution:
    - 6c's `allocated_under`;
    - the `held_at_another_shape` pre-check;
    - the `let_go_of_what_the_pass_lists_hold_under` call.
  - The function no longer lets anything go, so I renamed it back from `held_or_let_go` to its pre-6c name, `held_for_the_pass_lists`. A refused allocation is still answered as `TextureNotHeld`, and resolution leaves undoing to the tick.
- **The record notes every name, with an explicit `BeforeTheTick`:**
  - `Held(entry)`: what the last accepted tick left it, still held and counted;
  - `Nothing`: held for the first time, or after its same-shape kind change released the old texture;
  - `GaveWay`: its kept texture was released at a shape's limit.
- **Put-back:**
  - while the name still holds what the tick put there: `Held` is restored, and `Nothing` or `GaveWay` is removed. Either way the tick's texture is released.
  - where the name changed since: a `Held` entry is released, and the others need nothing.
  - Submitting releases only `Held` entries.
  - First-time names no longer depend on generation inference; they are recorded as `Nothing`.
- **A refused resize** now puts back every name's last accepted textures and releases every replacement, like any other refusal. The extent is followed back, so the old textures are at the size the list draws at, which still meets 6c's concern.
- **`run_one_tick`'s doc now states the outcome for every group:**
  - every texture the tick allocated is let go of;
  - the extent is followed back;
  - a resized name holds its last accepted texture, written views included;
  - a first-time name holds nothing;
  - the two names that held a texture before and hold nothing after, with their textures released during the tick: a same-shape kind change and a kept texture that gave way.
- **The guard** now calls 6c's `release_each_handle_let_go_of` in `submitted()` and `Drop`. `TickInFlight::release_each` is gone.

## 6c test updated
**`a_retained_program_s_texture_not_held_tests`:**
- **`a_tick_refused_for_a_texture_not_held_lets_go_of_what_it_allocated`** is renamed **`a_tick_refused_for_a_texture_not_held_leaves_what_the_last_accepted_tick_held`**.
  - Its doc and module doc now say what the tick leaves. The old "the refused name holds what its failed escalate held" wording is gone.
  - It pins the shape. After the accepted tick, both transients are held at SIDE, a sanity check showing the shape helper matches what the engine holds.
  - After the refused resize, `rolled-back-first` and `rolled-back-second` are each held at SIDE and not at SIDE/2.
  - After the re-declared program's refused first tick, `rolled-back-third` and `rolled-back-fourth` hold nothing.
  - The next tick at SIDE/2 still holds both and runs.
- **Red on `c764800ac`**, with only its four production files checked out under the new test: `rolled-back-first, resized by the refused tick, holds its texture at the last accepted extent and none at the new one`. The sanity check passed first.
- **Correction:** the first red I ran was meaningless. My shape helper lacked `COPY_DST`, which the engine always adds to a declared usage, so `held_at` could never match. The sanity check exposed it. The red above is the corrected one.

## Size against the base `f2f6bae87`
- **Production: +397/−145**, just under the ~+400 you asked to hear about. Net it shrank from +274 to +252: 6c's let-go code is gone, and the `BeforeTheTick` enum and docs were added.
- **Tests: +1057/−123.**

## Gate output on `e5de355b7` (pasted)
- Every GPU step waited until no other `cargo-nextest` or `stress-benchmar` was running.
- `TMPDIR` was unset for every test.
- This run used bash, so the exit codes print.
- "Affected" is this follow-up's tests plus 6c's resolution and refusal tests (`texture_not_held`, `frame_past_the_budget` and the rest), on the rig.
```
commit=e5de355b7
fmt=0
clippy1=0
clippy2=0
----- check-all-source-gates -----
 INFO PASS  check-boundaries
 INFO PASS  check-vendored-trees
 INFO PASS  check-module-host-table-surface
 INFO PASS  generate-module-host-table-c-header --check
 INFO PASS  check-workspace-version-pins
 INFO PASS  check-no-tatolab-namespace-package-init
 INFO PASS  check-graph-document-node-types
 INFO PASS  check-american-spelling
 INFO all 8 source-walking gates passed
gates=0
----- run-structure-lints -----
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
structure=0
----- this follow-up's tests and 6c's resolution and refusal tests, rig -----
affected=0
     Summary [  18.464s] 56 tests run: 56 passed, 3482 skipped
----- GPU filter, rig -----
rig=0
     Summary [ 173.037s] 994 tests run: 994 passed, 6426 skipped
----- GPU filter, lavapipe -----
lvp=0
     Summary [  94.602s] 994 tests run: 994 passed, 6426 skipped
build=0
----- test_frame_program.py rig -----
test_frame_program.py::test_a_hundred_frames_send_nothing_on_the_nodes_socket_after_the_first_and_each_draws PASSED [ 16%]
test_frame_program.py::test_a_declaration_the_engine_refuses_raises_in_the_node_naming_why PASSED [ 33%]
test_frame_program.py::test_a_render_area_following_the_extent_draws_after_a_resize_and_after_a_declaration_again PASSED [ 50%]
test_frame_program.py::test_a_frame_an_upstream_node_published_is_imported_and_drawn_each_frame PASSED [ 66%]
test_frame_program.py::test_a_previous_view_reads_its_fallback_until_written_and_again_once_reset PASSED [ 83%]
test_frame_program.py::test_a_frame_draws_what_torch_wrote_on_the_cuda_device_just_before_it PASSED [100%]
============================== 6 passed in 27.49s ==============================
----- test_frame_program.py lavapipe -----
test_frame_program.py::test_a_hundred_frames_send_nothing_on_the_nodes_socket_after_the_first_and_each_draws PASSED [ 16%]
test_frame_program.py::test_a_declaration_the_engine_refuses_raises_in_the_node_naming_why PASSED [ 33%]
test_frame_program.py::test_a_render_area_following_the_extent_draws_after_a_resize_and_after_a_declaration_again PASSED [ 50%]
test_frame_program.py::test_a_frame_an_upstream_node_published_is_imported_and_drawn_each_frame PASSED [ 66%]
test_frame_program.py::test_a_previous_view_reads_its_fallback_until_written_and_again_once_reset PASSED [ 83%]
test_frame_program.py::test_a_frame_draws_what_torch_wrote_on_the_cuda_device_just_before_it PASSED [100%]
============================== 6 passed in 23.11s ==============================
ALL-DONE
```
- **Cleanup:** I removed the sdk wheel, the pytest roots and the runtime-suite `.venv`. The gate logs stay in `~/worktrees/t1091-work/s6afix2-logs`. During the red run I kept a WIP commit and squashed it into `e5de355b7`; no temporary branch remains.
