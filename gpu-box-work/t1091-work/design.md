# TAT-1091 design (from the design pass, decisions settled)

Worktree ~/tat-1029/t1091, branch tat-1091-frame-programs, on TAT-1090 step 5 (84e2aa74f).
E = runtime/streamlib-engine/src/core/compiler/compiler_ops/ ; W = sdk/streamlib-python-wheel/src/

## Today's per-frame path
SDK `with gpu.pass_list()` (W/python_node_context/pass_list.rs) -> PyDicts, hex push constants
(W/python_node_context/graphics_draws.rs:205) -> run_passes (W/python_helper_process_pixel_exchange/gpu_kernels.rs:514)
-> JSON over the bridge socket -> parent reader -> escalate worker -> handle_run_passes
(E/subprocess_escalate/pass_lists/linux_and_macos.rs:50) -> run_the_pass_list :162:
harvest completions :168, admit against the budget :171, resolve resources every frame :193
(pass_lists/resources_of_a_list.rs:186, export slot pick via hand_off_node_output_frame, transients/histories via
held_for_the_pass_lists), re-resolve every pass (declare_one_graphics_draw graphics/linux_and_macos.rs:349 with hex
decode, kernel lookup, binding plan, geometry checks, targets; declare_one_dispatch compute/linux_and_macos.rs:329;
copy :411; mip fill :447), lower (core/context/gpu_context/pass_lowering/mod.rs:508, push constants/uniforms staged
:666-672), submit (pass_lists_in_flight.rs:372, fresh command buffer per submit), flip histories :309, publish
layouts :316, exported frames :361, hand off at submit :334 or wait :336. GPU times ride the next reply
(pass_lists_of_one_helper.rs:176).
Scene Render: 3 ring acquires (scene_render.py:883-885) + 1 run_passes = 4 socket round trips/frame.

## Decisions
1. Extent is a delta for transients/exports declared with an `of_the_extent` rule; only `fixed` shapes re-declare.
   Done #3 covers both a re-declare after a resize and an extent-delta resize.
2. Explicit program API (gpu.frame_program(name)), not auto-diffing pass_list().
3. The helper waits for each tick's answer on the shm event (keeps the budget raise at scope exit and exported() immediate).
4. Arena 16 KiB; a declaration whose per-frame values overflow it is refused naming the slot.
5. Program bodies in EscalateHandleRegistry (E/subprocess_escalate/handle_lifecycle/mod.rs:181, beside
   pass_lists_of_the_helper); epoch counter in WhatAHelperPlacedNodeReaches (E/subprocess_escalate/port_stream_facts.rs:31),
   which outlives a respawn. Identity = (stream/project, node, program name).
6. Add a parent lookup (pool uuid, slot) -> registration beside the claim table.
7. Name everything `frame_program` (program alone collides with shader_node_island_program).
8. macOS: helper-side import cache per (pool, slot, lease) — step 5 or follow-up.
Push constants: re-record every tick (already a fresh command buffer per submit); no per-frame UBO.
One path: the immediate pass_list() is a declaration with no program name = resolve + one tick, nothing retained.

## Steps (each its own PR, green alone)
1. Split resolve from run; generations (no wire change). run_the_pass_list -> resolve_a_pass_list ->
   FrameProgramResolved, then run_one_tick. Split declare_one_graphics_draw / declare_one_dispatch into once and
   per-tick parts. Holder generation on HeldForThePassListsOfOneNode (bumped per (re)allocation), geometry refill
   generation, history "written" tracking. run_passes = resolve + one tick.
2. Wire: run_passes -> declare_frame_program, one-shot only (optional program, slots, enable bits, selectors,
   extent rules, history fallbacks). SDK mirrors.
3. Retention, epoch, stale refusal, delta types in runtime/streamlib-ipc-types/src/frame_program_delta/ (re-exported
   by runtime/streamlib-engine/src/iceoryx2/payload.rs); FrameProgramDelta (64 B header: program_id u64, epoch u32,
   layout_version u32, tick u64, frame_number u64, extent [u32;2], arena_bytes_used u32, flags u32,
   pass_enabled [u64;2]; history_reset u64; imported [ {pool [u8;16], slot u32, pad, generation u64}; 16 ];
   arena [u8; 16384]) and FrameProgramTickAnswered (outcome code, refused pass/subject, current epoch,
   exported [{export_index, body [u8;40]}; 8], gpu_times [{tick, pass u16, gpu_ns}; 64] + count/lost, cpu timings).
   run_a_frame_program_tick in-process; pending epoch installed at the first delta carrying it.
4. Transport: per-node iceoryx2 delta + answer pub-sub with events (pattern: iceoryx2/project_clock_board.rs,
   helper_process_loss_count_board), a `br-frm` worker next to spawn_the_native_escalate_worker
   (E/subprocess_bridge/subprocess_bridge_reader_and_escalate_workers.rs:390), wheel
   W/helper_process_frame_program_channel.rs.
5. SDK gpu.frame_program(name): declare() scope reusing PassList builders, per-frame `with program.frame() as f`,
   exported(ring), async gpu_times; stubs; parent per-helper bytes-read counter; Done #1 (100 frames, zero JSON
   after the first), Done #2 (refused declaration raises at declare), Done #3 end to end.
6. Scene Render on a program: toggles -> enable bits, bloom/light (scene_render.py ~913) and card-light/HDR
   (scene_render_frame_passes.py:366) fallbacks -> selectors, 3 rings -> export.
