# TAT-1091 step 6b follow-up: CodeRabbit 4940531190 (claim on an imported tensor)

## Verdict: real. Confirmed by a test that fails on 6b as merged.

### What I traced (6b, `58482a48a` = the tree of origin/main `29d91d0c2`)
1. **What a claim holds.** `GpuContext::claim_surface_against_producer_reuse` (`surface_claimed_against_producer_reuse.rs:48`) takes a share of the frame's backing before it checks the generation (`refuse_a_retired_frame_id`). It keeps that share in `SurfaceClaimedAgainstProducerReuse` until the claim is dropped. For a tick, that is when its submission completes, since the claim rides in `WhatAPassListReads`.
2. **Where the share comes from.** It comes from `same_process_backing_of_surface` (`surface_backing_resolution.rs:137-147`), which consults only:
   - `pooled_backing_held_in_this_process`, which reads `pixel_buffer_pool_manager.get_from_cache`;
   - `producer_registered_texture_for_surface_id`, the texture cache.

   So the share is:
   - **Texture frame:** the `TextureRegistration`.
   - **Pixel-buffer frame:** the pooled `PixelBuffer`.
   - **Tensor storage buffer:** `None`. It lives only in the parent-wide buffer map (`buffer_registrations`), which this lookup never reads, so the claim holds nothing.
3. **When the producer reuses a slot.** A helper's node output pool decides a slot is free by the pooled resource's strong count (`node_output_pools_of_one_helper.rs:84-96`). For a storage buffer that is `RegisteredHandle::Buffer { buffer } => buffer.strong_count()`, compared against `strong_count_with_no_holder`, measured once the parent-wide map's clone is counted. A tensor claim adds nothing to that count, so the pool sees no holder, and `hand_off_node_output_frame` can rehand the slot at the next generation.
4. **The window.**
   - It opens when `tick_of_the_delta` claims the import (`imported_frame_claimed`).
   - It closes when the binding clones the `Buffer` into the pass list (`resolve_buffer_from_the_parent_wide_map_by_surface_id`, `texture_registration.rs:175-189`, run while declaring the pass). From then the bound clone keeps the count up until the submission completes.
   - A producer on another worker that acquires within the window gets the claimed slot.
5. **What happens then:**
   - **Late refusal:** the rehand lands before the binding's `refuse_a_retired_frame_id`, so the tick is refused at binding.
   - **Wrong frame bound:** the rehand lands between that check and the map lookup and clone, so the tick binds the slot's buffer while it holds the next generation's contents.

   This is exactly the claim.

### The test that confirms it
`graphics/tests/a_retained_program_s_imported_storage_buffer_tests.rs::a_claimed_tensor_frame_s_slot_is_not_rehanded_to_its_producer` (GPU, rig):
- Steps:
  1. Publish a points tensor frame in node output pool `points` (rotation depth 1).
  2. Claim it with `claim_surface_against_producer_reuse`, as a tick does.
  3. Acquire the next frame from that pool, as the producer does.
- **Red on `58482a48a`, with no fix:** `the producer is handed the claimed slot again, at generation 2`.

## The fix (`08b50e82d`, branch `tat-1091-step6b-fix`, on origin/main `29d91d0c2`)
- **The claim's share now also covers tensors.** Where `same_process_backing_of_surface` finds nothing, the claim shares the buffer the parent-wide map holds for the frame's slot, as `ResolvedSurfaceBacking::StorageBuffer`.
  - It is taken before the generation check, like the other backings, and held with the claim until the submission completes.
  - The pool counts it as a holder, as it counts a binding's clone.
- **One new accessor:** `buffer_of_the_slot_in_the_parent_wide_map`, an unchecked lookup by slot. `resolve_buffer_from_the_parent_wide_map_by_surface_id` now uses it after its generation check, so there is one lookup.
- **Why the export path is untouched:** `same_process_backing_of_surface` itself is unchanged, so the device export source (`resolve_device_export_source`) behaves as before. It already resolves a tensor from the map with its generation checked, and folding an unchecked lookup into the shared function would have dropped that check.
- Not a parallel system: the share type and the claim are the existing ones.
- **Size:** production +26/−7 (`texture_registration.rs`, `surface_claimed_against_producer_reuse.rs`); test +82/−1.

## 6c's face-point path: covered by this engine fix, with no 6c change
Read at `2b9fec472` (branch `tat-1091-step6`) with `git grep` from my worktree only; I didn't touch `t1091s6c`.
1. **Producer:** Face Landmarks acquires its points tensor from node output pool `face_points` (`packages/tatolab-ai/python/tatolab/ai/face_landmarks.py:181`, `acquire_storage_buffer_from_node_output_pool`). The engine registers that slot in the parent-wide buffer map (`acquisition/mod.rs:327`, `register_tensor_buffer_in_the_parent_wide_map`): the map the fixed claim now shares from.
2. **Import:** Scene Render declares the points as a `"storage_buffer"` import (`scene_render_face_points.py:31`). Each frame it hands the held `TensorGpuAttribute` to `frame.import_frame` (`scene_render_frame_program.py:451`, through `frames_imported()` at `scene_render_face_points.py:98`).
3. **Claim:** the tick claims that frame in `imported_frame_claimed` (`frame_programs_of_one_helper.rs:809`), which calls `claim_surface_against_producer_reuse` (`:835`). That is the function this fix changes.

## Red and green, rerun on `08b50e82d` in this worktree
Test: `a_claimed_tensor_frame_s_slot_is_not_rehanded_to_its_producer` (GPU, rig, sync validation).
- **Red,** with the claim's storage-buffer share removed (the `.or_else(... buffer_of_the_slot_in_the_parent_wide_map ...)` cut out): `the producer is handed the claimed slot again, at generation 2`.
- **Green** with it in place.
- **The same red on 6b as merged,** before any fix: `58482a48a` in the old worktree, with the same message.

## Size (`08b50e82d` against origin/main `29d91d0c2`)
- **Production: +26/−7.**
  - `gpu_context/texture_registration.rs` +15/−4;
  - `surfaces_and_their_stores/surface_claimed_against_producer_reuse.rs` +11/−3.
- **Test: +82/−1** in `graphics/tests/a_retained_program_s_imported_storage_buffer_tests.rs`.

## Gates on `08b50e82d` (pasted)
- Every GPU and runtime step waited until no `cargo-nextest`, `stress-benchmar` or `xtask` was running.
- My rig run started with the rig free. A `cargo-nextest` from `t1091s6c` started after it, so the two runs overlapped for a while.
```
commit=08b50e82d
fmt=0
clippy1=0
clippy2=0
----- check-all-source-gates -----
 INFO PASS  check-boundaries
 INFO PASS  check-vendored-trees
 INFO PASS  check-module-host-table-surface
 INFO PASS  generate-module-host-table-c-header --check
 INFO PASS  check-workspace-version-pins
 INFO PASS  check-no-tatolab-namespace-package-init
 INFO PASS  check-graph-document-node-types
 INFO PASS  check-american-spelling
 INFO all 8 source-walking gates passed
gates=0
----- run-structure-lints -----
PASS  ast-grep sees every tracked source
PASS  ast-grep rules
PASS bounded-apt-install-step-without-timeout  ...........
PASS no-iceoryx2-global-config  .....
PASS no-ash  ..........
PASS no-directory-made-beside-a-listener-bind  ........
PASS no-todo-macro  ........
PASS no-escalate-in-lifecycle  ..............
PASS no-unbounded-cstr-from-ptr  .........
PASS no-engine-bridge-reach-in-packages  ...........
PASS no-inheritable-descriptor  ......................
PASS no-device-api-version-read  ...........
PASS no-iceoryx2-node-outside-the-domain-constructor  ..
PASS no-print-macro  .................
PASS no-unbounded-apt-install-in-ci-shell  ......
PASS no-print-in-python  ..............
PASS no-streamlib-engine-outside-the-engine  ......
PASS no-plain-temporary-directory-beside-a-listener-bind  .............
PASS no-wall-clock-read-in-python  ...............
PASS no-vulkanalia-outside-the-rhi  ........
PASS no-wall-clock-read  ................
PASS no-raw-device-wait-idle  ............
PASS no-iceoryx2-node-outside-the-engine-owned-domain  .......
PASS no-streamlib-top-level-shortcut  ......................
PASS no-unbounded-apt-install-in-ci  .................
PASS no-privileged-vulkan-call-outside-the-rhi  ........
PASS no-table-in-doc-comment  ...............
PASS no-unwrap  .................
PASS no-publish-subscribe-service-outside-the-engine-wrapper  ........
PASS no-example-or-usage-section-in-doc-comment  .................
PASS  ast-grep rule tests
PASS  scripts/test_check_ast_grep_suppressions.py
PASS  scripts/test_check_ast_grep_required_matches.py
PASS  scripts/ci/test_check_in_tree_projects_node_code.py
PASS  scripts/ci/test_check_hardware_test_skip_lines.py
PASS  ast-grep suppressions
PASS  ast-grep required matches
PASS  file size
PASS  module files
PASS  workspace lint table
structure=0
----- GPU filter, rig -----
rig=100
        FAIL [   0.021s] (854/977) streamlib-engine iceoryx2::node::domain_and_reclaim_tests::two_domains_sharing_a_prefix_never_share_a_channel
        FAIL [   0.029s] (856/977) streamlib-engine iceoryx2::node::domain_and_reclaim_tests::two_test_process_domains_share_neither_files_nor_shared_memory
error: test run failed
----- GPU filter, lavapipe -----
lvp=100
        FAIL [   0.009s] (855/977) streamlib-engine iceoryx2::node::domain_and_reclaim_tests::two_test_process_domains_share_neither_files_nor_shared_memory
        FAIL [   0.034s] (854/977) streamlib-engine iceoryx2::node::domain_and_reclaim_tests::two_domains_sharing_a_prefix_never_share_a_channel
error: test run failed
build=0
----- test_frame_program.py rig -----
test_frame_program.py::test_a_hundred_frames_send_nothing_on_the_nodes_socket_after_the_first_and_each_draws PASSED [ 16%]
test_frame_program.py::test_a_declaration_the_engine_refuses_raises_in_the_node_naming_why PASSED [ 33%]
test_frame_program.py::test_a_render_area_following_the_extent_draws_after_a_resize_and_after_a_declaration_again PASSED [ 50%]
test_frame_program.py::test_a_frame_an_upstream_node_published_is_imported_and_drawn_each_frame PASSED [ 66%]
test_frame_program.py::test_a_previous_view_reads_its_fallback_until_written_and_again_once_reset PASSED [ 83%]
test_frame_program.py::test_a_frame_draws_what_torch_wrote_on_the_cuda_device_just_before_it PASSED [100%]
============================== 6 passed in 28.28s ==============================
----- test_frame_program.py lavapipe -----
test_frame_program.py::test_a_hundred_frames_send_nothing_on_the_nodes_socket_after_the_first_and_each_draws PASSED [ 16%]
test_frame_program.py::test_a_declaration_the_engine_refuses_raises_in_the_node_naming_why PASSED [ 33%]
test_frame_program.py::test_a_render_area_following_the_extent_draws_after_a_resize_and_after_a_declaration_again PASSED [ 50%]
test_frame_program.py::test_a_frame_an_upstream_node_published_is_imported_and_drawn_each_frame PASSED [ 66%]
test_frame_program.py::test_a_previous_view_reads_its_fallback_until_written_and_again_once_reset PASSED [ 83%]
test_frame_program.py::test_a_frame_draws_what_torch_wrote_on_the_cuda_device_just_before_it PASSED [100%]
============================== 6 passed in 23.12s ==============================
ALL-DONE
```

### The two iceoryx2 failures on both devices come from the TMPDIR rule, not from this change
- **The failing tests:** `iceoryx2::node::domain_and_reclaim_tests::two_domains_sharing_a_prefix_never_share_a_channel` and `…::two_test_process_domains_share_neither_files_nor_shared_memory`.
- **Why they fail:** on Linux they build their iceoryx2 domain root under `TMPDIR` (`domain_root_parent_within_the_socket_path_budget`, `domain_and_reclaim_tests.rs:64`). The root plus its 16-byte prefix must fit the 63 bytes a Unix socket path allows. The engine refused: `the iceoryx2 domain root ~/worktrees/t6bf/.tmp32rCeo/iox2 with prefix sl1000t3723813_ takes 69 bytes, past the 63-byte budget a Unix socket path leaves them; set XDG_RUNTIME_DIR to a shorter directory`.
- **Why I didn't fix the path:** these tests need a `TMPDIR` of about 28 characters or fewer. No path under `~/worktrees/` fits: `~/worktrees/x` alone is 35. Per your rule I did not work around it with `/tmp` or a link elsewhere in `~`.
- **Evidence it's the path:** both tests passed in every earlier round, with `TMPDIR` a link at `~/t6bf`, and this change doesn't touch iceoryx2.
- **What remains:** the other 975 tests passed on each device.

## Where tools wrote outside `~/worktrees`
These are reported rather than worked around:
- **`tests/project-on-runtime` conftest:** each runtime test's machine root goes under `/tmp` (`SHORT_TEMPORARY_DIRECTORY = Path("/tmp")`), whatever `TMPDIR` says, so `test_frame_program.py` wrote there. It cleans up after each test.
- **`scripts/stage_linux_bundled_vulkan_driver.sh`:** it builds inside a manylinux docker container (`docker run --rm`). The `/tmp/tmp.*` paths in its log are the container's own `/tmp`, gone with the container. Its host-side scratch honored `TMPDIR` under `~/worktrees`.
- **The session harness:** it keeps background-command output under `/tmp/claude-1000/…`, outside my control. My own logs and scripts are under the worktree's `target/tmp`.

## Status
- **Branch:** `tat-1091-step6b-fix` at `08b50e82d`, on origin/main `29d91d0c2`. Not pushed.
- **Nothing uncommitted** beyond the commit.
- **Caches:** staged fresh in this worktree with the two scripts you named (`target/slang_compiler`, `target/bundled_vulkan_driver`).
- **Cleanup:** I removed `target/tmp`, the `~/worktrees/t6bf` link and the runtime-suite `.venv` afterwards. The caches and build output stay.
