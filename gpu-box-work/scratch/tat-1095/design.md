# TAT-1095 design: the render graph compiler (Phase 1)

Tree read at feature/tat-1095 = TAT-1171 HEAD 47ae7a176. Paths are relative to
`runtime/streamlib-engine/src/` unless they say otherwise.

## 0. What the tree already does, and what the issue got wrong

I corrected the Linear description's Agent notes on Dec 21. The drift:

- `graphics_draw_batches.rs` is gone. TAT-1090 removed `draw_graphics_kernel_batch`, so graphics runs
  only through frame programs (`core/compiler/compiler_ops/subprocess_escalate/pass_lists/linux_and_macos.rs`).
- `dispatch_compute_kernel_batch` (`core/context/gpu_context/compute_dispatch_batches.rs:227`) already
  declares one pass list, lowers it and submits it through `submit_the_lowered_passes`. It is a
  single-node graph in all but name.
- Two old per-node record paths are left:
  - the self-submitting `VulkanGraphicsKernel::offscreen_render`
    (`vulkan/rhi/kernels/vulkan_graphics_kernel/offscreen_drawing.rs:32`, `mod.rs:897`), which only tests call;
  - the barrier the kernel owns inside `record_offscreen_pass`
    (`offscreen_attachment_entry.rs:265`, `attachment_entry_barrier`).
- No production path keeps a blocking wait per node. TAT-1171 submits a compile's lists in one
  `vkQueueSubmit2`, with one `SubmitInfo2` per list. Its waits are test holds only (`PassListHeldBack`).
- A refused node is already cut from the tick. A declare or lower refusal drops that tick's
  `FrameProgramTickTurnToSubmit` without handing anything in, and the rest of the compile submits
  (`clocks/project_clock/frame_program_ticks_submitted_together.rs`). A list whose re-record fails at
  the joint submit is refused on its own (`pass_lists_submitted_together.rs`
  `record_again_each_list_recorded_before_its_layouts_moved`). There is **no test** that shows another
  node's picture stays right. That test is new work here.
- `pass_declaration/dependency_edges.rs` already derives RAW/WAR/WAW edges per subresource, purely.
  It is dead outside tests (`expect(dead_code)`). The compiler takes it over; nothing parallel is built.
- **A compile collects ticks by depth on the beat** (`frame_program_compile_point.rs`,
  `collecting_by_depth`). That means one compile's nodes never write a resource another node of the same
  compile reads, and today no cross-node edge exists inside one compile. TAT-1182, which reserves
  completion values at collect, is what will put an upstream and its downstream into one compile.
  See fork X.

ALL_COMMANDS source scopes in the graph path today. Each one goes away:

| Site | What |
|---|---|
| `core/context/gpu_context/pass_recording.rs` ~272 | compute: first touch of a resource |
| ~408 | the closing export barrier (TAT-1171 3A; this is TAT-1186) |
| ~512 / ~555 / ~569 | raster: storage buffers, bound textures, geometry |
| `vulkan_graphics_kernel/offscreen_attachment_entry.rs:265` | attachment entry |
| `vulkan_command_recorder/command_recorder_clears.rs:65` | whole-texture clear |
| `vulkan_command_recorder/command_recorder_mip_chain.rs` ~124, ~170 | mip-chain fill entry and rest |
| `rhi_command_recorder_handle.rs` 232-290 | the copy's round trip through the transfer layouts (`ResolvedSurfaceCopy::record_in_a_pass_list`) |

The clear and the mip fill have no callers outside the graph, so their barriers can be taken out
of them outright. The transfer round trip has callers outside the graph (staging, conversions), so
those keep it, and the graph's copy uses the raw copy primitives with barriers the compiler plans.

## 1. The pure compiler module

New module `core/context/gpu_context/render_graph_compile/`. It holds no `vk::Device`, image, view or
descriptor. It names resources only by key, and stages, accesses and layouts by the existing
`VulkanStage` / `VulkanAccess` / `VulkanLayout` newtypes, which are plain data. Every file stays
under 1000 lines.

```
render_graph_compile/
  mod.rs                   compile_the_render_graph(), input/output types
  scope_of_an_access.rs    AccessUsage × resource shape -> (stages, accesses, layout, aspect): the one table
  subresource_states.rs    SubresourceState, SubresourceStates (per-subresource tracker, range coalescing)
  pass_order.rs            cross-node stable topological order (extends dependency_edges to GraphResourceKey)
  barrier_planning.rs      PlannedBarrierBatch / PlannedImageBarrier / PlannedBufferBarrier
  attachment_ops.rs        load/store derivation, rendering-scope merging
  pass_culling.rs          passes whose writes nobody reads
  tests/                   golden, reference checker, every-topological-order, culling, attachment ops
```

### Inputs
```rust
pub(crate) struct RenderGraphOfOneCompile<'lists> {
    pub(crate) nodes: Vec<NodeOfTheGraph<'lists>>,          // in the compile's node order
    pub(crate) entry_states: EntryStates,                   // by GraphResourceKey
}
pub(crate) struct NodeOfTheGraph<'lists> {
    pub(crate) list: &'lists PassList,                      // existing pure declaration
    pub(crate) identity_of_each_resource: Vec<GraphResourceIdentity>, // by ResourceIndex (and history view)
}
pub(crate) struct GraphResourceIdentity {
    pub(crate) key: GraphResourceKey,                       // u64: registration address or vk buffer handle,
                                                            //   assigned by PassListBoundForOneSubmission
    pub(crate) shape: GraphResourceShape,                   // levels, layers, aspect (color/depth), buffer
    pub(crate) after_the_graph: WhatFollowsTheGraph,        // Exported{rests_in}, Imported, Transient, HistoryCurrent, ...
}
pub(crate) struct EntryStates(HashMap<GraphResourceKey, SubresourceState /* uniform over the image */>);
```

### Outputs
```rust
pub(crate) struct CompiledRenderGraph {
    pub(crate) order: Vec<PassInTheGraph>,                  // {node, pass}; culled passes absent
    pub(crate) barriers_before: Vec<PlannedBarrierBatch>,   // one per position; empty = no call
    pub(crate) closing_barriers: PlannedBarrierBatch,       // exports for their readers + layout unification
    pub(crate) attachment_ops: Vec<Option<AttachmentOpsOfAPass>>, // load/store per target
    pub(crate) rendering_scopes: Vec<RenderingScope>,       // [first..=last] positions sharing one begin_rendering
    pub(crate) culled: Vec<PassInTheGraph>,
    pub(crate) entry_states_assumed: Vec<(GraphResourceKey, SubresourceState)>, // checked at the joint submit
    pub(crate) states_left: Vec<(GraphResourceKey, TextureAccessLeft)>,         // published at graph exit
}
```
The compile fails with `RenderGraphRefused { node, pass, why }`, which refuses that node alone.

## 2. Per-subresource state

```rust
pub(crate) struct SubresourceState {
    layout: VulkanLayout,                 // UNDEFINED for buffers
    last_write: Option<StagesAndAccesses>,
    visible_to: StagesAndAccesses,        // which later stages/accesses already see last_write
    reads_since_the_write: StagesAndAccesses,
    queue_family: QueueFamilyOwner,       // ThisQueue only today; kept for TAT-1097
}
```
The key is (GraphResourceKey, mip, layer), or the whole buffer for a buffer. The rules are the
standard sync2 ones:

- **Layout change:** src = last_write ∪ reads_since, srcAccess = last_write's access, dst = this
  access, plus the transition. Afterwards visible_to = dst and reads are cleared.
- **Write with no layout change:**
  - after reads (WAR): an execution-only barrier from the read stages;
  - after a write (WAW): a memory barrier from that write.
- **Read:** a memory barrier from last_write, but only if the stage/access is not in visible_to
  yet. A second reader at the same stage records nothing.
- **Never written** (UNDEFINED, no write): src = the imported reads, or NONE.

Each position gets one batch. Adjacent subresources of one image with the same transition coalesce
into one `VkImageMemoryBarrier2` range. The aspect comes from the format; today
`record_image_barrier` hard-codes COLOR. Per-subresource tracking removes today's "one layout across
all levels" convention:
- an attachment transitions only the level/layer it draws, so `ClearLevelTo` stops being a special case;
- the mip fill's levels are tracked one by one.

The registration still holds one layout for the image. So at graph exit, any image whose
subresources disagree is unified in the closing batch into its rest layout
(`the_layout_a_texture_rests_in_for_its_readers`). The registration's layout atomic is written only
there, at graph exit, under the submit lock.

**TAT-1117 (depth read-only):** covered mechanically, not built. A read-only depth is one more row
in `scope_of_an_access.rs`: reads only, `DEPTH_STENCIL_READ_ONLY_OPTIMAL`, EARLY|LATE tests with
READ access. The per-subresource read set then lets a sampler and a depth test share the image
without edges. TAT-1117 then only adds the declaration and the wire field.

**TAT-1116 (exact barriers between a list's passes):** fully subsumed. It can close against this PR.

## 3. The batched barrier entry point on the recorder

`vulkan/rhi/command_recording_and_sync/vulkan_command_recorder/command_recorder_barriers_and_layout_transitions.rs`:
```rust
pub(crate) struct ImageBarrierToRecord { image: vk::Image, aspect, levels: Range<u32>, layers: Range<u32>,
    from: (VulkanStage, VulkanAccess), to: (VulkanStage, VulkanAccess), old_layout, new_layout }
pub(crate) struct BufferBarrierToRecord { buffer: vk::Buffer, size, from, to }
impl RhiCommandRecorderInner {
    pub(crate) fn record_barrier_batch(&mut self, images: &[ImageBarrierToRecord],
                                       buffers: &[BufferBarrierToRecord]) -> Result<()>; // exactly one cmd_pipeline_barrier2, none when both empty
}
```
There is a wrapper on `RhiCommandRecorder`, and no split barriers. A counter
`barrier_batches_recorded` (test cfg) lets the tests assert one call per boundary.

## 4. Load/store and rendering-scope merging

- **Load:**
  - `Clear(v)` stays CLEAR.
  - `Load` on a subresource with content stays LOAD.
  - `Load` on a never-written subresource becomes CLEAR to the kernel's never-written value, as today.
  - `DontCare` becomes DONT_CARE (fork L).
- **Store:** STORE unless nothing reads the subresource after the pass, inside the graph or after it.
  - Transients and depth targets that no later pass reads get DONT_CARE.
  - Exports, imports and history-current always STORE.
  - A declared `Discard` gets DONT_CARE.
- **Scope merge:** consecutive raster passes merge into one `cmd_begin_rendering` when all of these hold:
  - the boundary batch between them is empty (a barrier is illegal inside a scope without local read);
  - their attachment sets are identical (same key, level, layer, extent);
  - the later pass's loads are LOAD.

  The scope then takes the first pass's loads and the last pass's stores. GPU timestamp marks may
  still be written inside a scope.
- The kernel's `record_offscreen_pass` splits into three barrier-free primitives: begin scope,
  bind+draw through slot, end scope. `attachment_entry_barrier` and
  `refuse_a_start_that_discards_the_other_levels` are deleted; per-level transitions make the latter
  moot. `OffscreenAttachmentStart` shrinks to the derived load op.

## 5. Culling

Roots are every write to an export, an import, a storage buffer, a geometry buffer, or a history's
current view (read next frame). A reverse sweep culls a pass only when every write it makes lands in
a transient that no surviving pass reads. A culled pass reports no GPU time: the answer's per-pass
times skip it by name (to confirm against `GpuTimesKeptFor`). A test covers it.

## 6. Caching per topology

- **Key:** each list's structure (pass kinds, accesses: index, view, usage, ranges, load/store,
  resource classes and shapes), the run mask of enabled passes, and an entry-state signature per key
  (layout plus scope class).
- **Excluded from the key:** ring slots, concrete images, push constants and draw values. These are
  patched per frame by binding keys to the frame's registrations, which `PassListBoundForOneSubmission`
  already does.
- **Location:** on the retained `FrameProgramResolved`, a small map from key to
  `Arc<CompiledRenderGraph>` (fork C). One-shots and compute batches compile every time.
- **Counters** in `counters_and_diagnostics.rs`: `render_graph_compiles` and
  `render_graph_compiles_reused`.
- **Test:** a retained program ticked 30 times with an unchanged topology compiles once.

## 7. Refused nodes, and the joint submit

- Compiler refusals refuse the node at prepare, which uses the existing turn drop. Examples:
  reading a never-written transient, a pass reading and writing one subresource through two keys,
  a target out of range.
- At the joint submit, TAT-1171's `found_each_image_as_it_is_now` generalizes to
  `the_entry_states_assumed_still_hold(states_left_by_the_lists_before)`. A plan is still good when,
  per key:
  - the layout is equal;
  - the actual last_write is within the src the plan assumed;
  - the actual reads are within the assumed reads, for keys the plan writes.

  Otherwise that list is compiled again against the actual states and recorded again. A failure
  refuses that list alone.
- Submission becomes one `SubmitInfo2` carrying every command buffer, with the completion signals
  merged (`each_completion_signaled_once` already computes them). The exception is a test hold,
  which keeps its own `SubmitInfo2` (fork S).

## 8. Single-node graphs, and what gets deleted

- `dispatch_compute_kernel_batch` keeps its API. It builds one `NodeOfTheGraph` and goes through
  the same compile and the plan-driven `PassRecorder`.
- Graphics has no batch API left. A one-shot frame program is a one-node graph.
- **Deleted:**
  - In `PassRecorder`: every barrier decision in `record_one_compute_pass` / `record_one_raster_pass`,
    plus `images_written`, `images_compute_passes_touched_last`, `buffers_compute_passes_touched_last`,
    `forget_what_compute_passes_touched_last`, `layout_so_far`, `attachment_start`,
    `record_the_exports_left_for_their_readers`, and `HowALayoutIsReadBeforeTheRecording`. The macOS
    UNDEFINED-read-as-GENERAL rule moves into how entry states are read.
  - `LoweredPass::ExportsLeftForTheirReaders`, and `exports_left_for_their_readers.rs` except
    `the_layout_a_texture_rests_in_for_its_readers`. The closing batch replaces them.
  - `VulkanGraphicsKernel(Inner)::offscreen_render`, `record_offscreen_pass` and
    `attachment_entry_barrier`. About 15 test call sites move to a test helper that draws one pass
    through a pass list (fork D).
  - The barriers inside `record_clear_of_a_whole_texture` and `record_mip_chain_from_its_first_level`.
    The mip fill keeps only its internal level-to-level TRANSFER→TRANSFER barriers, which are exact,
    and reports per-level end layouts to the compiler.
  - `ResolvedSurfaceCopy::record_in_a_pass_list`. The graph records the raw copy between its planned
    barriers.

## 9. Imported states (the main fork, I)

Entry states must come from somewhere that names the last writer's stage. A new
`TextureAccessLeft { layout, last_write: WriteLeft, read_in: StagesAndAccesses }` sits beside the
layout atomic in `TextureRegistrationInner`, behind a `parking_lot::Mutex`, and is written under the
submit lock.

`WriteLeft` is one of:
- `NeverWritten`;
- `WrittenIn(stage, access)`;
- `VisibleTo(stage, access)`.

Buffers get the same, in a `GpuContext` map keyed by `vk::Buffer`.

## 10. Exports at graph exit (TAT-1186, subsumed)

The closing batch moves each export into its readers' layout:
- **src:** exactly the stages and accesses that wrote it, plus any reads since;
- **dst:** the stages a reader of that layout reads in (vertex, fragment and compute shader;
  TRANSFER too for GENERAL), with SHADER_SAMPLED_READ | SHADER_STORAGE_READ (| TRANSFER_READ).

It publishes `VisibleTo(dst)`. A reader at another stage records its own exact barrier. A reader in
another process still synchronizes through the completion timeline, which signals at ALL_COMMANDS
and so covers the transition. **TAT-1186 can close against this PR.** Its quiet-box before/after
measurement goes in speed-results.txt.

## 11. Dependencies on TAT-1171's sub-issues

| Issue | Relation to TAT-1095 |
|---|---|
| TAT-1182 (values at collect) | No dependency. It runs the other way: once TAT-1182 puts an upstream and its downstream in one compile, the compile's node order must be topological. Today it is the `BTreeMap` order of node id. TAT-1095's cross-node order (fork X) provides that. If TAT-1182 lands first, it must sort by depth itself. |
| TAT-1183 ((tick, epoch), skip at F) | Independent. |
| TAT-1184 (ready-or-previous imports) | Independent. TAT-1095 reads the entry state of whichever version TAT-1184 binds. |
| TAT-1185 (rig trace) | Independent. It needs TAT-1182 and TAT-1184. One `SubmitInfo2` per compile (fork S) helps its count. |
| TAT-1186 | Subsumed (§10). |

## 12. Forks (recommendation first)

**X: cross-node ordering.**
- **X1 (rec):** the compiler takes N nodes. Each node compiles its own list on its own thread at
  prepare, keeping TAT-1171's parallel recording. At the joint submit the compiler orders the
  compile's lists topologically by GraphResourceKey (written-by/read-by across nodes), with ties
  broken in today's node order, then checks entry states in that order. Passes of one node stay
  contiguous, in one command buffer each. Today this is a no-op reorder (one depth per compile); it
  becomes real with TAT-1182.
- X2: one command buffer per compile, recorded serially at submit. This interleaves nodes but loses
  parallel recording.
- X3: segments. The compiler plans globally at the joint point, hands each node back runs of its
  passes, nodes record their runs in parallel, and all runs go in one submit. It is the most capable
  and gives the turn protocol a second phase. Revisit once TAT-1182 lands, if measurements justify it.

**I: the entry state of an import written outside the graph.**
- **I1 (rec):** every writer states its scope. `update_layout` becomes
  `note_the_access_left(TextureAccessLeft)`.
  - Writers that call it today:
    - `pass_list_submission.rs`;
    - surface_color_conversion: `mod.rs:356`, `rgba_texture_conversion_recording.rs:128-129`,
      `yuyv_pixel_buffer_conversion_recording.rs:145`, `adopted_nv12_iosurface_conversion_recording.rs:175`;
    - `rgba_or_bgra_image_frame_to_pooled_rgba_conversion_stage.rs:219`;
    - `staging_copy_submission_and_refusals.rs:78`;
    - `pixel_buffers.rs:323,380`;
    - `texture_ring.rs:293`;
    - `gpu_context/texture_registration.rs:283,296` (acquire back);
    - `surface_bound_kernel_binding.rs:496`.
  - Most end in an ALL_COMMANDS-dst barrier today, so they publish `VisibleTo(ALL_COMMANDS)`, and
    the graph's entry barrier then chains from its own use stage.
  - The public `update_texture_registration_layout` / `register_texture_with_layout` (FullAccess and
    LimitedAccess; one fixture caller, `packages/test-fixtures/nodes/escalate_smoke_test_node.rs:47`)
    gain a scope argument.
  - This touches about 12 files outside the graph, by extension only.
- I2: leave the non-graph writers as they are, and treat "not last written by a graph" as
  `VisibleTo(ALL_COMMANDS)` after a one-time audit. Less code, but nothing enforces the audit.
- I3: entry from a named union of "stages a write outside the graph can run in". It is cosmetic:
  ALL_COMMANDS by another name.

**E: the closing export barrier's dst.**
- **E1 (rec):** the reader stages of the rest layout (§10).
- E2: dst ALL_COMMANDS. This keeps TAT-1171's "reader records nothing" for every stage, but holds
  the next list's early stages behind the export writer.

**L: a declared `DontCare` load.**
- **L1 (rec):** DONT_CARE, as the issue says. Stepped hashes can move only if a fixture declares
  DontCare and draws partial coverage. I check the stepped fixture first and report it before building.
- L2: keep CLEAR to the never-written value.

**S: SubmitInfo2s per compile.**
- **S1 (rec):** one, carrying every command buffer, with the signals merged.
- S2: keep one per list.

**C: where the compile cache lives.**
- **C1 (rec):** on the retained `FrameProgramResolved`, keyed by run mask and entry signature.
- C2: one LRU on `GpuContext`, keyed by a structural hash.

**D: `offscreen_render`.**
- **D1 (rec):** delete it, and move its about 15 test callers to a pass-list helper.
- D2: keep it as test-only (`#[cfg(test)]`).

**P: no property-test crate in the tree,** and I may not add one.
- **P1 (rec):** exhaustive enumeration of every topological order for fixture lists of up to 8
  passes, plus random lists from an in-tree xorshift seeded per case.

**Reorder within a node.**
- **(rec):** declared order, as today. The only exception is a merge-seeking pull-forward: a raster
  pass that shares the previous raster pass's attachments moves up past independent passes, when that
  is legal and deterministic.
- Alternative: no reordering at all.

## 13. Commit sequence

Every commit builds and passes the gates. Estimates are agent working time.

1. `refactor(engine): the render graph compile, pure` (2 d). The compile module, plus `scope_of_an_access`,
   per-subresource states, barrier planning, and dependency_edges brought live. Tests: golden lists,
   the reference checker, every topological order. Dead-code `expect`s are scoped until commit 3.
2. `feat(engine): the recorder records a batch of barriers in one call, and the clear, mip fill and draw record none of their own` (1 d).
   `record_barrier_batch`; begin/draw/end scope primitives; barrier-free clear and mip fill. The old
   kernel entry path is kept until 3. Lavapipe tests.
3. `feat(engine): a pass list records the barriers its compile planned` (2.5 d). The PassRecorder is
   driven by `CompiledRenderGraph`; the old barrier logic is deleted; `TextureAccessLeft` is published
   at graph exit; entry states are read at lowering; the closing batch is exact (TAT-1186). Includes
   I1's migration of the non-graph writers. Sync validation on lavapipe, then the 3090 module subset.
4. `feat(engine): load and store ops come from the graph, and passes over the same attachments share one rendering scope` (1 d).
5. `feat(engine): a pass whose writes nobody reads is culled` (0.5 d).
6. `feat(engine): a retained program's compile is kept per topology` (1 d). Includes the counter test.
7. `feat(engine): one compile's lists are ordered across nodes, checked against the states the lists before them leave, and submitted in one batch` (1 d).
   Includes the refused-node picture test.
8. `refactor(engine): the self-submitting offscreen render is deleted` (1 d). Test migration.

Then the full lanes, stepped hashes on both, speed, the two reviews and revert proofs: about 1.5 d.
Total about 11.5 agent-days.

## 14. Test plan

- **Golden barrier lists** (pure): a `Vec<PlannedBarrierBatch>` per topology, printed and compared.
  Topologies:
  - compute→raster sample;
  - raster→raster on the same target (a merge with no barrier);
  - a copy chain;
  - a mip fill then a sample;
  - history current/previous;
  - a transient culled;
  - an export closing batch;
  - two nodes sharing an import (read-read, no barrier);
  - two nodes producer→consumer (cross-node RAW);
  - a WAR on a pool slot whose entry state carries foreign reads;
  - the existing `pass_declaration/tests/scene_render_pass_list_fixture.rs`.
- **Reference checker** (pure, `tests/reference_checker.rs`): a naive model replays order plus
  batches with per-subresource pending-write and unsynchronized-read sets. It fails on any
  RAW/WAR/WAW not covered by a chained barrier, on a layout mismatch at use, and on a barrier inside
  a merged scope. It runs over every golden and every generated list.
- **Every topological order** (pure): for each fixture and generated list, every valid order of the
  same graph gives the same final states and culled set, and the reference checker passes for each.
- **Lavapipe sync validation**, with `syncval_shader_accesses_heuristic` on
  (`vulkan_validation_messenger.rs:40`): the full engine lib with hardware-tests must show zero
  SYNC-HAZARD and zero VUIDs. Then the 3090 lane with the `ci-synchronization-validation` profile.
- **Refused-node picture:** two members on one beat. B's program reads a never-written transient, so
  the compiler refuses it. A's exported frame is read back and must equal the expected pixels. B is
  answered refused, naming the pass. B's next good tick runs.
- **Stepped hashes** (`tests/project-on-runtime/test_scene_render_stepped_pictures.py`) unchanged on
  the 3090 and on lavapipe.
- **Counters:** one barrier call per boundary; zero recompiles for an unchanged topology.
- **Speed:** the TAT-1173 harness test, compared with the TAT-1171 branch in the same session.

## 15. Risks

- **Entry-state honesty (fork I):** a writer that publishes the wrong scope is a real hazard that
  sync validation sees only if a test exercises that writer. Mitigation: each migrated writer gets a
  sync-validation test that reads its output through a pass list.
- **Per-subresource tracking versus the registration's single layout:** the exit unification
  barrier must catch every divergent image, or a reader barriers from the wrong layout. The
  reference checker models the exit.
- **MoltenVK/macOS:** the UNDEFINED-read-as-GENERAL IOSurface rule moves into entry-state reading.
  It cannot be run here, so the macOS lane must be covered by CI.
- **Merged scopes** change where GPU timestamps fall. The per-pass times inside a scope may read
  differently, but the totals do not.
- **DONT_CARE** load or store can change pictures if a fixture relies on undefined-but-stable
  contents (fork L). The stepped hashes will catch it.
- **Commit 3 is large** (deletes and rewires the recorder). If review asks, it can split into
  "compile drives barriers" and "old barrier logic deleted".
- **Speed:** exactness mostly helps tile GPUs. On the 3090 the gain may sit inside the ±150-400 µs
  noise TAT-1171 saw. I will report the numbers as measured.
Base moved to 340702e21 (2026-12-21); mbox ranges start there.
Base moved to origin/main 852be048f; mbox ranges are origin/main..<last commit of each part>.
