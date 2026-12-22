<!-- claude-projects-attribution: {"github_login":"tato123"} -->
_Requested by **Jonathan** · [project thread](https://claude.ai/code/project/chan_015fwti3Hi7QxFstBM5EuxUC?thread=cmsg_015fwti3Hi7QxFstBM5EuxUCQT1RVQ3BASi4QjTEUgWbf2)_

## What changed

Since #4337, a pass that reads an imported slot the tick names no frame for has been refused as a generic `RunRefused` that named only the pass. 6a had removed the wheel-side check that used to name the import. That broke `FrameProgramRefused`'s contract, in `_engine.pyi`, to name what was refused. CodeRabbit raised this on #4337.

- **Engine.** The refusal now has its own code, `FrameProgramTickRefusal::ImportedSlotNamesNoFrame = 12`.
  - It carries the pass in `refused_pass` and the import's index in `refused_subject`. Both fields already exist, so the answer's size, offsets and layout version are unchanged.
  - An older wheel reads code 12 as a reason it doesn't know, rather than failing.
  - The failing read is recorded per pass: it is reset at the top of each pass the tick runs, so a later refusal is never misread as this one.
  - The refusal is built through a new `DeltaRefused::naming_the_pass_and_the_subject` constructor.
- **Wheel.** `FrameProgramRefused` names both by their declared names: ``pass "…" reads imported:…, and this frame names no frame for it; a frame imports one with `import_frame` ``. Every other refusal keeps its text.

Part of TAT-1091 (step 6a follow-up). This fixes the CodeRabbit finding on #4337 at `frame_programs_of_one_helper.rs:633-636`, which was raised outside the diff. The other #4337 finding, the history loss in comment 4938852382, is fixed separately in step 6a follow-up 2.

## How it was tested

Each test was red without the fix:

| Test | Red without the fix |
|---|---|
| `a_pass_reading_an_import_the_tick_names_no_frame_for_is_refused_naming_both` (engine, GPU): asserts `(ImportedSlotNamesNoFrame, pass 1, import 0)` | `(RunRefused, 1, NONE)` |
| wheel `frame_program::tests`: asserts the exact Python message | the generic run refusal |
| IPC round trip of refusal codes 0..=12, with 13 unknown | code 12 unknown |

**Results on 70a240d25:**
- **Gates:** fmt, CI's two clippy invocations, `cargo xtask check-all-source-gates` (all 8) and `scripts/run-structure-lints.sh` all pass.
- **CI's three nextest profiles** with CI's `TEST_BUILD_SELECTION` on bundled lavapipe:
  - `ci`: 5093/5093
  - `ci-synchronization-validation`: 3515/3515
  - `ci-the-validation-layer-reports-an-error`: 2/2
  - `check_hardware_test_skip_lines.py` passes
- **Rig sweep** (`ci-synchronization-validation`, RTX 3090): 3515/3515.
- **Runtime tests** on a freshly built runtime under sync validation, 61/61 across:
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

Evidence: [test-evidence.txt](https://gh-artifact.tatolab.com/streamlib/tat-1091/step6afix/test-evidence.txt) · [sweeps-summary.txt](https://gh-artifact.tatolab.com/streamlib/tat-1091/step6afix/sweeps-summary.txt) · [mbox](https://gh-artifact.tatolab.com/streamlib/tat-1091/step6afix/tat-1091-step6a-fix.mbox)

## Notes for the owner

- Both reviews approve. Two optional ideas stay out of this small fix because each reaches into three more files:
  - have the resolution error carry the resource, which would remove the per-pass `Cell`;
  - move the import-index lookup into `run_one_tick`.
- The other #4337 finding, a refused tick losing its last accepted history, turned out to cover every refusal or drop after resolution at a new extent, not only 6a's. It is fixed in its own PR, step 6a follow-up 2, which is still in review.

🤖 Generated with [Claude Code](https://claude.com/claude-code)
