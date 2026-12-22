# TAT-1095 part A handoff (from the Opus 5.5 agent)

Worktree ~/worktrees/tat-1095, branch feature/tat-1095-streamlib-the-render-graph-orders-passes.
HEAD = origin/main 852be048f; the fast-forward from 340702e21 is done. **No commits made.**
Every change is uncommitted in the tree. Nothing of mine is running, and the GPU lock is free.
mbox ranges start at origin/main (coordinator's instruction).

**Not one line of the new code has compiled yet.** Expect a round of compile fixes first.

## Status by commit (plan in design.md)

1. **Pure compile module + tests: written, never compiled.**
   - New dir `runtime/streamlib-engine/src/core/context/gpu_context/render_graph_compile/`:
     - `mod.rs`: the graph types (GraphResource, GraphAccess, PassOfTheGraph, RenderGraphOfOneCompile, AfterTheGraph{KeptAsLeft, LeftForLaterReaders}, AttachmentStart, CompiledRenderGraph, RenderGraphRefused). Also compile_the_render_graph(_in_order), the refusals (never-written copy source / mip level 0), attachment starts, the mip-fill after-state and closing barriers.
     - `scope_of_an_access.rs`: the access → stages/accesses/layout table, `where_a_later_reader_reads_an_image_in` and `where_a_later_reader_reads_a_buffer`.
     - `subresource_states.rs`: SubresourceState {layout, last_write: LastWrite{Nothing, In, VisibleToEveryLaterCommand}, visible_to, reads}, barrier_before / after / standing_for_every_one_of.
     - `barrier_planning.rs`: BarrierBatchBeingPlanned, which groups subresources into level and layer ranges.
     - `pass_order.rs`: dependencies_between_the_passes (on the generic edge derivation) and keeps_every_dependency.
     - `from_a_pass_list.rs`: PassList → PassOfTheGraph, and shader_stages_of.
     - `tests/`:
       - `mod.rs`: helpers and the golden-line formatter;
       - `reference_checker.rs`: an independent Vulkan-model checker;
       - `golden_barrier_list_tests.rs`: 8 tests;
       - `every_topological_order_tests.rs`: 300 xorshift graphs × up to 120 orders, checked against the reference;
       - `scene_render_graph_tests.rs`: the Scene Render fixture as a graph.
   - The golden expected lines are hand-derived. Several may be wrong: check the mip-fill test (level 0 vs 1 src scopes) and the closing chain lines. Fix the expectations only after checking each against the reference checker, never blindly.
   - `pass_declaration/dependency_edges.rs`: the edge derivation is generalized into `dependency_edges_over<Subresource, Over>` + `SubresourceTouched` + `DependencyOver`. `dependency_edges_of` calls it, so one derivation serves both. Re-exported from `pass_declaration/mod.rs`.
   - `pass_declaration/mod.rs`: `mod tests` is `pub(super)`.
   - `pass_declaration/tests/mod.rs` and `scene_render_pass_list_fixture.rs`: the fixture module, SceneRenderResources and scene_render_pass_list are now `pub(in crate::core::context::gpu_context)`, so the graph tests can reuse them.
   - `vulkan_pipeline_flags.rs`: added EARLY/LATE_FRAGMENT_TESTS, DEPTH_STENCIL_ATTACHMENT_READ/WRITE and SHADER_STORAGE_READ/WRITE.
   - New `vulkan/rhi/command_recording_and_sync/barrier_batch.rs`: StagesAndAccesses (pub), ImageAspect, ImageBarrierOfABatch, BufferBarrierOfABatch and BarrierBatch (pub(crate)), with raw u64 handles. Registered in `command_recording_and_sync/mod.rs` and re-exported from `vulkan/rhi/mod.rs`. The compiler outputs these, so the RHI never imports from the compiler.
   - `gpu_context/mod.rs`: registers `mod render_graph_compile`, with a `cfg_attr(not(test), expect(dead_code, unused_imports))` until commit 3 uses it.
2. **Batched barrier entry + barrier-free bodies: written, never compiled.**
   - New `vulkan_command_recorder/command_recorder_barrier_batches.rs`:
     - `record_barrier_batch(&BarrierBatch)`: one vkCmdPipelineBarrier2, exact level and layer ranges, COLOR or DEPTH aspect, buffers WHOLE_SIZE;
     - `one_barrier_over_the_whole_of(texture, …)`.
   - Registered in `vulkan_command_recorder/mod.rs`.
   - `command_recorder_barriers_and_layout_transitions.rs`: record_image_barrier and record_buffer_barrier now go through record_barrier_batch, so it is the single barrier path. The external-queue release is unchanged.
   - `command_recorder_clears.rs`: split into refuse_a_clear_it_cannot_record, record_the_clear, and pub(crate) `record_clear_of_a_texture_in_the_transfer_destination_layout` (no barrier). The old wide wrapper calls them.
   - `command_recorder_mip_chain.rs`: the old fn = refusal + entry batch (still ALL_COMMANDS, the old behavior) + private `record_mip_chain_blits_between_its_levels` + two rest barriers. The new rest step handles the last level left in TRANSFER_DST. The barrier-free body leaves levels 0..n-2 in TRANSFER_SRC and n-1 in TRANSFER_DST; the compiler models exactly that after-state.
   - `kernels/vulkan_graphics_kernel/offscreen_drawing.rs`: record_resolved_offscreen_pass is split into entry barriers + `record_the_rendering_scope` + `draw_over_the_whole_extent`.
   - Deliberately left out until commit 3, where it gets a caller (otherwise dead code): the pub(crate) `record_offscreen_pass_after_its_barriers` and the recorder's `record_offscreen_graphics_pass_after_its_barriers`. The full text of both is in scratch `offscreen_drawing.rs.with-after-barriers`; the recorder method is easy to rewrite from it.
3. **PassRecorder driven by the plan, I1, TAT-1186: not started (design notes below).**
4–8. Not started.

## Scratch files (~/worktrees/scratch/tat-1095/)
- `design.md`: the accepted design. Two base-move notes are appended at the end.
- `build.sh <log-name> <cargo args>`: runs one cargo job under the GPU lock, niced, 4 jobs, logging to ~/worktrees/logs/tat-1095-<name>.log.
- `*.orig`: pristine copies of the files commit 2 edits, kept for revert proofs.
- `commit2-command_recorder_barrier_batches.rs`: an early copy of the batch file, now superseded by the one in the tree.
- `offscreen_drawing.rs.with-after-barriers`: the version that has the after-barrier raster entry.

## Last run
- `~/worktrees/logs/tat-1095-check-1.log` (14:38): `cargo test -p streamlib-engine --lib --no-run` failed early in streamlib-vulkan-video's build.rs because the Slang library was missing. That happened before any engine code compiled.
- Fix: the libraries are now copied from the main checkout's target/slang_compiler (the same pinned 2026.12) into `~/worktrees/tat-1095/target/slang_compiler/`. Don't run `scripts/stage_slang_compiler_libraries.sh`: it builds Slang in docker. I stopped my run of it and removed its partial cache.
- The retry (`check-2`) never ran: the CI runner was in "stress" benchmarks from about 14:20 through 14:57, and I stopped the waiting script for this handoff. No check-2 log exists.

## Next three steps
1. Run `~/worktrees/scratch/tat-1095/build.sh check-2 cargo test -p streamlib-engine --lib --no-run -j4 --locked` and fix compile errors. Expect import paths, ImageAspect / StagesAndAccesses imports in the tests, the `u32::try_from` / `PassIndex::new` dead_code expectations in dependency_edges.rs, and `Range::len` on u32 ranges in record_barrier_batch. Then run the render_graph_compile tests with nextest (`-E 'test(render_graph_compile)'`) and fix the golden expectations after checking each against the reference.
2. Commit 1 holds only the commit-1 files listed above; commit 2 holds the recorder and offscreen files. Gate each commit separately (fmt, both clippy runs, check-all-source-gates, structure lints, the processor grep). Run revert proofs for the new tests: break barrier_before (for example, drop the reads from src) and watch the reference test go red. Restore from a file copy.
3. Commit 3 (design notes):
   - Add `accesses: Vec<LoweredAccess {resource: BoundResource, kind: GraphAccessKind, shader_stages, levels, layers}>` to LoweredPassNamed, built in lower_the_pass_list from the declarations. Make `from_a_pass_list::kind_of_the_access` pub(crate). Copy accesses on textures cover the whole image, because `record_copy_image_to_image_in_transfer_layouts` copies every level and layer.
   - Keep `LoweredPass::ExportsLeftForTheirReaders` as the list's last element, so the 8 callers of lower_the_pass_list don't change. The recorder turns it into `AfterTheGraph::LeftForLaterReaders` for those registrations. Every written buffer is LeftForLaterReaders; it closes on `where_a_later_reader_reads_a_buffer`, never ALL_COMMANDS.
   - I1: replace `TextureRegistrationInner.current_layout: AtomicI32` with a lock holding a SubresourceState (reads included, so a WAR against the previous submission is ordered).
     - Keep `current_layout()`, `layout_a_reader_barriers_from()` and `update_layout()`.
     - `update_layout(l)` stores `visible_to_every_later_command(l)`: the legacy writers close with wide barriers.
     - The graph exit stores `states_left`.
   - The graph entry state = registration state, with macOS UNDEFINED read as GENERAL via `layout_a_reader_barriers_from`, uniformly.
   - PassRecorder:
     - key its maps by raw image;
     - replace `layout_each_image_landed_in` / `found_before_the_recording` with state maps, and `found_each_image_as_it_is_now` with state equality (keep 340702e21's Recorded-only early returns in pass_lists_submitted_together.rs);
     - per pass: `record_barrier_batch(barriers_before[i])`, then the barrier-free body: the clear above, the mip blits made pub(crate), copies through `record_copy_*` in transfer layouts, compute via `record_staged_dispatch`, raster via the after-barrier entry with Keep→`Keep{COLOR_ATTACHMENT}`, a one-level clear→ClearTo, a chain or cube→`ClearLevelTo`;
     - then the closing batch, then publish `states_left`.
   - Delete the old wide barrier code in pass_recording.rs; drop the old wide clear wrapper once nothing calls it.
   - TAT-1186 numbers: quiet-box speed before/after against origin/main in the same session.

## Decisions beyond design.md
- `PlannedBarrierBatch` etc. live in the RHI as `BarrierBatch` / `ImageBarrierOfABatch` / `BufferBarrierOfABatch` / `StagesAndAccesses` / `ImageAspect`, so the RHI doesn't depend on the compiler.
- The `ReadByTheHost` variant is dropped. A written buffer left for later readers closes with dst = VERTEX_INPUT|VS|FS|CS|ALL_TRANSFER|HOST and the matching read accesses, and the next graph enters it as VisibleToEveryLaterCommand (buffers have no registration to carry state).
- Commit 2 has no dead code: the old wide helpers are rebuilt on the batch path and the barrier-free bodies. The after-barrier raster entry moves to commit 3.
- Image barriers through record_image_barrier now name explicit level and layer counts and still COLOR only (unchanged behavior). Buffer barriers use WHOLE_SIZE.
- The compiler tracks state per subresource. Mixed layouts within an image (a drawn level of a chain, a fill) are unified at close for KeptAsLeft images, so the registration keeps one state per image.

## Open risks
- None of the new code has compiled. The golden expectations are unverified.
- The reference checker's availability and visibility model is simplified (chained barriers make no write available; visibility pairs are coarse). It could reject plans that are actually sound; a wrongly accepted plan is less likely. Sync validation on the 3090 lane is the real check.
- The I1 assumption that every `update_layout` writer leaves its writes visible to every later command needs a review per writer (the list is in the summary of design.md / the earlier transcript).
- macOS: using `layout_a_reader_barriers_from` for every entry changes how a never-written IOSurface enters a compute binding (it keeps its contents instead of being discarded). This is for TAT-1172's Mac pass. Check which `.github/workflows` jobs run on macOS for these paths; this has not been checked yet.
- The coordinator's SDK and wire note: `register_texture_with_layout` / `update_texture_registration_layout` are not exposed to the SDK or the wire. The only outside caller is `packages/test-fixtures/nodes/escalate_smoke_test_node.rs:47`.
- The runner's stress benchmarks block heavy jobs for long stretches; plan for the waits.
