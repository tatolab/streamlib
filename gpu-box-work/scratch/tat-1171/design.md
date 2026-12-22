# TAT-1171 design note: forks the issue and the TAT-1094 design leave open

Tree: `~/worktrees/tat-1171` at 263a1ca42 (TAT-1173 on main c27d2b2ae). Paths are under
`runtime/streamlib-engine/src/`. Nothing is committed yet.

The TAT-1094 design (`~/worktrees/scratch/tat-1094/design.md`, scope choice 1) says to reserve each
written surface's `produce_done` value at collect, answer the member with its exported frames
then, record every member's lowered passes into one recording at compile, and signal the reserved
values even when the compile fails. Reading the code shows four places where that wording does not
fix what gets built. Each one changes the contract or touches the kernel system. Below are the
options and what I recommend for each.

## Fork 1: descriptor rings cannot hold a joint batch (the blocker)

- Each pass that runs a kernel records through one slot of that kernel's descriptor ring. Slots
  are picked, recorded and submitted under one lock. Within one batch a slot is never used twice
  (`gpu_context/pass_list_submission.rs` `free_slot_for_each_pass`,
  `refuse_a_kernel_run_past_its_ring`).
- A graphics ring holds `descriptor_sets_in_flight` slots, a number the helper chooses on the wire.
  A compute ring holds `COMPUTE_BATCH_DESCRIPTOR_SETS = 2`
  (`vulkan/rhi/kernels/vulkan_compute_kernel/mod.rs:91`).
- The kernel cache gives one kernel to every registrant whose shaders and state match. The cache
  key leaves out who registered (`gpu_context/kernels.rs` `graphics_kernel_cache_key`).
- So two members on one beat that run the same kernel share one ring, sized for one member's
  batch. Examples: two grades, two scene renders, or the harness's three identical members.
- Today each member's batch takes its slots and waits for a running one to free up. A joint batch
  cannot wait on itself. A joint recording, or a joint `vkQueueSubmit2` of several command buffers
  (each descriptor set is written when it is recorded), is refused once the members' passes of a
  shared kernel exceed its ring. For compute that happens at three dispatches.

**This already shows in the speed baseline.** I added a temporary probe to
`a_helpers_wait_for_its_tick_answer_on_and_off_the_beat_is_measured` that prints each answer's
outcome, ran it on lavapipe, then reverted it. The results are in
`~/worktrees/scratch/tat-1171/probe/harness-outcome-probe.txt`.

- With 8 draws, every tick is answered `Refused` / `RunRefused`, both on and off the beat. The
  harness's kernel is registered with `descriptor_sets_in_flight: 2`
  (`graphics/tests/mod.rs` `make_register_req`), so a batch of 8 draws of it is refused at the
  ring.
- With 2 draws the ticks run (`Completed`, that is, waited on). The waits are then about
  2.05 ms off the beat and 2.36–2.39 ms on it.

So the TAT-1173 numbers (and the "pre-TAT-1173 543–557 µs median" target) measure refusals, not
GPU work. The speed criterion needs the harness fixed first. Two changes are needed:

- a kernel ring that holds the program's draws;
- a target whose writes carry a completion timeline, so ticks are handed off at their submit and
  not waited on.

Then the baseline must be measured again. The harness also checks no outcome; it should assert
that every tick ran.

Options:

- **A. One descriptor ring per registrant over the shared pipeline** (recommended). The pipeline
  stays shared. Each registration gets its own ring, and a pass picks a slot from its own
  helper's ring.
  - A joint batch then needs at most what each member already needs alone, which its own ring is
    sized for.
  - This is an engine-only change to the kernel system: no wire or SDK change.
  - It touches graphics, compute and ray-tracing kernels, kernel release, and slot bookkeeping
    (`latest_submission_per_kernel_descriptor_set` is keyed by kernel). It is a PR of its own
    before TAT-1171, or the first commits of it.
- **B. Grow a shared kernel's ring in the engine** as registrants join: the sum of their declared
  sizes, and compute at 2 × members. Sets in flight must stay alive while the pool is reallocated.
  This is smaller than A but has more lifetime risk.
- **C. Split the joint submission wherever a ring runs out.** This needs no kernel change, but
  submissions per tick go past two whenever kernels are shared, so the done-when line is not met in
  general.
- **D. Push descriptors** (`VK_KHR_push_descriptor`): no ring at all. This is the largest change,
  and it depends on the device.

## Fork 2: what "one submission" is

- **A. One `vkQueueSubmit2` call carrying one `SubmitInfo2` per member** (recommended).
  - Each member keeps its own command buffer from the recorder pool, its own GPU timestamps (the
    answer's per-pass GPU times stay as they are), and its own completion signals.
  - Every command buffer is recorded at compile, under the one submit lock, in node order.
  - It counts as one submission on the render submissions board.
- **B. One command buffer for every member**, as the design worded it. The recorder's timestamp
  marks must be split by member, and one member's recording failure fails everyone's recording.

Either one still needs fork 1 settled.

## Fork 3: the layout an answer at collect names

Each exported frame in an answer carries `image_layout`
(`pass_lists/what_a_runs_reply_names.rs` `exported_frames_of`). Today that layout comes from
recording (`recorded.layout_each_image_landed_in`), which at collect has not happened.

Options:

- **A. Leave every exported frame in a fixed layout** with a closing barrier at the end of the
  member's passes. The answer names that layout at collect (recommended). Pixels do not change,
  so the stepped hashes cannot move.
- **B. Predict at collect, from the lowered passes, the layout each image lands in.** This
  duplicates the recorder's tracking and can drift from it.
- **C. Record each member at collect** on its own thread and submit them together at compile.
  Layouts are then known at collect. But a descriptor slot is held from record to submit, across
  other members' collects. A slot picker that finds every slot held by an unsubmitted batch cannot
  wait (that would deadlock on the compile), so it must refuse or drop.

## Fork 4: what a member learns when the joint compile fails after it was answered

- Lowering and every per-member refusal stay at collect, answered as today. Only recording and the
  submit can fail at compile.
- Today a failed submit refuses its tick (`RunRefused`), and `TickInFlight` rolls the program
  back. Under answer at collect, the tick was already answered `Submitted`, its histories flipped
  and its layouts published, so there is nothing to roll back to.

Options:

- **A. Keep the answered state and still signal the reserved values** (recommended).
  - The reserved values are signaled by a queue submission that only signals, which keeps each
    timeline's values in queue order. A host signal could fall below a pending queue signal.
  - The failure is logged and counted. A lost device fails the members' nodes, as admission does
    today.
  - Otherwise each member's next tick is refused once with `RunRefused`. That is the existing wire
    value: no wire change.
- **B. Fail every member's node** on any compile failure, so they all restart.
- **C. Log only.**

## Settled by the design (no decision needed; listed so the plan is visible)

- **Ticks that cannot be answered at collect stay in the joint submission and are answered after
  it completes** (outcome `Completed`, as today). These are copies out of pixel buffers, tensors
  the helper writes outside the engine, writes with no completion timeline, and macOS's host
  waits.
- **Collection is per tick, not per depth.** With answer at collect, depth d+1's deltas arrive one
  IPC hop after depth d is answered, so TAT-1173's per-depth collections become one collection per
  tick. The cutoff bounds the whole tick, and a member arriving after the compile goes into the
  second (late) submission.
- **A member's next collect waits for its previous compile**, so it never holds two jobs. A tick's
  submission therefore always reaches the queue before that member's next tick.
- **Imports a member of the same compile produces are bound as named**, since queue order covers
  them. Imports from another rate poll `has_reached` and bind the version the member leased last
  when not reached (TAT-1099's lease keeps it held). With none leased, the passes reading the
  import are disabled for the tick.
- **(tick, epoch) and skip at F are engine-side.** The tick is the beat index from the clock board
  and the epoch is the member's membership epoch, bumped on `Restarting`. A tick is skipped when F
  joint submissions are still incomplete when its collection opens; F is the project's frames in
  flight budget. Each delta in a skipped tick is answered `DroppedAtTheFramesInFlightBudget`.
- **The macOS `HelperSignaledValueWatch` wiring** (asked for in a comment on TAT-1094) cannot be
  built or run here. As in the TAT-1094 design, I would leave it to a macOS session unless told
  otherwise.

## Recommendation

1A, 2A, 3A, 4A. Before anything else, fix the TAT-1173 harness: give its kernel a ring that
holds its draws, assert every tick ran, and measure the off-beat and on-beat baselines again, on
the 3090 and on lavapipe. Ideally this is a fixup on TAT-1173, since it has not merged. Land 1A next as its own engine change (kernel system, with tests for two
registrants of one kernel in one batch), then build TAT-1171 on it. Fork 1 is the one I cannot
choose for the owner: it changes the kernel system ("one core system per concern"), and without it
the "at most two submissions per tick" line fails whenever members share a kernel.

## Found while writing TAT-1095 part C (read from the code, 2026-12-22, no test yet)
1. A list that finds a ring slot reserved is submitted after the rest and has no plan to order by. If it is the producer, its consumer in the same compile runs first and reads the old picture.
2. A consumer that copies from an export nothing has written yet is refused while it is prepared, before the joint submit could see its producer. That would hit the first tick.
   The scenario: a kernel ring of two slots, a compile of P (which exports a picture), M1, M2 and C, where C samples P's export and P, M1 and M2 draw through that kernel. M1 and M2 hold both slots while P is prepared, so P is left until the rest are submitted. It adds no edge to the order, and C reads P's picture of the tick before. This predates part C (main leaves such a list the same way). Part C states it in the doc of submit_the_pass_lists_prepared_together.
   The write side of the same case: lists 0 and 1 both write X, and list 0 finds its slots taken. List 1 is submitted with the rest and list 0 after them, so X ends as list 0 drew it, though list 1 was given after it. Main does the same.
   A related case: a list that reads and writes what another list writes (a filter in place) counts as a writer, and two writers keep the order given. Given ahead of the producer, the filter runs over the picture of the tick before.
3. With one SubmitInfo2, every completion value of a compile is signaled once all its lists are done, so an early node's reader waits for the last list. This is TAT-1095's accepted design (S1).
