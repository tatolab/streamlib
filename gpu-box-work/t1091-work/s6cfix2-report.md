# 6c follow-up 2: CodeRabbit 4946238789 (128-pass cap), option (d), amended

Worktree `~/worktrees/streamlib/t1091s6cfix2`, branch `tat-1091-step6c-fix2`. Not pushed.

**The branch is now rebased onto `tat-1091-step6c-fix` (`063654d1c`)**, as you asked, because the tuple fix edits the code that branch renamed. The rebase had one conflict, in `tests/test_scene_render_frame_program.py`: both branches added imports and appended tests. I kept both sides.

## Commits (current)

1. `8d93d856a` fix(engine): a retained frame program holds any number of passes (TAT-1091). Replaces `669f48a7f`.
2. `0314725d7` fix(scene): a refused frame program declaration reports Scene Render not ready (TAT-1091). Replaces `bc3cf75c5`.
3. `1a21ff88a` fix(scene): a per-frame value within a tuple past the arena is declared as it is (TAT-1091). New.

Each ends with "Part of TAT-1091 (step 6c follow-up 2)." and the Co-Authored-By line.

## Sizes

| commit | production (+/-) | tests (+/-) |
|---|---|---|
| engine `8d93d856a` | +66 / -59 (17 of these lines are the rename reflowing the `use` lists) | +189 / -87 (the shared helpers removed duplicate copies) |
| scene `0314725d7` | +78 / -13 | +91 / -1 |
| scene `1a21ff88a` | +25 / -19 | +13 / -0 |

Largest touched files: `scene_render.py` at 983 lines, `scene_render_frame_program.py` at 538. The file-size lint passes.

## Amend: what changed and why

### 1. Scene catches only the runtime's refusal, and a Scene bug still raises. One deviation you need to decide on.

**A package cannot name `FrameProgramRefused` as a type.**
- It is created in the wheel (`create_exception!` in `frame_program/mod.rs:62`) and is reachable only as `tatolab.runtime._engine.FrameProgramRefused`.
- `tatolab.sdk` does not export it; the SDK's protocols mention it only in docstrings.
- No package's production Python imports `tatolab.runtime`. The SDK is its only door (`_runtime_lend.py`: "The one place `tatolab.sdk` reaches the runtime").
- Scene's package tests also run without any runtime at all, against stand-ins.

**What I did instead, without new API.** `SceneFrameProgram.run` now catches `RuntimeError` only. It recognizes a refusal by the two attributes the wheel's refusal builder always sets on a `FrameProgramRefused`, `reason` and `refused_resource` (`frame_program/mod.rs:302-322`), in the new `_reason_of_a_refusal`.
- Anything else re-raises as it is: a `ValueError`, or a `RuntimeError` without those attributes, such as the wheel's internal invariants.
- This is the same test the existing `ProgramTextureRefused` path already applies to frame refusals (`getattr(refusal, "refused_resource")`).
- It is identified by attribute, not by type.

**If you want it by type:** `tatolab.sdk` would need to own a `FrameProgramRefused` class.
- It would be pure Python, with `reason` and `refused_resource`, exported like `DeviceRefused`.
- The wheel would raise that class, importing it the way it already imports `tatolab.sdk.array_frame` (`frame.rs:660`), and drop its own `create_exception!`.
- The `_engine.pyi` entry would go, the wheel's cargo test harness would put `../tatolab-sdk` on `sys.path`, and the stand-in would raise the SDK class.
- That adds a public SDK type and changes which module the exception comes from. It is about +40 to +60 production lines across the SDK and the wheel.
- I stopped short of it because it is a public API decision. Say the word and I will do it as its own commit.

**Wheel refusal that changed type.** Only the 129th distinct enable flag (`declaration_pass_recording.rs::enable_bit_of`). It is now raised through `self.program.get().refused(...)` as `FrameProgramRefused`, with `reason` = "enable flag \"…\" would be this program's 129th; a program names at most 128" and `refused_resource` = `None`. Every other `ValueError` and `RuntimeError` in the wheel is unchanged.

**Nothing else catches the old type.**
- `git grep "at most 128\|names at most"` finds only the wheel's raise and its test.
- Every `except … ValueError` in package and SDK Python is about USD, models, OCIO, units or carried values. None wraps a frame-program declaration.
- `scene_render.py:850`'s `except (ValueError, LookupError, RuntimeError)` wraps `take_up` of a scene state, not the program.

**Test of the wheel change.** `declaration_refusal_tests::an_enable_flag_past_the_last_refuses_its_pass_before_the_list_records_it` now asserts `isinstance(past_the_last, FrameProgramRefused)`, that its `.reason` holds "at most 128", and that `refused_resource is None`.
- **Red** with `declaration_pass_recording.rs` reverted to `669f48a7f`: `AssertionError: ValueError('enable flag "flag-128" would be this program\'s 129th; a program names at most 128')`. Log: `s6cfix2-ev/red-wheel-flag.log`.

### 2. The stand-in's refusal text
The stand-in now refuses with the engine's arena-overflow message, `ARENA_OVERFLOW` in the stand-in module: "the per-frame uniform buffer `values` of pass `lit` (pass 0), 20480 bytes at byte 0, ends at byte 20480, past the 16384 bytes of a delta's arena". Both assertions in the not-ready test use it.

### 3. Rename
`self._refused` is now `self._structure_refused`, a `_StructureRefused` dataclass holding `structure`, `reason` and `frames_since`.

### 4. Bounded retry
- `DECLARATION_RETRIED_AFTER_FRAMES = 60` in `scene_render_frame_program.py` is counted in frames of the refused structure, with no clock.
- A frame of the refused structure adds 1 and raises `ProgramDeclarationRefused(first_for_its_structure=False)` until the count reaches 60. That frame declares again.
- A refusal on that retry is not the first for its structure, so it does not warn again.
- A refusal of a different structure warns.

### 5. Craftsmanship review items
- **`paint_once(helper, target, color, side)`** now lives once, in `retained_frame_program_under_test.rs`.
  - It takes the target as a resource and returns the reply.
  - Both test files use it, and `a_camera_frame_painted` now builds its export resource and calls it, so the third copy is gone.
- **`a_copy(source, destination, enable_bit: Option<u32>)`** also moved there. `a_retained_program_across_frames_tests.rs` and the new test both use it; `a_copy_enabled_by` is gone.
- **`frame_program_delta_layout.rs`:**
  - `let Ok(pass_place) = u32::try_from(pass) else { return Err(..) };`.
  - `PerFrameValueLaidOut.pass` is now a `u32`.
  - The reply takes `value.pass` with no cast and no comment.
  - `values_of_the_arena` indexes with `value.pass as usize`.
- **New test:** `const TARGET`, and the surface list is built once and used for both registration and the program's resources.

### 6. Tuple PerFrame left in the arena (third commit)
**Is it real?**
- On the current tree, no Scene Render plan puts a `PerFrame` in a tuple. Every `PerFrame(...)` in `scene_render*.py` is a dict value: `push_constants` or a uniform-buffer binding.
- But `_per_frame_values_of` and `_walked` both accept tuples. So a hand-built plan, `{"bindings": {"pixelCB": (large,)}}`, takes the large value off the budget while `replaced` leaves it in the arena.
- The mismatch is real for any plan that uses tuples.

**Fix.** One walker, `_with_each_per_frame(value, visit)`, rebuilds dicts, lists and tuples, keeping each container's type. Both the budget count (`_per_frame_values_of`) and the replacement (`as_it_is_where_chosen`) now go through it, so they cannot disagree again.

**Test.** `test_a_value_within_a_tuple_past_the_arena_is_declared_as_it_is`.
- **Red** on `0314725d7`: `AssertionError: the largest value is left out of the arena`; `marked.values` held the large value too. Log: `s6cfix2-ev/red-scene-tuple.log`.

### Scene tests added or changed in this amend
- `test_a_refused_declaration_reports_the_node_not_ready_and_warns_once_for_its_structure`: now uses the arena message.
- `test_a_refused_structure_is_declared_again_after_its_frames_and_draws_once_accepted`:
  - Refused for 1 + 60 frames gives exactly 2 declarations and 1 warning.
  - With refusals off, 59 more frames send nothing and draw nothing.
  - The 60th frame declares, draws once and reports ready.
- `test_a_declaration_raising_for_a_bug_in_the_node_raises`: the stand-in raises `ValueError` from the declaration, and `each_frame` raises it with no not-ready report.
- **Red** for the retry and Scene-bug tests on the pre-amend scene code, with only the constant added: 2 failed.
  - Retry: `declarations_sent` was 1, not 2.
  - Scene bug: the `ValueError` was swallowed into `ProgramDeclarationRefused`.
  - Log: `s6cfix2-ev/red-scene-amend.log`.

## Gate output after the amend (on `1a21ff88a`)

```
code under test: 1a21ff88a
fmt ok
clippy lib exit=0     Finished `dev` profile [unoptimized + debuginfo] target(s) in 33.75s
clippy tests exit=0     Finished `dev` profile [unoptimized + debuginfo] target(s) in 41.24s
source gates exit=0
 INFO all 8 source-walking gates passed
structure lints exit=0
GPU filter lavapipe exit=0 Summary [   9.008s] 153 tests run: 153 passed, 3900 skipped
GPU filter rig exit=0 Summary [  21.447s] 153 tests run: 153 passed, 3900 skipped
build-runtime exit=0
wheel stubtest exit=0 Success: no issues found in 1 module
wheel python suite exit=0 375 passed, 1 skipped in 29.87s
scene pytest exit=0 385 passed in 51.17s
scene stubtest exit=0 Success: no issues found in 1 module
scene cargo test exit=0 187 passed 0 failed
scene clippy exit=0     Finished `dev` profile [unoptimized + debuginfo] target(s) in 9.56s
```

**Structure lints, every line PASS:**
- ast-grep sees every tracked source
- ast-grep rules, each rule passing: bounded-apt-install-step-without-timeout, no-iceoryx2-global-config, no-ash, no-directory-made-beside-a-listener-bind, no-todo-macro, no-escalate-in-lifecycle, no-unbounded-cstr-from-ptr, no-engine-bridge-reach-in-packages, no-inheritable-descriptor, no-device-api-version-read, no-iceoryx2-node-outside-the-domain-constructor, no-print-macro, no-unbounded-apt-install-in-ci-shell, no-print-in-python, no-streamlib-engine-outside-the-engine, no-plain-temporary-directory-beside-a-listener-bind, no-wall-clock-read-in-python, no-vulkanalia-outside-the-rhi, no-wall-clock-read, no-raw-device-wait-idle, no-iceoryx2-node-outside-the-engine-owned-domain, no-streamlib-top-level-shortcut, no-unbounded-apt-install-in-ci, no-privileged-vulkan-call-outside-the-rhi, no-table-in-doc-comment, no-unwrap, no-publish-subscribe-service-outside-the-engine-wrapper, no-example-or-usage-section-in-doc-comment
- ast-grep rule tests
- `scripts/test_check_ast_grep_suppressions.py`, `scripts/test_check_ast_grep_required_matches.py`, `scripts/ci/test_check_in_tree_projects_node_code.py`, `scripts/ci/test_check_hardware_test_skip_lines.py`
- ast-grep suppressions, ast-grep required matches
- file size, module files, workspace lint table

**Notes on these runs:**
- The GPU filter is `-p streamlib-engine -p streamlib-ipc-types -p streamlib-python-wheel --features streamlib-engine/hardware-tests -j 2 -E 'test(/frame_program|retained/)'`. Lavapipe used the bundled ICD.
- Each GPU run waited until `pgrep -x cargo-nextest` was empty. Twice it waited on t1091s6afix2's three sweeps.
- The wheel Python suite is CI's "Wheel stubs and Python suite (GPU-free half)" step, run against this tree's freshly built runtime wheel.
- **Wheel crate cargo tests:** a first run with only `-p streamlib-python-wheel` stopped on an unrelated pyo3 "interpreter is not initialized" panic in `python_function_node_island::…a_copy_of_an_unread_message_a_state_record_keeps_is_the_same_message`. That test needs the features CI's build selection unifies. I reran it under CI's `TEST_BUILD_SELECTION` with `-E 'package(streamlib-python-wheel)'`; result: `Summary [109.015s] 339 tests run: 339 passed, 0 skipped`, including the changed `an_enable_flag_past_the_last_refuses_its_pass_before_the_list_records_it`

## Original report, still accurate apart from what the amend changed above

## Audit: is anything a fixed array per pass?

Nothing per pass is a fixed array. Every per-pass collection is a `Vec`, and every pass index is a `usize` until an answer or reply narrows it.

- **The delta.** `FrameProgramDelta` (`runtime/streamlib-ipc-types/src/frame_program_delta/mod.rs`) holds `pass_enabled: FrameProgramPassEnableBits { words: [u64; 2] }`. That is 128 bits indexed by enable bit, not by pass. Its other arrays are imported slots `[_; 16]` and the arena `[u8; 16384]`. None is per pass.
- **The arena layout** (`frame_program_delta_layout.rs`). Values are a `Vec<PerFrameValueLaidOut>` with `pass: usize`, and `values_of_the_arena` resizes a `Vec` to `passes`. The arena's 16 KiB bounds the bytes of per-frame values, not the number of passes.
  - One narrowing existed: `pass: value.pass as u32` in the reply, justified by the comment "A program holds at most 128 passes". That comment would have become false.
  - `lay_out_the_arena` now refuses, naming the value and its pass, a value whose pass index does not fit a `u32`. It keeps the `u32` in `PerFrameValueLaidOut`, so the reply needs no cast.
- **The resolved program and tick.** `FrameProgramTick::runs` reads `bits.enables(bit)` by enable bit. `values_by_pass`, `passes_run` and `resolved_passes` are all `Vec`s.
- **GPU timing records.** `FrameProgramAnsweredGpuTime.pass` is a `u16`. `carry_the_gpu_times_found_complete` (`frame_programs_of_one_helper.rs:~914`) converts it with `u16::try_from(pass)` and `of_a_pass`, and counts a pass at or past the `u16::MAX` sentinel in `gpu_times_lost`. Nothing breaks.
  - I removed the comment "no program holds that many passes" there, and the ipc-types test assertion `FRAME_PROGRAM_DELTA_PASSES < WHOLE_TICK_PASS` ("no program holds a pass at the sentinel's place"), because neither is true any more.
  - I reworded the sentinel's documentation: an answer names no pass at or past it, and such a pass's time is counted lost.
- **Finding, now filed as TAT-1122 and left out of this PR: past 64 timed passes, per-pass GPU times are dropped, not counted lost.**
  - A recorder writes at most `MOST_GPU_TIMESTAMP_MARKS = 64` marks (`command_recorder_gpu_timing.rs:33`). Past that, the marks write nothing.
  - `PassListGpuTimes::read_off_the_recorder` (`pass_lists_in_flight.rs:357-365`) then gets fewer times than passes. It keeps `gpu_time_of_each_pass` only when the counts match, so it returns `None`.
  - So a tick that runs more than 64 timed passes carries **no** per-pass times at all, only the whole tick's time. Those times are **not** counted in `gpu_times_lost`.
  - This was already true under the old 128 cap. Nothing crashes.
  - I did not change it. Counting them as lost would be a separate, small observability fix if wanted.
- **The wheel.** It holds pass indices as `usize` (`declaration.rs:48,102`, `layout.rs:19`, `declaration_pass_recording.rs:34`). It reads `time.pass` through `usize::from` (`answered.rs:526`). Enable flags are a `Vec<String>`, and a flag's position is its bit. No `[_; 128]` anywhere.
- **The Python side.** In `packages/tatolab-scene`: no `u8` pass index, no `struct` packing of pass indices, and nothing of length 128. The only `128` is `DFG_SIDE` in `scene_render_environment.py:46`, which is unrelated.

## Every use of `FRAME_PROGRAM_DELTA_PASSES`, and what I did

I renamed the constant `FRAME_PROGRAM_DELTA_ENABLE_BITS`: what it counts is enable flags, not passes. Its documentation now reads "The enable bits one program's passes name, at most: one per enable flag, which any number of its passes share."

1. `runtime/streamlib-ipc-types/src/frame_program_delta/mod.rs:38`, the definition: renamed and redocumented.
2. `…/frame_program_delta/mod.rs:623`, the const assert that it equals `FrameProgramPassEnableBits::BITS`: kept and renamed.
3. `…/frame_program_delta/tests.rs:130`, the test that it equals `BITS`: kept and renamed.
4. `…/frame_program_delta/tests.rs:189`, the assertion that it is below the whole-tick sentinel: removed, because passes are no longer bounded by it.
5. `runtime/streamlib-ipc-types/src/lib.rs:85`, `runtime/streamlib-engine/src/iceoryx2/payload.rs:20` and `iceoryx2/mod.rs:123`, re-exports: renamed.
6. `…/pass_lists/frame_program_declared.rs:27,394-398`, the pass-count check in `refuse_a_program_past_what_a_delta_holds`: removed along with its `passes` parameter. The function's documentation now says a program holds any number of passes and that a pass naming an enable bit past them is refused as it is named, by the unchanged check in `named_passes_of` (`ENABLE_BITS_OF_A_FRAME_PROGRAM`).
7. `sdk/streamlib-python-wheel/…/declaration_pass_recording.rs:15,296-300`, the wheel's 129th-flag refusal (`enable_bit_of`): kept and renamed. It still names the flag: "enable flag … would be this program's 129th; a program names at most 128".

Nothing used the constant as an array length, so there was nothing to stop for.

## Scene

The original Scene design is superseded by the amend section above. It caught `RuntimeError` and `ValueError` around `_declare` and cached a refused structure forever.

## Tests

**Engine GPU test (new):** `graphics/tests/a_retained_program_of_more_passes_than_enable_bits_tests.rs::a_retained_program_of_more_passes_than_enable_bits_runs_and_a_129th_bit_is_refused`.
- The program is 200 copy passes over 3 enable bits. Copies are used because one graphics kernel can be drawn at most 8 times per batch.
- Each copy writes a red, green or blue source into one target, chosen by `n % 3`.
- Four ticks with different bit sets each check every pixel of the target: all bits gives green, {0,2} gives red, {2} gives blue, {1} gives green.
- A pass named `past the bits` that names bit 128 is refused with "pass `past the bits` names enable bit 128; a frame program's enable bits are below 128".
- The wheel's existing `an_enable_flag_past_the_last_refuses_its_pass_before_the_list_records_it` still covers the 129th distinct flag being refused by name. It passes in the same filter.

**Engine unit test (changed):** `a_retained_program_past_what_a_delta_holds_is_refused_naming_the_first_past_it`. The 128-passes-declared / 129-refused pair became 200 passes declared.

**Scene test (new):** `test_scene_render_frame_program.py::test_a_refused_declaration_reports_the_node_not_ready_and_warns_once_for_its_structure`.
- Three refused frames give 1 declaration sent, 0 ticks, no writes, 3 not-ready reports naming the reason, and 1 warning.
- A new structure is declared again and warned about once more.
- With refusals off, the next structure declares and draws 1 write, and `report_ready` is called once.

### Red (current tree, before the fix)

- **Engine, on the rig:** FAIL, `retained_frame_program_under_test.rs:126:39`.
  ```
  the program was refused: declare_frame_program failed: GPU operation failed: frame program `many passes` of node `many_passes_node` of project 1: pass 128 is past the 128 passes a retained program holds; the program declares 200
  ```
  Log: `s6cfix2-ev/red-engine-rig.log`.
- **Scene:** 1 failed, with `FrameProgramRefusedStandIn: frame program 'scene render': pass 128 is past what a retained program holds` escaping `each_frame`. Log: `s6cfix2-ev/red-scene.log`.

### Green

- **Frame-program GPU filter.** Command: `cargo nextest run --locked -p streamlib-engine -p streamlib-ipc-types -p streamlib-python-wheel --features streamlib-engine/hardware-tests -j 2 -E 'test(/frame_program|retained/)'`. Before each run I waited until `pgrep -x cargo-nextest` found nothing; one wait was on an actions-runner job.
  - Rig, on `bc3cf75c5`: `Summary [20.496s] 152 tests run: 152 passed, 3900 skipped`.
  - Lavapipe (`VK_DRIVER_FILES=$PWD/target/bundled_vulkan_driver/lvp_icd.x86_64.json`, `LD_LIBRARY_PATH` set to that directory), on `bc3cf75c5`: `Summary [9.141s] 152 tests run: 152 passed, 3900 skipped`.
  - The new test passed on both runs.
- **Scene package**, in `packages/tatolab-scene`, with the same content as `bc3cf75c5` (run just before committing; no scene file changed after):
  - `cargo test --locked`: 187 passed, 0 failed.
  - `cargo clippy --locked --all-targets -- -D warnings`: exit 0.
  - `mypy.stubtest tatolab.scene._native`: "Success: no issues found in 1 module".
  - `pytest tests`: 378 passed.

## Gate output before the amend (on `bc3cf75c5`, pre-rebase)

```
code under test: bc3cf75c5
fmt ok
clippy lib exit=0     Finished `dev` profile [unoptimized + debuginfo] target(s) in 55.11s
clippy tests exit=0     Finished `dev` profile [unoptimized + debuginfo] target(s) in 1m 22s
source gates exit=0
 INFO check-american-spelling: 4076 files scanned, no British spelling
 INFO PASS  check-american-spelling
 INFO all 8 source-walking gates passed
structure lints exit=0
PASS  file size
PASS  module files
PASS  workspace lint table
lavapipe exit=0 Summary [   9.141s] 152 tests run: 152 passed, 3900 skipped
rig exit=0 Summary [  20.496s] 152 tests run: 152 passed, 3900 skipped
```

The clippy commands are CI's two, exactly as given: `--lib --bins … -D warnings`, and `--tests --examples --benches … -A clippy::disallowed_macros -D warnings`. The structure lints passed every check: all ast-grep rules, including `no-vulkanalia-outside-the-rhi`, `no-raw-device-wait-idle`, `no-ash` and `no-print-in-python`, plus the suppression and required-match checks, file size, module files and the workspace lint table. The full output is in `s6cfix2-ev/structure.log`.

All logs and the gate script are under `~/worktrees/t1091-work/s6cfix2-ev/`.

## Housekeeping

- Everything I wrote is under `~/worktrees`.
- Outside it: `maturin develop` built its wheel in its own default temp directory (`/tmp/.tmp…`, removed by maturin), and nextest and cargo used their defaults. The staging scripts used docker as approved.
- **Removed:** the scene package's `.venv`, `.mypy_cache`, `.pytest_cache`, `_native.abi3.so` and `packages/tatolab-scene/target`.
- **Kept, as you set them up:** the worktree's `target/` (it now also holds `target/tatolab-runtime` from build-runtime, which also staged the gitignored `sdk/streamlib-python-wheel/python/tatolab/runtime/_vulkan_driver/`) (which holds `bundled_vulkan_driver` and `slang_compiler`) and the staged `sdk/streamlib-python-wheel/python/tatolab/runtime/_slang_compiler/`. Both are gitignored.
- **Amend:** I recreated the scene `.venv` to run the tests and removed it again afterward, along with `.mypy_cache`, `.pytest_cache`, `_native.abi3.so` and the scene `target/`. The throwaway wheel venv under `s6cfix2-ev` was removed by the gate script.
- The worktree is clean: 3 commits on top of `tat-1091-step6c-fix`. No processes of mine are running. The `.monitor-seen` watcher on t1091-work is not mine.

## Fourth commit: the camera-card video test (CodeRabbit on PR 4342)

**`3013c355e`** fix(tests): a video playing into a camera card keeps changing the last pictures (TAT-1091). It sits on top of `1a21ff88a`. Test-only: +22 / -4 across `tests/project-on-runtime/scene_render_frame_program_probes.py` and `tests/project-on-runtime/test_scene_render_frame_program.py`.

I waited for `VERIFY DONE` in `target/ev/sweeps/summary.txt` before touching the worktree.

**Finding confirmed.** `distinct_in_the_later_half > 1` is 2 when the still scene and a single video frame that landed and held are both in the later half. Computed with the probe's own `changes_among` on a synthetic sequence:

```
one frame landing at picture 60: distinct_in_the_later_half=1, changes_in_the_final_stretch=0
one frame landing at picture 105: distinct_in_the_later_half=2, changes_in_the_final_stretch=1
```

The second line passes the old check while the video plays nothing.

**Fix.** I took your second option.
- `ReportsHowManyPicturesDiffer` also reports `changes_in_the_final_stretch`: how many of the last `PICTURES_OF_THE_FINAL_STRETCH = 20` pictures differ from the picture before each. It is counted by a small `changes_among`.
- The test requires at least `CHANGES_OF_A_VIDEO_STILL_PLAYING = 3`. That is more than the one change a single landing can make.
- The assertion message prints the whole report.

**Red** against a probe that lands one video frame and then holds. `PlaysAVideo` was temporarily edited to return early after its first frame, and reverted before the commit; the edit was never committed.

```
E       AssertionError: the card shows the video's frames as they play, over a still scene, through the last 20 pictures counted: {'pid': 1966206, 'pictures': 120, 'distinct': 1, 'distinct_in_the_later_half': 1, 'changes_in_the_final_stretch': 0}
E       assert 0 >= 3
1 failed, 4 deselected in 9.67s
```

**Green on the rig, 3 runs** of `test_a_video_playing_into_a_camera_card_lands_each_frame_asking_the_engine_nothing`:
- Environment: `STREAMLIB_VULKAN_SYNC_VALIDATION=1 STREAMLIB_VULKAN_VALIDATION_ABORT_ON_ERROR=1`, `UV_FIND_LINKS` set to the verification's `target/ev/sdk-dist`.
- Each run waited for no `cargo-nextest` or `Runner.Worker`.

```
run 1 exit=0 1 passed, 4 deselected in 8.94s   changes_in_the_final_stretch=18
run 2 exit=0 1 passed, 4 deselected in 9.02s   changes_in_the_final_stretch=20
run 3 exit=0 1 passed, 4 deselected in 8.65s   changes_in_the_final_stretch=20
```

Each run reported `distinct` = 3 and `distinct_in_the_later_half` = 3.

**Rebuild.** The probe is a suite comp in `tests/project-on-runtime`, not part of the runtime unit. So I only re-synced the suite venv (`uv sync --frozen --group rig`) and did no build-runtime. The runtime unit from your verification of `1a21ff88a` was used.

**Scene package suite** (scene sources unchanged): pytest 385 passed; stubtest "Success: no issues found in 1 module".

**Cleanup.**
- Removed the suite's `.venv`, my scene venv, the scene `target/`, `.mypy_cache`, `_native.abi3.so`, the `__pycache__` folders, the pytest base directories under `s6cfix2-ev/amend`, and the `.pytest_cache` folders of `packages/tatolab-scene` and `tests/project-on-runtime`.
- Left untouched, as your verification's: `packages/tatolab-core-nodes/.pytest_cache`, `sdk/streamlib-python-wheel/.pytest_cache`, `packages/streamlib-h265/Cargo.lock`, `packages/test-fixtures/rust-function-node-module/Cargo.lock` (all ignored), plus `target/`, `_slang_compiler/` and `_vulkan_driver/`.
- The worktree is clean at `3013c355e`, 4 commits on top of `tat-1091-step6c-fix` (`063654d1c`, which went up as `0c20b8767`). Not pushed.
