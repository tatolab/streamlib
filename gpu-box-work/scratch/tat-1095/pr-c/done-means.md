# TAT-1095 "Done means", checked against the tree

Read at 7c7c9f709 (part C), which is d900b8689 plus the shader heuristic test. The full engine library passes on d900b8689 on the coordinator's machine (lavapipe, layer 1.3.275: 3,836 passed, 75 skipped, none failed; not known whether synchronization validation was on), with clippy, fmt, spelling and the source gates; the heuristic test is not compiled yet. Anything that needs a run on part C is marked "to run". Paths are under `runtime/streamlib-engine/src/`; G = `core/context/gpu_context`, RG = `G/render_graph_compile`, REC = `vulkan/rhi/command_recording_and_sync/vulkan_command_recorder`, ESC = `core/compiler/compiler_ops/subprocess_escalate`.

## Not met, or met with a limit
1. **Queue family in the tracked state: not met.** `SubresourceState` (RG/subresource_states.rs) holds layout, last write, what the write is visible to, and the reads since. It has no queue family, and every barrier of the graph names `QUEUE_FAMILY_IGNORED` (REC/command_recorder_barrier_batches.rs). Left out on purpose: every pass runs on one queue, so the field would hold one value that nothing reads. The line has moved to TAT-1097, which adds the second queue.
2. **Gains on MoltenVK: not measured.** Needs a Mac, and nothing of this issue has run on one. TAT-1097 covers it, so it does not hold TAT-1095 open. Part C is measured on the 3090 only.
3. **Sync validation and the stepped pictures on part C: to run.** Part B passed both.
4. **The shader heuristic is proven on by a new test, still to run.** Details under "shader heuristic" below.

## Top list
| Line | State | Where |
|---|---|---|
| No `ALL_COMMANDS` source scope in the graph path | Met for barriers | See the list below. No file of RG, G/pass_recording, G/pass_lowering or G/render_graph_of_the_lowered_passes.rs names `ALL_COMMANDS`. An image or buffer left by work outside the graph enters as `VisibleToEveryLaterCommand`, and its barrier waits in the reader's own stages. Tested too: the reference checker (`run_the_barriers`) fails any planned barrier naming `ALL_COMMANDS`, `ALL_GRAPHICS` or the `MEMORY_*` accesses on either side, over every random graph. |
| `draw_graphics_kernel_batch` and `dispatch_compute_kernel_batch` no longer record on their own; old record functions deleted | Met | `draw_graphics_kernel_batch` is gone from the tree. `dispatch_compute_kernel_batch` (G/compute_dispatch_batches.rs) lowers to one pass list and submits through `submit_the_lowered_passes`. `offscreen_render` and `LoweredPass::ExportsLeftForTheirReaders` are gone too. What remains outside a list is `record_an_offscreen_draw` (REC/command_recorder_offscreen_draw.rs), used by the offscreen compositor and tests. |
| One node's refused pass leaves the others' pictures correct | Tests written, to run on C | `a_member_the_compile_refuses_leaves_the_others_picture_as_they_drew_it` (ESC/graphics/tests), refused by the compile; `a_list_refused_at_the_joint_submit_leaves_the_others_picture_as_it_drew_it` (G/a_pass_list_waits_for_the_list_before_it_tests.rs), refused at the joint submit |
| Sync validation clean; stepped picture hashes unchanged | To run on C | Part B: 0 findings here (layer 1.4.341) on the 3090 and on lavapipe, hashes unchanged on both. Its first lavapipe run had one failure, TAT-1189. A second one, on the coordinator's machine with layer 1.3.275, had 10: 9 hazards that main gives there too, likely cause not confirmed, and 1 message the layer calls its own bug. |

## From the Dec 11 findings
| Line | State | Where |
|---|---|---|
| The compiler is a pure module with no `vk::Device` | Met | RG names no `vk::`, `vulkanalia` or device type. From the RHI it takes plain data only (stages, accesses, barrier batches). In: `RenderGraphOfOneCompile`. Out: `CompiledRenderGraph` with `order`, `barriers_before`, `closing_barriers`, `states_left`. |
| State per subresource: layout, last-write stage and access, accumulated reads | Met | RG/subresource_states.rs, kept per layer and level by RG/kept_for_each_subresource.rs. Between submissions a registration holds one state for the whole image, so the graph closes each image in one layout. |
| ... and queue family | **Not met** | Item 1 above |
| One `cmd_pipeline_barrier2` per pass boundary, through a batched entry point; no split barriers | Met | `record_barrier_batch` makes one call for a batch and none for an empty one. `PlannedPassList::record` (G/pass_recording/mod.rs) gives each pass or rendering scope one batch, and one more closes the graph. No `cmd_set_event` or `cmd_wait_events` in the tree. Two limits: a mip-chain fill has its own barrier between levels, inside the one pass; and two lists of one submission meet at one list's closing batch and the next one's first. |
| Load and store ops derived from the graph | Met | RG/state_of_each_resource.rs, RG/what_is_read_after.rs; `a_target_whose_contents_do_not_matter_is_neither_loaded_nor_cleared`, `a_target_is_stored_where_something_reads_it_after`, `a_scope_stores_what_is_read_after_its_last_draw` |
| Consecutive passes with identical attachments share one `cmd_begin_rendering` | Met | RG/rendering_scopes.rs, `record_a_rendering_scope`; `draws_over_one_target_share_a_scope_behind_one_barrier`. Within one list only. |
| The registration's layout written only at graph exit | Met for the graph | The graph writes it only in `publish_the_states_it_leaves` (G/pass_list_planned.rs), called once the queue took the submission, from G/pass_list_submission.rs and G/pass_lists_submitted_together.rs. It is a `TextureAccessLeft` behind a mutex now, not an atomic. Work outside the graph (uploads, color conversions, exports, ray tracing) still writes it for its own submissions. |
| Golden barrier lists per topology | Met | RG/tests/golden_barrier_list_tests.rs (13 tests), and Scene Render's own graph in scene_render_graph_tests.rs |
| A reference checker replaying the plan on a naive model | Met | RG/tests/reference_checker.rs, contents_checker.rs |
| Property test: any valid order gives the same result | Met | RG/tests/every_topological_order_tests.rs: `every_order_a_random_graph_allows_compiles_to_barriers_the_reference_finds_sound` for the barriers, `draws_moved_up_and_passes_culled_leave_the_rest_reading_what_they_read_as_declared` for the contents |
| Lavapipe sync validation, shader heuristic on, zero findings | To run on C | See below |
| Compile cached per (topology, descriptors, culled set); per frame only images are patched | Met, for retained programs | RG/compiles_kept.rs, up to 16 compiles a program. The key also holds the state each image enters in, so a rotating surface settles into a few compiles. `rename_into` puts this frame's images into the kept barriers. One-shot lists and `dispatch_compute_kernel_batch` keep none and compile each time. |
| A counter shows zero recompiles for an unchanged topology | Met | `GpuContext::render_graph_compile_count` and `render_graph_compiles_reused_count`; `ticks_of_an_unchanged_topology_share_one_compile` asserts 0 compiled and 30 reused over 30 ticks |
| A merged submission keeps no blocking wait per node | Met for the submission | `submit_the_pass_lists_prepared_together` waits on nothing the GPU runs. Afterwards a node's own tick still waits for its own list in the cases under "When a node's own tick still waits" below. |

## When a node's own tick still waits
The node waits for its own list, before it is answered, where:
  1. It binds a tensor that something outside the engine may write while the list runs, such as one a helper holds a writable view of.
  2. It copies out of a pixel buffer whose memory was handed out as a raw handle, so it too may be written meanwhile.
  3. It is a tick of a retained program and copies out of any pixel buffer. The tick's answer cannot name the buffer, so its helper would not know to wait before writing it again.
  4. It is a tick of a retained program and may write a tensor that carries a completion. The answer cannot name the value that completion reaches, so a reader would not know what to wait for.

These are decided in ESC/pass_lists/linux_and_macos.rs. `hand_off_the_pass_list` (G/pass_lists_in_flight/mod.rs) then adds its own: a list also waits where it writes something whose readers cannot be told when it is done. That is a texture another process may import with no completion timeline, a texture handed out as a raw handle, a pixel buffer a copy fills, or a storage buffer with no completion timeline that a dispatch writes (or that a draw may write, where another process may import it).

## Shader heuristic
`STREAMLIB_VULKAN_SYNC_VALIDATION=1` turns on `syncval_shader_accesses_heuristic` with synchronization validation (vulkan/rhi/device/vulkan_validation_messenger.rs). Both of CI's GPU sync validation steps set that variable. The layer installed here (1.4.341) lists the setting. `a_dispatch_reading_what_another_wrote_with_no_barrier_between_is_reported_under_synchronization_validation` (vulkan_validation_messenger.rs) records two dispatches, one writing a storage buffer and the next reading it, with no barrier between them, and requires SYNC-HAZARD-READ-AFTER-WRITE. It fails if a layer lacks the setting, where the engine only logs a warning. It runs in the CI profile that raises errors on purpose, without abort-on-error. To run, with its revert (the heuristic switched off).

## Measured gains
NVIDIA 3090, part B against main: GPU time 10.43 to 8.62 ms (cubes) and 7.19 to 5.78 ms (orbit). Two scenes was slower in whole-frame time. Figures and rounds are in part B's speed-results.txt. Part C against part B: to run. MoltenVK: not measured, covered by TAT-1097.

## Every `ALL_COMMANDS` left outside tests, and why it is not a graph barrier's source
On the graph's path, but not a barrier:
- `timeline_submit_infos.rs:23`, `vulkan_queue_submission_completion.rs:189`: the stage of semaphore waits and signals in the submission. A signal at every stage is what makes the value mean "all of it is done".
- REC/`command_recorder_gpu_timing.rs:127,148`: the stage a timestamp is written at.
- `vulkan_pipeline_flags.rs:25`: the constant itself.

Barrier sources, recorded outside the graph:
- REC/`command_recorder_offscreen_draw.rs:19`: a draw on its own. Compositor and tests.
- REC/`command_recorder_mip_chain.rs:127,145`: `record_mip_chain_from_its_first_level`, called by tests only. The graph's fill uses `record_mip_chain_fill_behind_its_barriers`.
- REC/`rhi_command_recorder_handle.rs:243,275,318,350`: transfer helpers, used by surface export staging and frame conversion.
- REC/`command_recorder_barriers_and_layout_transitions.rs:79`, `ownership_transfer_and_uploads.rs:323`: handing an image to another process.
- ESC/`surface_bound_kernel_binding.rs:621`: storage buffers of a ray trace, which is no pass of the graph.
- `surface_color_conversion/`: `mod.rs:288,310`, `adopted_nv12_iosurface_conversion_recording.rs:162`, `yuyv_pixel_buffer_conversion_recording.rs:124`.
- `rgba_or_bgra_image_frame_to_pooled_rgba_conversion_stage.rs:345,357`, `rgba_or_bgra_image_to_rgba_image_conversion.rs:132`, `vulkan_offscreen_compositor.rs:208`, `vulkan_tone_mapper.rs:160,169`.
- `device_local_buffer_creation_and_gpu_side_writes.rs:228`: a buffer filled on its own.
- `vulkan_texture_readback/mod.rs:531`: readback.

Destinations or semaphore stages only, outside the graph: `surface_color_conversion/mod.rs:352`, `rgba_texture_conversion_recording.rs:126`, `yuyv_pixel_buffer_conversion_recording.rs:141`, `vulkan_tone_mapper.rs:187,196`, REC/`command_recorder_mip_chain.rs:128,171`, REC/`rhi_command_recorder_handle.rs:254,286,366`, REC/`command_recorder_dispatch_and_submission.rs:325`, `vulkan_command_buffer.rs:189,253`, `ownership_transfer_and_uploads.rs:239,402`, `ray_tracing_kernel_trace_recording.rs:136`, `vulkan_blitter.rs:124`, `texture_accessors_layout_and_views.rs:288`, `vulkan_texture_readback/mod.rs:588`.

In test modules of files that also hold engine code: `vulkan_queue_submission_completion.rs:428,435`, `vulkan_offscreen_compositor.rs:466`, `vulkan_tone_mapper.rs:340,397`, `vulkan_host_mapping_read_by_gpu.rs:273,284`.

Other crates (the consumer RHI, the video encoder and decoder, the cpu-readback, CUDA and Vulkan adapters) use it in their own command buffers. None records a graph pass.

## The description above "Done means"
- "Orders passes across nodes": whole lists are ordered across nodes (RG/order_of_the_lists.rs). Passes of two nodes are never interleaved.
- "Culls passes whose outputs nobody reads": within one node's list. An export counts as read, so a node whose export no other node uses still draws it.
- "As few submissions as it can": one for a compile's lists. A list with no free descriptor slot, or prepared on another context's lock, goes after it on its own (TAT-1182).
