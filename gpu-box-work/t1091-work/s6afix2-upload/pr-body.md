<!-- claude-projects-attribution: {"github_login":"tato123"} -->
_Requested by **Jonathan** · [project thread](https://claude.ai/code/project/chan_015fwti3Hi7QxFstBM5EuxUC?thread=cmsg_015fwti3Hi7QxFstBM5EuxUCQT1RVQ3BASi4QjTEUgWbf2)_

## What changed

A retained frame program's tick could be refused or dropped after its resources were resolved. When that happened, the program kept the textures the tick had reallocated, even though they were never written. Causes include:
- a pass reading an import the tick names no frame for;
- a geometry check;
- a lowering or submit failure;
- every slot of an export's pool being held;
- a texture the GPU can't hold.

The next accepted tick then read fallbacks where it should have read what the last accepted tick wrote. Apart from the unnamed import, which step 6a made a refusal after resolution, this loss predates 6a.

### One owner undoes a tick

- **`TickInFlight`** (`pass_lists/tick_in_flight.rs`) is armed at the top of `run_one_tick` with the tick's extent. It is marked submitted once, where the submission is queued.
  - **Before that point,** on any way out, its `Drop` does three things: puts back what this tick replaced, lets go of what the tick allocated in its place, and has the program follow its extent back.
  - **After that point,** the tick's new extent and histories stand, even if something later fails.
- **`ReplacedByOneTick`** records every name the tick puts textures under, with an explicit `BeforeTheTick`:
  - `Held(entry)`: still held and counted until the submit;
  - `Nothing`: held for the first time, or after a same-shape kind change released the old texture;
  - `GaveWay`: its kept texture was released at a shape's limit.
- **What a refused tick puts back** depends on whether the name still holds what the tick put there (a generation check):
  - If it does, `Held` is restored, while `Nothing` and `GaveWay` are removed. The tick's texture is released either way.
  - If the name has changed since, a `Held` entry is released and nothing else is.
  - On submit, only `Held` entries are released.
- **Step 6c's own let-go is deleted.** `ResourceNotHeld` now goes through the guard like every other refusal. On a resize the GPU can't hold, every resized name holds its texture at the last accepted size again, and the extent follows back, so nothing is held at a size the list can't draw at. The resolution function is renamed back to `held_for_the_pass_lists`.
- **Shape limits during a resize.** While a tick resizes a name, both the old and new textures count against their shapes' limits (`OneOffAcquisitionShape::limit()`). When a new texture would pass a limit, a texture the tick kept of that shape gives way first. That way the program can always follow a resize.
- **`run_one_tick`'s doc** states what each group of names holds after a refusal.
- **Test-only hooks** (`handle_lifecycle/failures_a_test_injects.rs`, `pass_lists/tick_test_hooks.rs`) keep `handle_lifecycle/mod.rs` under 1000 lines.

**Known limit,** stated in the commit: a name declared as the other kind in the shape it holds is still let go of at once, and is not put back if the tick is refused. Keeping it would count it against the shape it is reallocated in, so a node already at that shape's limit would be refused the change on every retry.

Part of TAT-1091 (step 6a follow-up 2). Production +397/−145; tests and test hooks +1059/−125.

## How it was tested

Each new test was red without its fix:
- **`a_refused_tick_keeps_its_histories_tests` (5):** an unnamed import, `EveryOutputSlotHeld`, a tick failing once submitted, and a one-shot list refused while a retained tick is in flight. Without the guard, the next tick reads fallbacks.
  - The submitted-failure test has no observable red on the parent commit, because there the replacements were already released at submit. It goes red when the tick is settled by its answer instead of at the submit.
- **The holder's `held_for_the_pass_lists_tests` (13)** cover the give-way at a shape's limit and the three `BeforeTheTick` records.
- **6c's test is rewritten.** `a_tick_refused_for_a_texture_not_held_lets_go_of_what_it_allocated` is now `a_tick_refused_for_a_texture_not_held_leaves_what_the_last_accepted_tick_held`. It is red on the previous design, `c764800ac`, with the message "rolled-back-first, resized by the refused tick, holds its texture at the last accepted extent and none at the new one".
  - A sanity assertion first checks that the test's shape helper matches what the engine holds. An earlier red was meaningless because the helper missed `COPY_DST`; this assertion guards against that.
  - It also pins that names held for the first time hold nothing after a refusal.

**Full verification on `8ba4f396e`,** this change on main `4d1585e21`:
- **Gates:** fmt, CI's two clippy invocations, `cargo xtask check-all-source-gates` and `scripts/run-structure-lints.sh` all pass.
- **CI's three nextest profiles,** run with CI's `TEST_BUILD_SELECTION` on bundled lavapipe: `ci` 5120/5120, `ci-synchronization-validation` 3534/3534, `ci-the-validation-layer-reports-an-error` 2/2. `check_hardware_test_skip_lines.py` passes.
- **Rig sweeps** (`ci-synchronization-validation`, RTX 3090): 3534/3534 three times.
- **Runtime tests** on a freshly built runtime under sync validation:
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
- **Python suites:** wheel 375 passed, Core Nodes 334 passed.

**Rebased onto main `760a829db` (#4343)** as `7ad19419e`. The rebase was clean, and `cargo check --tests` of the engine and wheel passes there. The full suite above ran on the parent `4d1585e21`, not on #4343. #4343 removed the 128-pass cap and made a refused declaration report not ready. It shares two files with this PR, `frame_programs_of_one_helper.rs` and the graphics tests' `mod.rs`, and the two merged without conflict. CI runs the full suite on this PR.

Evidence: [test-evidence.txt](https://gh-artifact.tatolab.com/streamlib/tat-1091/step6afix2/test-evidence.txt) · [sweeps-summary.txt](https://gh-artifact.tatolab.com/streamlib/tat-1091/step6afix2/sweeps-summary.txt) · [mbox](https://gh-artifact.tatolab.com/streamlib/tat-1091/step6afix2/tat-1091-step6a-fix2.mbox)

## Notes for the owner

- **Reviews.** Both reviews approve `372d6a130`:
  - The correctness review checked sole ownership, release-exactly-once for each record, the `run_one_tick` doc and the rewritten 6c test, and found nothing.
  - The Rust craftsmanship review gave it A-.
  - Their two doc-wrap nits were fixed in `8ba4f396e` (doc only). An optional unreachable arm in `give_way_in` was left as it is.
- **A behavior change from 6c, made on purpose:** a name held for the first time no longer survives a refused tick of a program declared again. It holds nothing, because the guard is the one owner of undoing a tick.

🤖 Generated with [Claude Code](https://claude.com/claude-code)
