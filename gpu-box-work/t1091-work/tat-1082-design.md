# TAT-1082 design: Scene Render prepares its next frame while the GPU draws the last

Read-only research, 2026-12-16. Code read at origin/main 79078b172 and on branch
`tat-1084-scene-render-retained-program` (6cc55b852, ten commits ahead). Linear read: TAT-1082
(no comments), the project P-TAT-22 and milestones 3 and 4, TAT-1077..1081, TAT-1084, TAT-1115 and the
other open issues in the project. The Linear tool would not return TAT-1082's relations (its
`includeRelations` argument was rejected), so blocking relations are unknown here.

Paths are abbreviated as follows:
- `pl/` = `runtime/streamlib-engine/src/core/compiler/compiler_ops/subprocess_escalate/pass_lists/`
- `gc/` = `runtime/streamlib-engine/src/core/context/gpu_context/`
- `scene/` = `packages/tatolab-scene/python/tatolab/scene/`
- `fp/` = `sdk/streamlib-python-wheel/src/python_node_context/frame_program/`

Scene line numbers are from the TAT-1084 branch. Everything else is from main.

## 0. The short answer

Most of TAT-1082 is already built. Milestone 2 and TAT-1091 delivered the pieces:
- a retained program's tick is handed off at its submit;
- exports carry their completion value;
- what a tick reads is held until its submission completes;
- per-pass GPU times arrive one tick late, named by tick;
- the budget allows 2 frames in flight;
- the stepped clock holds each step instead of dropping a frame.

**Scene Render still waits on the GPU every frame because each of its draws binds a storage buffer
that may cross a process: `face_points`.** The engine waits on any batch like that. TAT-1115
("a graphics batch that reads a shared storage buffer returns at its submit") is in milestone 4,
Todo, and it is a real prerequisite. Until it lands, nothing on Scene Render's side can take the
6.2 ms wait away.

After TAT-1115, Scene Render's own change is small. It is mostly tests, measurement, and the owner
decisions in §6.

## 1. Where Scene Render waits today, and why

**The wait is in the tick's answer, on the engine side.**

1. The Python side blocks on the tick's answer:
   - `with self._program.frame()` (`scene/scene_render_frame_program.py:521-522`) exits into
     `__exit__` (`fp/frame.rs:264-283`);
   - that calls `run_a_frame` (`fp/answered.rs:178-300`), which blocks, GIL released, in
     `channel.run_a_tick` until the engine answers.
2. The engine answers in `run_one_tick` (`pl/linux_and_macos.rs:343-650`):
   - it submits (`:553`), marks the tick submitted (`:568`) and flips the histories (`:569-581`);
   - it publishes layouts and each export's completion value (`:582-603`);
   - it holds what the list reads until completion (`:604-607`);
   - it then picks the hand-off (`:611-616`). A list that draws goes to `hand_off_the_pass_list`.
3. `hand_off_the_pass_list` (`gc/pass_lists_in_flight.rs:526-558`) returns at the submit only when
   `submitted_with_every_picture_carrying_its_completion` holds (`:263-279`). Otherwise it calls
   `wait_for_the_pass_list` (`:454-512`), which waits at `:467` on the CPU for the submission.
4. **Scene Render fails that check.** `SurfacesAPassListWrites::of_the_passes` sets
   `writes_a_surface_another_process_reads_with_no_completion_timeline` for any raster pass that
   binds a storage buffer that `may_cross_a_process` (`gc/pass_lists_in_flight.rs:117-124`).
   Every Scene Render draw binds `face_points`:
   - the bindings are at `scene/scene_render.py:812-820`;
   - the value is `FacePoints.binding` (`scene/scene_render_face_points.py:88-91`). It chooses
     either the imported Face landmarks tensor or `_nothing_held`, which comes from
     `gpu.acquire_storage_buffer` (`:105`).
   - Both kinds of buffer are `CrossesToAHelperProcess` allocations
     (`.../acquisition/mod.rs:312-333`).
   - So the wait happens even when no face is wired in.
   - The engine test that pins this behavior is
     `a_batch_binding_a_storage_buffer_another_process_reads_is_handed_off_only_once_drawn`
     (`.../graphics/tests/a_picture_handed_off_at_its_submit_tests.rs:548`).
5. The measurements agree. CPU wait divided by GPU time is 1.014-1.021 on three rig runs, and the
   CPU wait median is 6.0-6.3 ms against a GPU median of 5.9-6.2 ms
   (`~/worktrees/t1091-work/tat-1086-design.md` §3). That is a full wait on every frame, made after
   TAT-1080 and TAT-1081 had merged.

**Not in reading GPU times.**
- The engine reads completion without blocking: `read_the_completion_of_each_pass_list_handed_off`
  (`pl/linux_and_macos.rs:354`) and `carry_the_gpu_times_found_complete`
  (`pl/frame_programs_of_one_helper.rs:677-681`).
- Python only takes what arrived: `passes_drawn_of_a_frame` (`scene/scene_render_frame_passes.py:522-550`).

**Not in publishing outputs.**
- The engine picks and publishes the export frames inside the tick (`pl/linux_and_macos.rs:582-603`).
- `render.write(...)` and the other writes (`scene/scene_render.py:968-975`) only hand a frame id
  to the link.

**What `gpu_wait_ms` measures.** It is the engine's own CPU time from the queue submit to the
moment it hands the answer off: `submitted.submitting.elapsed()`.
- On the waited path (`gc/pass_lists_in_flight.rs:494`) it is the full wait: GPU execution, the
  queue ahead of it, and the thread waking up.
- On the handed-off path (`:549`) it is about 0, except on macOS, which still waits on the host
  (`:536-541`).
- It is carried in the answer (`pl/linux_and_macos.rs:147`, `fp/answered.rs:295`) and reported as
  the timing `gpu wait` (`scene/scene_render_frame_passes.py:552-563`).
- The stress benchmark's `cpu_wait` is this field (`tat-1086-design.md`, "Records read").
- **Consequence:** once the tick is handed off, `gpu_wait_ms` drops to about 0 by construction. It
  cannot see a CPU wait that has moved somewhere else, such as a geometry refill or a staging
  copy (§3). See decision D2.

**The editor view and the pick also wait.**
- Each is a second, waited `pass_list` per frame that binds the pass-list form of `face_points`
  (`scene/scene_render.py:697`).
- After TAT-1115 they return at the submit too. The editor view belongs to TAT-1085's scope.

## 2. What state must be per frame in flight

Two ticks of one program **can** be in flight on the GPU today:
- The program's mutex is held only while the engine handles a tick (`pl/frame_programs_of_one_helper.rs:543`).
- `TickInFlight` covers only the part before the submit (`pl/tick_in_flight.rs:15-22, 63-71`).
- What a tick reads is held per submission (`pl/linux_and_macos.rs:604-607`).
- Kernel descriptor and uniform slots are per submission (TAT-1078), and recorders are pooled (TAT-1077).
- The budget admits 2 frames per node (`gc/graphics_frames_in_flight_budget.rs:36, 257-296`).
- On the CPU, a helper's ticks are still handled one at a time on its channel.

| State | Per frame in flight? | Why |
|---|---|---|
| AA history, `history` / `video_history` | No | They are engine temporal histories (`scene/scene_render_finish.py:505-506`). The engine flips them at the submit (`pl/linux_and_macos.rs:569-581`). Tick N+1 reads N's `current` as `previous` on the same queue, behind the list's barriers. Python's `finish.drawn` (`:643-657`) only moves `_viewed_before`/`_frame` from planned to drawn at the answer, which is the submission accepted. A dropped tick never calls it, so N+1 reuses N's jitter. That is already correct. |
| `light_kept` (`scene/scene_render_finish.py:507-509`) | No | It is one node-held texture, written by a copy and read by the next frame, entirely on the GPU and in queue order. Closing it while a tick reads it is safe because the engine holds bound textures until completion (TAT-1079). |
| Shadow atlas, `shadows.stale` / `drawn()` (`scene/scene_render_shadows.py:330, 361, 401-402`) | No | It is a GPU-only atlas, re-drawn in the frame after a take-up. The flag is CPU bookkeeping, committed at the answer. |
| Card landings (`scene/scene_render_card_images.py:253-325`) | No | The landing textures are a ring of 8 per video plus one mask and one depth. Tick N+1's copy into a texture that tick N samples is a GPU write-after-read on one queue, ordered by the barriers. `landed()` commits at the answer, and `undo_this_landing()` restores state on a drop or a raise (`scene/scene_render.py:822-834`). |
| `_source_frames_held` (`scene/scene_render_card_images.py:186, 262, 294, 324`) | **No; the issue's note is not needed.** | The engine claims each imported frame against reuse by its producer when it decodes the delta (`pl/frame_programs_of_one_helper.rs:742-752`). It keeps the claims until the submission completes (`pl/linux_and_macos.rs:286-290, 606`). Python only has to hold the frames from `read()` until the tick is accepted, which is what it does now. Fix the docstring: it is held until the tick is accepted, not until the submission has run. |
| Output ring slots (`sdk/tatolab-sdk/tatolab/sdk/node_output_texture_ring.py:19-27, 41`) | No | The engine picks and publishes the slot inside the tick, at the same time (`pl/linux_and_macos.rs:582-603`). Python writes that id to the link in the same call. The pool rotates through depth 3, plus each link's mailbox depth and borrow quota, and it skips held slots. With at most 2 in flight, a slot comes round again 3 or more ticks later, and by then its writer has completed because of the budget. Readers wait on the export's timeline value. There is no window where a picked slot is unpublished. |
| Per-pass GPU times | Already one tick late | The wheel keeps the pass names of the last 256 ticks (`fp/mod.rs:77`, `fp/answered.rs:210-223`) and hands the times to the next frame that runs. `passes_drawn_of_a_frame` reports the latest that arrived (`scene/scene_render_frame_passes.py:532-534`). The name is right even when a later tick's enable flags differ. Caveat: TAT-1122 drops per-pass times past 64 timed passes. The 50-material scene can exceed 64; the 1080p set does not. |
| Uniform buffers patched per frame (TAT-1084, `.../graphics/uniform_buffer_patched_at.rs:61-73`) | No | `patched_for_one_tick` builds a fresh `Vec` per tick. That `Vec` goes through the draw's per-submission kernel slot (TAT-1078). Prove it under two in flight (§5, T4). |
| The delta's arena | No | The engine decodes it synchronously before it answers (`pl/frame_programs_of_one_helper.rs:600-603`). The wheel keeps a spare arena (`fp/answered.rs:163-167`). |
| Previous views across two in-flight ticks | No | GPU-only and in queue order. A tick refused or dropped before its submit leaves histories and the extent as the last accepted tick left them (`pl/tick_in_flight.rs:73-93`, 2929caabc). |

**GPU-only scratch that needs no double buffering:**
- the frame targets: depth attachment, nearness, normals, HDR, shown-as-it-arrives, video light,
  card light;
- the bloom chain;
- the occlusion and reflection targets.

They are program transients, allocated with `StaysInTheAllocatingProcess`
(`.../acquisition/mod.rs:368-389`). So they never force a wait, and one queue keeps them in order.
TAT-1101 is about the memory they come from. It is not needed for correctness or for the hand-off.

**What does need care: CPU writes into memory the GPU reads, and CPU reads of what it drew.**

- **Geometry buffers.**
  - The instance rows are written when copies change (`scene/scene_render_instances.py:150-160`).
  - The see-through index order is written when it changes with the view (`scene/scene_render_uploaded_drawing.py:108-120`).
  - The engine already serializes these. A refill waits on the CPU for *every* submission reading
    *any* of the helper's geometry buffers (`.../graphics/geometry_buffers.rs:196-238`).
  - It is correct, but it is a full drain on every frame where either changes: a moving camera
    with see-through meshes, or cubes that move. `gpu_wait_ms` does not show it.
  - That is a limit on pipelining, not a hazard. See risk R3.
- **Texels.** The writes are `write_texels_into` and the stand-ins (`scene/scene_render_images.py:83-93`,
  `scene/scene_render_card_images.py:198-208`). The pick's read is
  `pick_target.lock(...).as_numpy()` (`scene/scene_render.py:642-647`).
  - Device textures always reach the CPU through the engine's export staging
    (`sdk/streamlib-python-wheel/src/python_gpu_surface_pixel_exchange/linux.rs:71-80`).
  - Every staging copy blocks until it completes (`.../export_staging/linux.rs:160-168`).
  - So a read or write runs after the in-flight ticks in queue order, and it drains by itself.
  - This depends on the staging copy using the same queue as the ticks. That has to be confirmed
    under sync validation with two ticks in flight (T5).
  - Note that `lock()` itself "performs no wait" (`.../gpu_surface_handle/mod.rs:406-410`).

## 3. The drain points

| Event | Drained today by | Scene Render must add |
|---|---|---|
| A scene taken up (`take_up`, `scene/scene_render.py:562-607`) | Buffer writes wait engine-side for submissions reading them, and texel writes block on their staging copy. New textures or buffers replace old ones, which the engine holds until their readers complete (TAT-1079). A changed structure declares a new epoch, and the old epoch's in-flight ticks keep what they read. | Nothing, if T5 and T6 pass. |
| Texel writes | Blocking staging copy, in queue order | Nothing, if T5 passes |
| Refills (instances, index order, `uploaded`) | `hold_the_geometry_buffers_once_no_submission_reading_them_runs` (`geometry_buffers.rs:201`) | Nothing for correctness. R3 covers the cost. |
| A pick (`mesh_drawn_at`, `scene/scene_render.py:609-652`) | The readback's blocking staging copy | Nothing, if T5 passes. The pick's pass list lands after TAT-1115. |
| Each step of a stepped clock (`node_scheduling_loop.rs:337-357`) | While the clock is behind the step barrier, no frame is dropped. The step coordinator holds the next step while any node is at its budget (`gc/graphics_frames_in_flight_budget.rs:14-17, 299-305`; `sdk/tatolab-sdk/tatolab/sdk/_pass_list_protocol.py:100-104`). Readers wait on each export's completion value. | Possibly nothing. See D4. A helper-wide drain would belong in `note_step_finished` (`sdk/streamlib-python-wheel/src/python_helper_scheduling_loop.rs:220-229`), one place for every GPU node, not in Scene Render. |

Recommendation: **do not add a drain call of Scene Render's own.** The engine already blocks at each
point where the CPU touches GPU memory. A Python-side drain would be a second, parallel system.
Prove each point with a test instead (§5).

## 4. Prerequisites

**A real blocker: TAT-1115, at least its first bullet** ("a batch that only reads a shared storage
buffer returns at its submit"). The evidence is in §1, item 4. Without it, every Scene Render tick
takes the waited path, so the done criterion of under 0.5 ms CPU wait cannot be met.
- TAT-1115's second bullet (a helper that rewrites a shared buffer waits for the GPU's reads of it)
  is needed for correctness once the first lands.
- Face landmarks' points come from an output pool slot that the claim holds (6519ba3b2).
- `_nothing_held` is written only once.
- One-off tensors that a helper rewrites are the gap that bullet covers.
- TAT-1115's notes point at the right single system to extend: `geometry_buffers_read_or_written`.
- **Ordering:** TAT-1115 before TAT-1082. It is in the same milestone and currently Todo with no
  priority. It should be Urgent.

**Engine side: does a retained program's tick answer at submit, with outputs carrying their
completion (TAT-1081)?** Yes, structurally:
- `run_one_tick` hands off any tick that draws (`pl/linux_and_macos.rs:611-627`);
- each export carries `timeline_value` (`:259-290, 594-603`);
- the wheel accepts the `Submitted` outcome (`fp/answered.rs:239-297`).

Scene Render just never takes that path because of the storage buffer. There is no other engine gap.

**A merge-order prerequisite, not a functional one: TAT-1084.** It rewrites the same frame loop and
adds patched uniform buffers, so build TAT-1082 on top of it once it merges.

**Not prerequisites:**

| Issue | Why not |
|---|---|
| TAT-1101 | Transients stay in the process (§2) |
| TAT-1114 | Copies, compute and clears inside a pass list already signal (`gc/pass_lists_in_flight.rs:126-160`). It matters for other nodes. |
| TAT-1113 | Slot waits only matter with 3 or more batches per kernel |
| TAT-1122 | Not on the 1080p set |
| TAT-1128, TAT-1129, TAT-1085 | TAT-1085 follows this issue |
| Milestones 5 and 6 | — |
| TAT-1086 | Useful for the before and after numbers, but its stale `frames_in_flight` constant (`xtask/src/stress_benchmark/measurement/mod.rs:19, 170`) must be fixed here or there (T1) |

## 5. Test plan (test first, at the seams that exist)

- **T1, the stress benchmark CPU-wait figure, on the rig.**
  - Record before and after with `cargo xtask stress-benchmark all`.
  - Replace `FRAMES_IN_FLIGHT_OF_A_WAITED_BATCH` with the real figure. One option: count records
    whose tick answered `Submitted` against those that answered `Completed`. That means adding the
    outcome to the frame record (`scene/scene_render_timings.py:127-163`, `PassesDrawn`).
  - Add per-frame host waits from `counted_host_waits_on_gpu_work_count`
    (`gc/counters_and_diagnostics.rs:54`) or a timed sibling of it, so a wait that moves to a refill
    or a staging copy still shows (D2).
  - Gates:
    - 1080p `cpu_wait` median under 0.5 ms;
    - the `Submitted` share is 100% at a steady state;
    - frame period per D1.
- **T2, the stepped picture hashes.**
  - `tests/project-on-runtime/test_scene_render_stepped_pictures.py:81` against
    `scene_render_stepped_picture_hashes.json`, unchanged.
  - Add one assertion: the ticks answered `Submitted`. Without it, the test proves nothing new.
- **T3, frame ordering and sync validation.**
  - `tests/project-on-runtime/test_picture_read_before_drawn.py:25` and
    `.../graphics/tests/a_picture_read_before_the_gpu_draws_it_tests.rs` under
    `STREAMLIB_VULKAN_SYNC_VALIDATION`, as wired by TAT-1074.
  - Add a Scene Render-shaped engine test: a retained program whose draws bind an imported storage
    buffer, plus a temporal history, plus a copy into a node-held texture that the next tick
    samples. Run it with two ticks in flight under `hold_the_next_pass_list_back_until`. Assert
    zero validation errors and the `Submitted` outcome.
  - Extend `a_retained_frame_program_tests.rs` and the TAT-1084 branch's
    `a_retained_program_s_patched_uniform_buffer_tests.rs`. Each tick patches a different value
    while the GPU is held back. Then assert the picture of each tick shows that tick's value. This
    is T4's engine half.
- **T4, a frame must not read state the next frame wrote.**
  - Engine half: in T3's held-back test, tick N's picture must show N's values for its per-frame
    bytes, patched uniform buffer, selector and card-landing choice, and N's history, even after
    tick N+1 is submitted before N runs. It fails today wherever a per-tick value is shared rather
    than per submission.
  - Python half: in `packages/tatolab-scene/tests/test_scene_render_frame_program.py` with the
    stand-in (`scene_render_frame_program_stand_in.py`), make the stand-in answer `Submitted` and
    keep the plans of two ticks. Then assert that preparing tick N+1 mutates no object tick N's
    plan holds by reference: its `PerFrame` bytes, `Choice`, the `CardLanding` copies and enables,
    and `finish._viewed_before` as N saw it.
  - Also assert that a dropped tick (raise `FrameDroppedAtTheFramesInFlightBudget`) leaves the
    landings, the jitter and `_set` as the last accepted tick left them.
- **T5, drain-point tests**, each one under sync validation with a tick held back on the GPU:
  - a pick readback reads the pick pass's pixels, not stale ones;
  - `write_texels_into` on a texture the held tick samples does not change that tick's picture;
  - an instances refill or index re-order waits for the held tick. The engine side exists from
    TAT-1079; add a Scene Render-level case.
- **T6, a scene taken up while a tick is in flight.** A new epoch is declared and the old tick
  completes. Expect no validation error and nothing freed early. Mirror TAT-1079's
  stop, resize and refill test.

## 6. Build plan

1. **TAT-1115** (prerequisite; engine, M). Extend the `geometry_buffers_read_or_written` tracker to
   every shared storage buffer.
   - A raster pass that only *reads* a buffer that may cross a process no longer sets the wait
     flag (`gc/pass_lists_in_flight.rs:117-124`).
   - Rewrites from a helper wait on the submissions that read the buffer.
   - Flip the existing test at `a_picture_handed_off_at_its_submit_tests.rs:548`.
   - Risk: Face landmarks or a tensor library writing the points in place. The claim on the slot
     covers output-pool slots; one-off tensors need the rewrite wait.
2. **Land TAT-1084** (in progress). Rebase TAT-1082 onto it.
3. **Tests first** (S-M): T1's record and xtask changes, T2's `Submitted` assertion, the T3 and T4
   engine tests, the T4 stand-in test, T5 and T6.
   - Against main plus TAT-1115, most should already pass. Any that fail point to real work.
4. **Scene Render changes** (S):
   - fix the docstrings that say "the submission has run" when they mean "accepted":
     - `card_images.landed`/`land`;
     - the comment "one frame of the program the engine waits on once" (`scene/scene_render.py:914`);
     - `PassesDrawn`;
   - record the tick outcome and the host waits in the frame record;
   - make no structural change to state (§2).
5. **The overrun policy** (M, only if D3 says so): a non-blocking "may this node start a frame?"
   query on the wheel's frame program, checked before `lay_out_the_frame`
   (`scene/scene_render.py:923`). A frame past the budget is then skipped before its roughly 4.6 ms
   of building instead of after it. The engine already counts the drop.
6. **Rig measurement** (S, needs the GPU): run the stress benchmark before and after (1080p, 4K,
   instanced), check the hashes, and run the sync-validation sweep.

**Risks**

- **R1.** A hidden wait path remains: a binding or copy that `of_the_passes` treats as forcing a
  wait. T1's `Submitted` share catches it.
- **R2.** Cross-submission write-after-read hazards on node-held textures read by one tick and
  written by the next: the card landings and `light_kept`. Barriers currently use ALL_COMMANDS
  (TAT-1116), so they are safe. TAT-1116 tightening them later must keep T3.
- **R3.** Per-frame geometry refills (moving cubes, or a moving camera with see-through meshes)
  drain helper-wide every frame. That is correct, but it is not pipelined, and TAT-1128's moving
  objects would hit it. A follow-up could double-buffer those buffers, which changes the program's
  structure per frame, or patch them through the arena. It is not needed for the 1080p still-camera
  criterion.
- **R4.** On macOS, the hand-off still waits on the host (`gc/pass_lists_in_flight.rs:536-541`). The
  done criteria are rig-only (Linux).

**Owner decisions**

- **D1. Frame period criterion.** Scene Render is paced at 16 ms (`scene/scene_render.py:135, 196`).
  At 1080p, max(CPU, GPU) is about 6 ms and the period is about 16 ms, so "within 1 ms of
  max(CPU, GPU)" cannot hold there.
  - Proposal: gate the period on `virtual-set-4k`, where GPU is 24.5 ms and the period today is
    32.5 ms (`rig-baseline-on-main.json`), and on `virtual-set-instanced`, where GPU is 74 ms and the
    period is 86.7 ms.
  - Gate only CPU wait at 1080p.
  - Or add an unpaced benchmark mode.
- **D2. What "CPU wait" means.** After the hand-off, `gpu_wait_ms` is about 0 by definition.
  - Proposal: CPU wait = `gpu_wait_ms` + host waits on GPU work made during the frame
    (refills, staging, macOS).
  - Otherwise the 0.5 ms gate is hollow.
- **D3. Overrun at 4K and instanced.** There the GPU is slower than the 16 ms interval.
  - With a budget of 2, every third tick is built and then dropped (TAT-1080's drop policy). That
    wastes the CPU and makes the period jitter between 16 and 32 ms.
  - The options:
    - accept it;
    - add step 5, skipping before building;
    - have the scheduling loop throttle a node that is at its budget.
- **D4. Stepped clock.** Is the engine's "hold the next step while a node is at its budget, never
  drop" enough to meet "drains in each step"? Or should `note_step_finished` drain every frame the
  helper has in flight? The hashes do not need a drain, since readers wait on completion values.
  A full drain would hide pipelining bugs from T2.
- **D5. `_source_frames_held`.** Should it stay one list (§2), which differs from the issue's note?
- **D6. Priority of TAT-1115.** Should it become Urgent and block TAT-1082? Should TAT-1082's
  editor-view part be left to TAT-1085?

## Settled (coordinator, 2026-12-16; adjustable)
- D2: CPU wait counts every place the CPU waits on GPU work during the frame, not just the engine's gpu_wait_ms.
- D1/D3 depend on order. If the project beat (TAT-1092) lands before TAT-1082, keep the frame-period goal as written and handle missed ticks through the beat.
- Proposed order awaiting the owner: TAT-1084 -> TAT-1115 -> TAT-1092 (+ continuous follows the beat; TAT-1132 closed as superseded) -> TAT-1082; TAT-1086 part 2 around them. Do not change Linear priority or order until the owner answers.
