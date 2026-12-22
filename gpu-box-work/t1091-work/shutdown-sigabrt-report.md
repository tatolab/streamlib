# SIGABRT in `a_forced_machine_shutdown_abandons_a_held_native_callback_an_unload_is_waiting_on`

## Verdict

The PR did not cause this. The abort is a race already on main (3f94ff989), with or without PR 4341's change.

The test passes, and then the process aborts on its way out. In the failing CI attempt, libtest had already printed
`test ... ok` and `test result: ok. 1 passed` before the SIGABRT. The cause is the node thread the test
abandons. Once the test lets that thread's callback return, the thread can end up holding the **last** reference to
the engine. Dropping it destroys the engine's `GpuContext` (blitter command pool, VMA pools, device, instance) on that
detached thread, while the main thread is already in `exit()` running the shared libraries' destructors. The Khronos
validation layer then calls `abort()` inside `vkDestroyCommandPool`. Without the layer, the same race shows up as a
SIGSEGV.

## What was mirrored from CI

The failing step was "Engine GPU tests under synchronization validation" in
`.github/workflows/examples-on-the-gpu-rig.yml`, job `every-example-plays`. It is not in `ci.yml`. I mirrored that
step exactly:

- `cargo nextest run --locked --profile ci-synchronization-validation -p streamlib-engine --features streamlib-engine/hardware-tests --lib`
- workflow env: `CARGO_PROFILE_DEV_DEBUG=line-tables-only`, `RUST_BACKTRACE=1`, `CARGO_TERM_COLOR`
- job env: `HARDWARE_TEST_SKIP_LINE_PREFIX`, `HARDWARE_TEST_SKIP_LINE_REASONS`
- step env: `STREAMLIB_VULKAN_SYNC_VALIDATION=1`, `STREAMLIB_VULKAN_VALIDATION_ABORT_ON_ERROR=1`
- `CARGO_TARGET_DIR=<worktree>/target`, Slang staged with `scripts/stage_slang_compiler_libraries.sh`, TMPDIR unset

The nextest version on the rig may differ from the pinned 0.9.148. The machine is the CI rig itself (RTX 3090,
NVIDIA 595.112.07, vulkan-validationlayers 1.4.341.0-1).

Scripts, all under `~/worktrees/t1091-work/repro/`: `loop.sh` (single test or filter, N times, waiting for
`pgrep -x cargo-nextest` to be empty before each run), `fullsuite.sh` (the CI step's command verbatim), `sweep.sh`
(the instrumented window sweep).

## Reproduction counts

Uninstrumented, natural conditions:

| commit | run | result |
|---|---|---|
| main 3f94ff989 | test alone, 50x (`loop.sh … main-solo 50`) | 50 pass / 0 fail |
| main | whole `loaded_projects_shutdown_and_wait_tests` module, 10x, default -j | 10/10 pass |
| main | all 681 `core::runtime::` tests, 5x, default -j | 5/5 pass |
| main | the full CI step (3525 tests), 3x | 3/3 pass |
| PR b59372189 | test alone, 50x | 50 pass / 0 fail |
| PR | full CI step (3526 tests), 3x | 3/3 pass |
| PR | module, 10x | 10/10 pass |

Final tallies: no natural failure in any of these 128 runs (100 single, 20 module, 5 runtime-set, 6 full suites).
The full-suite summaries: main 3525/3525 passed three times; PR 3526/3526 passed three times.

The race does not fire naturally here. On CI it needed heavy load: in the failing attempt, device creation took 5.5 s
and the test took 6.02 s, against about 0.8 s locally.

Deterministic reproduction **on main**: temporary instrumentation, now removed, made the abandoned node thread hold
its context N ms longer after `Thread stopped` (end of `run_node_loop`, `thread_runner/mod.rs`). Everything else was
the same, including the validation env, with the test binary run directly as nextest runs it:

| hold | result |
|---|---|
| 0 ms, 30 ms | 5/5 and 5/5 pass (the engine is dropped before the test returns) |
| **60 ms** | **5/5 crash: 3 SIGABRT (rc 134), 2 SIGSEGV (rc 139)** |
| 100 ms, 150 ms, 2000 ms | pass (the process is gone before the drop); one earlier 100 ms run also aborted |
| no validation layer, 5–45 ms | 1 SIGSEGV in 21 (45 ms) |

Each crashing log ends exactly like CI's. The libtest `test ... ok` and `test result: ok` lines come through
`stdio_interceptor` as WARN records, then the process dies with nothing on stderr.

## Cause, with evidence

1. **The abandoned thread keeps the whole engine alive.** The node thread captures
   `runtime_ctx_clone = Arc::clone(runtime_ctx)` (`runtime/streamlib-engine/src/core/compiler/compiler_ops/spawn_node_op/mod.rs:137`)
   and drops it when its closure ends (`:510`). `RuntimeContext.runtime_ops: Arc<dyn RuntimeOperations>`
   (`src/core/context/runtime_context.rs:94`) is the project itself
   (`src/core/runtime/projects_loaded_in_this_runtime/loaded_project/start_and_stop.rs:189`). The project holds
   `Arc<EngineResourcesSharedByEveryProject>` (`…/loaded_project/mod.rs:108`), which owns the one `GpuContext`
   (`src/core/runtime/runtime/engine_resources_shared_by_every_project.rs:49`) and the logging hold (`:127`). The
   comment at `start_and_stop.rs:187` says "the cycle is broken when `stop()` clears the context", but only the
   project's own slot is cleared. The node thread's clone survives. Abandoning the thread
   (`src/core/compiler/node_thread_shutdown.rs:314-339`) only moves the `JoinHandle` into a list. The thread is never
   joined and keeps its references.
2. **The test wakes that thread just before it ends.** `THE_HELD_CALLBACK_MAY_RETURN.store(true, …)`
   (`src/core/runtime/runtime/tests/loaded_projects_shutdown_and_wait_tests.rs:803`) lets the callback return. The
   thread then takes the shutdown, runs `teardown()` and drops its context, while the test thread asserts, drops
   `runner`, returns, and libtest exits. The test's own unload thread (`:788-793`, holding `Arc<Runner>`) is also
   never joined, so it is a second holder that can end up last.
3. **CI shows the engine outlived the test.** In the failing attempt (run 49807224449, attempt 1, job 153454423838),
   `test … ok` and `test result: ok … finished in 6.02s` were logged *through* `stdio_interceptor`. Interception only
   stops when the last `ProcessLoggingPathwayHold` drops (`src/core/logging/init.rs:96-121`), and that hold lives in
   the engine resources. So when `main` returned, some other thread still held the engine. Locally, when the test
   passes, those lines go straight to stdout: the engine was destroyed on the test thread before it returned. The
   rig's `/var/log/apport.log` has the abort at 08:30:54.691 local, about 145 ms after `test result` (13:30:54.546 UTC),
   with signal 6 and core limit 0.
4. **The abort itself**, captured under gdb with the 100 ms hold
   (`~/worktrees/t1091-work/repro/gdb-d100.log`):
   - The abandoned node thread, stack (innermost first): `abort` ← `libVkLayer_khronos_validation.so` ←
     `vulkanalia::Device::destroy_command_pool` ← `VulkanBlitter::drop`
     (`src/vulkan/rhi/textures_and_readback/vulkan_blitter.rs:169`) ← drop of `GpuContext` ← drop of
     `EngineResourcesSharedByEveryProject` ← drop of `LoadedProjectInThisRuntime` ← drop of `RuntimeContext` ←
     `spawn_node_op/mod.rs:510`.
   - The main thread at the same moment: inside `libGLX_nvidia.so.0` → `libnvidia-glcore` → `drmIoctl`, that is, the
     driver's exit-time teardown.
   - The layer's `abort` is called directly from a cold path next to its `std::__throw_system_error(EDEADLK)`. It
     does not go through `std::terminate` or a `VUID` message. The layer's global state is torn down by exit while
     another thread is inside one of its entry points.
5. **Why there is no stderr.** fds 1 and 2 are still redirected into the interceptor pipes, because the hold is still
   alive. Whatever is written at the end is in a pipe that no reader forwards before the process dies. The engine's
   panic hook also sleeps 50 ms before chaining (`src/core/logging/init.rs:415-423`), so a panic at that point would
   lose its message too.

### Ruled out

- **A validation error under ABORT_ON_ERROR.** The messenger's `panic!` (`vulkan_validation_messenger.rs:382`) is not
  on the abort stack, and no `Vulkan validation:` record appears in any log, CI's or mine. The abort is the layer's
  own internal `abort()`.
- **A double drop.** One drop chain, reached once, on the node thread.
- **A panic in a Drop.** No `panicked at` anywhere. The abort stack has no Rust panic frames.
- **PR 4341.** The race and its abort reproduce on main with the PR absent. The PR touches neither the
  abandon/teardown path nor process exit.

## Linear issue draft

**Title:** streamlib: an abandoned node thread that later returns tears the engine's GPU context down on its own thread, racing process exit

**What happens.** After a forced shutdown abandons a native node thread, that thread still holds the project's
`RuntimeContext`, and through it the project, the engine resources and the one `GpuContext`. If its callback later
returns, the thread can drop the last reference and run the whole Vulkan teardown (blitter command pool, VMA pools,
`vkDestroyDevice`, `vkDestroyInstance`) on that thread. Nothing joins it. If the process is exiting at that moment,
the teardown races the shared libraries' exit-time destructors: the Khronos validation layer aborts inside
`vkDestroyCommandPool`, and without the layer the driver segfaults. The interceptor still owns fds 1 and 2, so nothing
reaches stderr. This hit the rig as a SIGABRT after
`loaded_projects_shutdown_and_wait_tests::a_forced_machine_shutdown_abandons_a_held_native_callback_an_unload_is_waiting_on`
had already passed (PR 4341, run 49807224449 attempt 1). It reproduces deterministically on main by holding the node
thread's context about 60 ms past `Thread stopped` (5/5 crashes).

**Root cause.** `DescriptionOfTheAbandonedNodeThreads` promises "The engine stays alive beneath them until this
process exits" (`node_thread_shutdown.rs:97`), but nothing makes that true. The abandoned thread keeps an owning
`Arc<RuntimeContext>` (`spawn_node_op/mod.rs:137`, dropped at `:510`). That context's `runtime_ops` owns the project
(`start_and_stop.rs:189`), which owns the engine resources (`loaded_project/mod.rs:108`). So the engine's last drop,
and the GPU teardown with it, happens whenever that untracked thread finishes, possibly during `exit()`.

**Suggested fix (engine layer).** Make the documented contract hold. When `abandon_a_node_thread` gives up on a
thread, move an owning reference to the engine resources, or at least the `GpuContext`, into a process-lifetime home
that is never dropped (a `static` list; Rust does not run static destructors at exit). An abandoned thread's eventual
return then never runs Vulkan teardown, and the OS reclaims the device at exit. Pair this with
`ProcessLoggingPathwayHold::stop_intercepting_the_standard_streams` (`init.rs:87`) once an engine is kept alive this
way, so output written at exit reaches the real stderr. An alternative is for the node-thread wrapper to `mem::forget`
its context references when it learns it was abandoned, but that needs both drop sites covered (`spawn_node_op` and
`run_node_loop`'s `node_context`).

**Test follow-up.** The test should also stop leaving detached threads that hold the engine. Keep the unload
thread's `JoinHandle` and join it. After `THE_HELD_CALLBACK_MAY_RETURN`, wait until
`holding.node_threads_abandoned_and_still_running()` is empty (it checks `JoinHandle::is_finished`,
`compiler/mod.rs:122-126`) before the runner drops. That makes the engine's last drop happen on the test thread. On
its own this only hides the engine hazard, so it goes with the engine fix, not in place of it.

**Regression check.** Hold an abandoned node thread past the test's end (the delay hook used in diagnosis) and assert
that the process exits 0 under `STREAMLIB_VULKAN_SYNC_VALIDATION=1`.
