## How it was tested

**Each of these was red without its part of the change:**

| Test | Red without it |
|---|---|
| `test_moving_an_object_writes_no_index_buffer_while_the_order_stays` | two more writes of the index buffer |
| `test_an_index_buffer_whose_write_failed_after_landing_is_written_again` | the buffer keeps the order the failed write left |
| `a_vertex_buffer_refilled_beside_a_tick_in_flight_waits_for_it` | "the next tick carries the refill's wait: 0 ns", with the counting on the bridge left out |
| `a_program_declared_again_beside_a_tick_in_flight_leaves_that_tick_its_textures` | "the textures the new declaration holds are made once the GPU is idle", with the wait after an acquisition left out |
| `a_texture_written_beside_a_tick_in_flight_is_read_as_it_was` | the next tick draws the pixels before, with the copy submitted late |

**Full verification, on f62192569.** This branch is that code rebased onto main, which added only #4358's test and CI files, plus the baseline commit.
- **Gates:** fmt, CI's two clippy invocations, `cargo xtask check-all-source-gates` and `scripts/run-structure-lints.sh` pass. pyright on the SDK: 0 errors.
- **CI's three nextest profiles** on bundled lavapipe: `ci` 5204 passed, 5 skipped; `ci-synchronization-validation` 3588 passed, 4 skipped; `ci-the-validation-layer-reports-an-error` 2 passed; `check_hardware_test_skip_lines.py` passes.
- **Rig** (`ci-synchronization-validation`, RTX 3090): 3588 passed, 4 skipped.
- **Runtime tests on the RTX 3090 under synchronization validation, 67 passed, none skipped:** Scene Render's frame program 6, frame program 6, stepped pictures 1, picture read before drawn 1, kernel dispatch batch 8, color grade 1, compute kernel 16, OCIO transform 2, texture ring producer 5, mesh draw 2, graphics kernel 19.
- **Python suites:** Scene 377 passed, 27 skipped; wheel 375 passed, 1 skipped; core nodes 334 passed, 3 skipped; SDK 1081 passed, 1 skipped. Scene's crate: tests, clippy and stubtest pass.

**Skips:** in the validation profile, two are `#[ignore]`d (a benchmark and a printout) and two are the tests that make a validation error on purpose, which run in the third profile. Scene's 27 need `slangc`, which the box lacks (TAT-1146). The rest are outside this change.
