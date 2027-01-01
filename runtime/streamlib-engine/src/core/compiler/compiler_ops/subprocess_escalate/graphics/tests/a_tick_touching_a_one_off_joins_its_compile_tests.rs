// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A tick reading a one-off its helper holds, a texture that stays in the
//! node or a tensor, is answered at its collection and submitted with a
//! deeper member's, and a request of the helper that would write the one-off
//! has the tick submitted ahead of it.

use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use super::a_batch_writing_a_shared_storage_buffer_tests::the_completion_timeline_of_the_tensor;
use super::a_collection_submitted_for_what_waits_on_it_tests::{
    LONGER_THAN_A_CUTOFF, a_root_and_a_deeper_member, returns_by_itself,
};
use super::a_picture_handed_off_at_its_submit_tests::a_square_picture_whose_writes_signal;
use super::a_tensor_rewritten_while_a_batch_reads_it_tests::a_rewrite_ordered;
use super::a_tick_answered_before_its_submission_tests::completion_timeline_of;
use super::batches_held_back_under_test::STORAGE_BUFFER_READ_FRAGMENT_SLANG;
use super::frame_programs_on_the_beat_compiled_at_one_point_tests::{
    MemberOnTheBeat, ProjectWithNodesOnTheBeat, a_helper_and_its_worker, assert_it_ran,
    send_on_a_thread, wait_until_the_ticks_of_a_program_are_over,
};
use super::retained_frame_program_under_test::{
    CYAN_RGBA, GREEN, HelperDeclaringPrograms, MAGENTA_RGBA, RED, a_copy, a_delta_of, a_draw,
    a_draw_pass, a_fixed_square, a_program, a_surface, paint_once,
};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_bridge::FrameProgramWorkerUnderTest;
use crate::core::compiler::compiler_ops::subprocess_escalate::graphics::geometry_buffer_the_helper_holds;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateComputeBindingKind, EscalateGeometryBufferUsage, EscalateRequestAcquireTexture,
    EscalateRequestBuildSceneOfTriangleMeshes, EscalateRequestCreateGeometryBuffer,
    EscalateRequestDispatchPass, EscalateRequestDispatchPassBinding,
    EscalateRequestDrawPassBinding, EscalateRequestPass, EscalateRequestPlaceTheMeshesOfAScene,
    EscalateRequestRegisterComputeKernel, EscalateStorageBufferRewrite,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::EscalateResponseFrameProgramRetained;
use crate::core::context::PooledTextureHandle;
use crate::core::test_support::LiveSurfaceShareServiceForATest;
use crate::iceoryx2::{FrameProgramTickAnswered, FrameProgramTickOutcome};

const SIDE: u32 = 16;
const DRAWN_INTO: &str = "drawn-into";

/// A root whose program reads a one-off into a target whose writes signal, and
/// a deeper member its ticks wait for.
struct RootReadingAOneOff {
    project: ProjectWithNodesOnTheBeat,
    deeper: MemberOnTheBeat,
    helper: HelperDeclaringPrograms,
    _worker: FrameProgramWorkerUnderTest,
    _drawn_into: PooledTextureHandle,
}

impl RootReadingAOneOff {
    fn new() -> Self {
        let project = a_root_and_a_deeper_member();
        let deeper = MemberOnTheBeat::of("b_deeper", &project);
        let (helper, worker) = a_helper_and_its_worker("a_root", &project, |tick| tick);
        let drawn_into = a_square_picture_whose_writes_signal(&helper.sandbox, DRAWN_INTO, SIDE).0;
        Self {
            project,
            deeper,
            helper,
            _worker: worker,
            _drawn_into: drawn_into,
        }
    }

    fn tick(
        &self,
        retained: &EscalateResponseFrameProgramRetained,
        tick: u64,
    ) -> JoinHandle<(Duration, FrameProgramTickAnswered)> {
        let channel = retained
            .channel
            .clone()
            .expect("a retained program's reply names its channel");
        send_on_a_thread(channel, a_delta_of(retained, tick))
    }

    /// Run the tick `tick` of `retained` with the deeper member's.
    fn both_tick(&self, retained: &EscalateResponseFrameProgramRetained, tick: u64) {
        for ticking in [
            self.tick(retained, tick),
            self.deeper.tick_on_its_thread(tick, RED),
        ] {
            assert_it_ran(&ticking.join().expect("the tick is answered").1);
        }
        wait_until_the_ticks_of_a_program_are_over(&self.helper.registry, retained.program_id);
    }

    /// Run the tick `tick` of `retained` until it is answered, ahead of its
    /// submission, which waits for the deeper member.
    #[track_caller]
    fn is_answered_and_left_waiting(
        &self,
        retained: &EscalateResponseFrameProgramRetained,
        tick: u64,
    ) {
        let host = self.helper.sandbox.host_inner();
        let submissions_before = host.queue_submission_count();
        let ticking = self.tick(retained, tick);
        assert!(
            returns_by_itself(&self.project, || {
                assert_it_ran(&ticking.join().expect("the tick is answered").1);
            }),
            "the tick is answered only once it is submitted"
        );
        std::thread::sleep(LONGER_THAN_A_CUTOFF);
        assert_eq!(host.queue_submission_count(), submissions_before);
        assert!(completion_timeline_of(host, DRAWN_INTO).a_write_is_reserved());
    }
}

/// A texture that stays in the node of `helper`, drawn into, sampled and
/// copied, painted `color`.
fn a_texture_staying_in_the_node_of(helper: &HelperDeclaringPrograms, color: [f32; 4]) -> String {
    let acquired = handle_escalate_op(
        &helper.sandbox,
        &helper.registry,
        &WhatAHelperPlacedNodeReaches::of_a_helper_answered_in_this_process(),
        EscalateRequest::AcquireTexture(EscalateRequestAcquireTexture {
            depth: None,
            mip_level_count: None,
            texture_shape: None,
            request_id: "table".to_string(),
            width: SIDE,
            height: SIDE,
            format: "rgba8_unorm".to_string(),
            node_output_pool: None,
            copied_into_by_a_frame_program: false,
            stays_in_the_node: true,
            usage: [
                "render_attachment",
                "texture_binding",
                "copy_src",
                "copy_dst",
            ]
            .map(str::to_string)
            .to_vec(),
        }),
    );
    let texture = match acquired {
        Some(EscalateResponse::Ok(acquired)) => acquired.handle_id,
        refused => panic!("acquire_texture was refused: {refused:?}"),
    };
    paint_once(helper, a_surface(&texture), color, SIDE);
    texture
}

/// Copy `source` over `destination` in a program run once, which holds none of
/// the buffers a draw of `helper` holds.
fn copy_once(helper: &HelperDeclaringPrograms, source: &str, destination: &str) {
    let mut one_shot = a_program(
        "unused",
        vec![a_surface(source), a_surface(destination)],
        vec![a_copy(0, 1, None)],
        Vec::new(),
    );
    one_shot.program = None;
    let copied = answered(
        &helper.sandbox,
        &helper.registry,
        EscalateRequest::DeclareFrameProgram(one_shot),
    );
    assert!(matches!(copied, EscalateResponse::Ok(_)), "{copied:?}");
}

/// A tick inverting a table that stays in its node is answered before it is
/// submitted, and one repainting the table waits for no other node: the tick
/// inverts the table as it was, and the next the table repainted.
///
/// Fail-without-fix: answer the tick once it is submitted, and what reads its
/// picture misses its submission; or let the repaint by, and the tick inverts
/// a table painted after it.
#[test]
fn a_tick_reading_a_table_of_its_node_is_submitted_ahead_of_the_table_s_next_write() {
    let root = RootReadingAOneOff::new();
    let helper = &root.helper;
    let table = a_texture_staying_in_the_node_of(helper, GREEN);
    let the_next_table = a_texture_staying_in_the_node_of(helper, RED);
    let retained = helper.declare_ok(a_program(
        "inverting a table",
        vec![a_surface(DRAWN_INTO), a_surface(&table)],
        vec![a_draw_pass(a_draw(
            &helper.invert,
            0,
            Some(1),
            None,
            a_fixed_square(SIDE),
        ))],
        Vec::new(),
    ));
    for tick in 1..=2 {
        root.both_tick(&retained, tick);
    }

    root.is_answered_and_left_waiting(&retained, 3);
    assert!(
        returns_by_itself(&root.project, || copy_once(helper, &the_next_table, &table)),
        "the repaint waits for the deeper member"
    );
    helper.assert_every_pixel_of_is(DRAWN_INTO, MAGENTA_RGBA, "the table was green at the tick");

    assert_it_ran(
        &root
            .deeper
            .tick_on_its_thread(3, GREEN)
            .join()
            .expect("ticks")
            .1,
    );
    root.both_tick(&retained, 4);
    helper.assert_every_pixel_of_is(DRAWN_INTO, CYAN_RGBA, "the table is red by then");
}

/// A tick reading a one-off tensor is answered before it is submitted, and a
/// rewrite of the tensor ordered after is told the value the tick signals as
/// it completes, and has it submitted. While a rewrite is under way a tick is
/// answered once the GPU read the tensor.
///
/// Fail-without-fix: answer the tick once it is submitted, and what reads its
/// picture misses its submission; or look for no rewrite under way, and a tick
/// is answered while its helper writes what the GPU is yet to read.
#[test]
fn a_tick_reading_a_tensor_is_submitted_ahead_of_the_tensor_s_rewrite() {
    let root = RootReadingAOneOff::new();
    let helper = &root.helper;
    let host = helper.sandbox.host_inner();
    let live_service = LiveSurfaceShareServiceForATest::wired_into(host);
    let acquired = answered(
        &helper.sandbox,
        &helper.registry,
        EscalateRequest::AcquireStorageBuffer(EscalateRequestAcquireStorageBuffer {
            request_id: "acquire-tensor".to_string(),
            dtype: "int32".to_string(),
            shape: vec![4],
            node_output_pool: None,
        }),
    );
    let EscalateResponse::Ok(tensor) = acquired else {
        panic!("acquiring a tensor storage buffer failed: {acquired:?}");
    };
    the_completion_timeline_of_the_tensor(&helper.sandbox, &tensor.handle_id);
    // The helper writing the tensor maps it through a check-out.
    let check_out_leases = live_service.check_out_leases();
    check_out_leases
        .record_check_out_lease(&tensor.handle_id, check_out_leases.mint_holder_id())
        .expect("the tensor checks out");
    let kernel = register_graphics_kernel_or_panic(
        &helper.sandbox,
        &helper.registry,
        register_from_slang("reading-a-tensor", STORAGE_BUFFER_READ_FRAGMENT_SLANG),
    );
    let mut reading = a_draw(&kernel.handle_id, 0, None, None, a_fixed_square(SIDE));
    reading.bindings = vec![EscalateRequestDrawPassBinding {
        kind: EscalateGraphicsBindingKind::StorageBuffer,
        name: "scores".to_string(),
        resource: 1,
        element: 0,
    }];
    let retained = helper.declare_ok(a_program(
        "reading a tensor",
        vec![a_surface(DRAWN_INTO), a_surface(&tensor.handle_id)],
        vec![a_draw_pass(reading)],
        Vec::new(),
    ));
    for tick in 1..=2 {
        root.both_tick(&retained, tick);
    }
    let order = |rewrite| {
        let ordered = a_rewrite_ordered(
            &helper.sandbox,
            &helper.registry,
            "rewrite",
            &tensor.handle_id,
            rewrite,
        );
        let EscalateResponse::Ok(ordered) = ordered else {
            panic!("{rewrite:?} is refused: {ordered:?}");
        };
        ordered.timeline_value
    };

    root.is_answered_and_left_waiting(&retained, 3);
    let submissions_before = host.queue_submission_count();
    let mut waits_for = None;
    assert!(
        returns_by_itself(&root.project, || {
            waits_for = order(EscalateStorageBufferRewrite::Begins);
            wait_until_the_ticks_of_a_program_are_over(&helper.registry, retained.program_id);
        }),
        "the rewrite waits for the deeper member"
    );
    assert_eq!(waits_for.as_deref(), Some("3"), "one value a tick");
    assert_eq!(host.queue_submission_count(), submissions_before + 1);
    assert_it_ran(
        &root
            .deeper
            .tick_on_its_thread(3, GREEN)
            .join()
            .expect("ticks")
            .1,
    );

    let ticking = root.tick(&retained, 4);
    let deeper_ticking = root.deeper.tick_on_its_thread(4, GREEN);
    assert_eq!(
        ticking.join().expect("the tick is answered").1.outcome(),
        Some(FrameProgramTickOutcome::Completed),
        "a tick beside a rewrite is answered once the GPU read the tensor"
    );
    assert_it_ran(&deeper_ticking.join().expect("the tick is answered").1);
    order(EscalateStorageBufferRewrite::Ends);
    root.both_tick(&retained, 5);
}

/// Paints white where a ray cast down `-Z` hits the scene, black elsewhere.
const WHITE_WHERE_A_RAY_HITS_SLANG: &str = "\
[[vk::binding(0, 0)]] RaytracingAccelerationStructure scene;
[[vk::binding(1, 0)]] [format(\"rgba8\")] RWTexture2D<float4> drawn;
[numthreads(8, 8, 1)]
void main(uint3 at : SV_DispatchThreadID) {
    RayDesc ray;
    ray.Origin = float3((float2(at.xy) + 0.5) / 16.0, 1.0);
    ray.TMin = 0.001;
    ray.Direction = float3(0.0, 0.0, -1.0);
    ray.TMax = 100.0;
    RayQuery<RAY_FLAG_FORCE_OPAQUE | RAY_FLAG_ACCEPT_FIRST_HIT_AND_END_SEARCH> query;
    query.TraceRayInline(scene, RAY_FLAG_NONE, 0xff, ray);
    query.Proceed();
    bool hit = query.CommittedStatus() == COMMITTED_TRIANGLE_HIT;
    drawn[at.xy] = float4(float3(hit ? 1.0 : 0.0), 1.0);
}
";

/// The one mesh of a scene where its corners are, seen by the rays of `mask`.
fn the_mesh_seen_by(mask: u32) -> String {
    let transform = [
        1.0f32, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0,
    ];
    transform
        .map(f32::to_bits)
        .into_iter()
        .chain([0, mask])
        .flat_map(u32::to_le_bytes)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// A tick tracing rays is answered before it is submitted, and placing the
/// scene anew has it submitted first: its rays meet the scene as it was.
///
/// Fail-without-fix: let the placing by, and the tick traces a scene placed
/// after it.
#[test]
fn a_tick_tracing_rays_is_submitted_ahead_of_its_scene_placed_anew() {
    let root = RootReadingAOneOff::new();
    let helper = &root.helper;
    let device = Arc::clone(&helper.sandbox.host_inner().device().inner);
    if !device.shader_capability_support().ray_queries {
        println!("a tick tracing rays: no ray queries here — skipping");
        return;
    }
    let ok = |request| match answered(&helper.sandbox, &helper.registry, request) {
        EscalateResponse::Ok(ok) => ok.handle_id,
        refused => panic!("refused: {refused:?}"),
    };
    let corners: Vec<u8> = [[-1.0f32, -1.0, 0.0], [3.0, -1.0, 0.0], [-1.0, 3.0, 0.0]]
        .iter()
        .flatten()
        .flat_map(|number| number.to_le_bytes())
        .collect();
    let corners_id = ok(EscalateRequest::CreateGeometryBuffer(
        EscalateRequestCreateGeometryBuffer {
            byte_size: corners.len().to_string(),
            request_id: "corners".to_string(),
            usage: vec![EscalateGeometryBufferUsage::AccelerationStructureInput],
        },
    ));
    geometry_buffer_the_helper_holds(&helper.registry, "the test", &corners_id)
        .and_then(|buffer| buffer.copy_in_from_host_bytes_on_the_gpu(0, &corners))
        .expect("the corners land");
    let scene = ok(EscalateRequest::BuildSceneOfTriangleMeshes(
        EscalateRequestBuildSceneOfTriangleMeshes {
            boxes_hex: String::new(),
            built_again_hex: String::new(),
            label: "a scene".to_string(),
            meshes_hex: "0000000003000000".to_string(),
            placed_hex: the_mesh_seen_by(0xff),
            position_offset: 0,
            request_id: "scene".to_string(),
            stride: 12,
            surface_id: corners_id,
        },
    ));
    let kernel_id = ok(EscalateRequest::RegisterComputeKernel(
        EscalateRequestRegisterComputeKernel {
            samplers: Vec::new(),
            bindings: Vec::new(),
            push_constant_size: 0,
            request_id: "kernel".to_string(),
            source: WHITE_WHERE_A_RAY_HITS_SLANG.to_string(),
            stage: "compute".to_string(),
            entry_point: String::new(),
            spv_hex: String::new(),
        },
    ));
    let binding = |kind, name: &str, resource| EscalateRequestDispatchPassBinding {
        kind,
        name: name.to_string(),
        resource,
    };
    let retained = helper.declare_ok(a_program(
        "tracing rays",
        vec![a_surface(DRAWN_INTO), a_surface(&scene)],
        vec![EscalateRequestPass::Dispatch(EscalateRequestDispatchPass {
            name: None,
            kernel_id,
            bindings: vec![
                binding(
                    EscalateComputeBindingKind::AccelerationStructure,
                    "scene",
                    1,
                ),
                binding(EscalateComputeBindingKind::StorageImage, "drawn", 0),
            ],
            group_count_x: SIDE / 8,
            group_count_y: SIDE / 8,
            group_count_z: 1,
            push_constants_hex: String::new(),
            enable_bit: None,
            slots: Default::default(),
        })],
        Vec::new(),
    ));
    for tick in 1..=2 {
        root.both_tick(&retained, tick);
    }

    root.is_answered_and_left_waiting(&retained, 3);
    assert!(
        returns_by_itself(&root.project, || {
            ok(EscalateRequest::PlaceTheMeshesOfAScene(
                EscalateRequestPlaceTheMeshesOfAScene {
                    acceleration_structure_id: scene.clone(),
                    placed_hex: the_mesh_seen_by(0),
                    replaced_runs_hex: None,
                    request_id: "place".to_string(),
                },
            ));
        }),
        "the placing waits for the deeper member"
    );
    helper.assert_every_pixel_of_is(DRAWN_INTO, [255; 4], "the mesh was seen at the tick");

    assert_it_ran(
        &root
            .deeper
            .tick_on_its_thread(3, GREEN)
            .join()
            .expect("ticks")
            .1,
    );
    root.both_tick(&retained, 4);
    helper.assert_every_pixel_of_is(DRAWN_INTO, [0, 0, 0, 255], "the mesh is hidden by then");
}
