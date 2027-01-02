// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use crate::core::compiler::compiler_ops::subprocess_escalate::registered_texture_readback_test_fixture::A_TEST_READBACK_WAITS_AT_MOST_NS;
use super::super::gpu_sandbox_test_fixture::a_gpu_sandbox;
use super::super::handle_escalate_op;
use super::super::handle_lifecycle::{EscalateHandleRegistry, RegisteredHandle};
use super::super::kernel_shader_stage_source::{SPIRV_MAGIC_LE, registered_shader_stage_source};
use super::super::surface_bound_kernel_binding::{
    DeclaredKernelBindingUnderPlanning, SuppliedKernelBindingUnderPlanning,
    plan_supplied_surface_bound_kernel_bindings,
};
use super::graphics_kernel_ops::{graphics_binding_kind_to_wire, surface_bound_graphics_binding_kind};
use super::pipeline_state_from_wire::graphics_pipeline_state_from_wire;
use pass_list_under_test::{
    BatchUnderTest, CopyUnderTest, DrawBindingUnderTest, DrawUnderTest, IndexBufferUnderTest,
    VertexBufferUnderTest, frame_program_of,
};
use crate::core::compiler::compiler_ops::subprocess_escalate::WhatAHelperPlacedNodeReaches;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateGeometryBufferUsage, EscalateGraphicsBindingKind, EscalateRequestAcquirePixelBuffer,
    EscalateRequestAcquireStorageBuffer, EscalateRequestCreateGeometryBuffer,
    EscalateRequestRefillGeometryBuffer,
    EscalateRequestRegisterGraphicsKernel, EscalateRequestRegisterGraphicsKernelBinding,
    EscalateRequestRegisterGraphicsKernelPipelineState,
    EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendAlphaOp,
    EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendColorOp,
    EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendDstAlphaFactor,
    EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendDstColorFactor,
    EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendSrcAlphaFactor,
    EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendSrcColorFactor,
    EscalateRequestRegisterGraphicsKernelPipelineStateDepthCompareOp,
    EscalateRequestRegisterGraphicsKernelPipelineStateDynamicState,
    EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationCullMode,
    EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationFrontFace,
    EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationPolygonMode,
    EscalateRequestRegisterGraphicsKernelPipelineStateTopology,
    EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputAttribute,
    EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputAttributeFormat,
    EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputBinding,
    EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputBindingInputRate,
    EscalateRequestDrawPassDraw, EscalateRequestDrawPassDrawKind,
    EscalateRequestDrawPassIndexType, EscalateRequestDrawPassScissor,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::{
    EscalateResponseGpuTimesOfACompletedBatch, EscalateResponseOk,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::{
    EscalateRequest, EscalateResponse,
};
use crate::core::context::{GpuContext, GpuContextLimitedAccess, TexturePoolDescriptor};
use crate::core::rhi::{
    GraphicsBindingKind, PixelFormat, ShaderCompilationTargetStage, SurfaceBoundKernelBindingKind,
    TextureFormat, TextureUsages,
};

#[cfg(target_os = "linux")]
mod a_batch_found_failed_after_its_reply_tests;
mod a_batch_s_reply_splits_its_time_tests;
mod a_batch_writing_a_shared_storage_buffer_tests;
#[cfg(target_os = "linux")]
mod a_batch_written_before_its_queue_signal_lands_tests;
mod a_block_compressed_texture_tests;
#[cfg(target_os = "linux")]
mod a_checkout_is_answered_once_its_surface_is_written_tests;
#[cfg(target_os = "macos")]
mod a_checkout_of_an_acquired_texture_waits_for_its_write_tests;
#[cfg(target_os = "linux")]
mod a_collection_submitted_for_what_waits_on_it_tests;
#[cfg(target_os = "linux")]
mod a_copy_or_a_mip_chain_fill_alone_is_answered_at_its_submit_tests;
#[cfg(target_os = "linux")]
mod a_depth_target_only_tested_tests;
#[cfg(target_os = "linux")]
mod a_dispatch_writing_a_tensor_answered_at_its_submit_tests;
#[cfg(target_os = "linux")]
mod a_draw_shading_each_tile_at_a_rate_of_its_own_tests;
#[cfg(target_os = "linux")]
mod a_first_write_read_in_its_own_compile_tests;
#[cfg(target_os = "linux")]
mod a_frame_past_the_budget_tests;
mod a_frame_program_declared_tests;
#[cfg(target_os = "linux")]
mod a_frame_read_across_rates_tests;
#[cfg(target_os = "linux")]
mod a_helper_torn_down_while_its_batch_runs_tests;
#[cfg(target_os = "linux")]
mod a_level_or_face_nothing_wrote_tests;
#[cfg(target_os = "linux")]
mod a_list_of_draws_dispatches_and_copies_tests;
#[cfg(target_os = "linux")]
mod a_member_reads_a_picture_not_submitted_yet_tests;
#[cfg(target_os = "linux")]
mod a_member_stopped_and_started_again_tests;
mod a_never_written_previous_view_reads_its_fallback_tests;
#[cfg(target_os = "linux")]
mod a_picture_handed_off_at_its_submit_tests;
#[cfg(target_os = "linux")]
mod a_picture_handed_off_while_other_writers_use_it_tests;
#[cfg(any(target_os = "linux", target_os = "windows"))]
mod a_picture_read_before_the_gpu_draws_it_tests;
#[cfg(target_os = "linux")]
mod a_pixel_buffer_handed_out_as_a_raw_handle_tests;
#[cfg(target_os = "linux")]
mod a_pixel_buffer_written_once_the_gpu_read_it_tests;
#[cfg(target_os = "linux")]
mod a_pool_slot_a_completed_batch_held_is_rehanded_tests;
mod a_program_declared_before_its_kernel_is_registered_tests;
#[cfg(target_os = "linux")]
mod a_raster_pass_reads_what_a_compute_pass_wrote_tests;
#[cfg(target_os = "linux")]
mod a_raw_handle_export_tests;
#[cfg(target_os = "linux")]
mod a_refused_member_of_one_compile_tests;
#[cfg(target_os = "linux")]
mod a_refused_tick_keeps_its_histories_tests;
#[cfg(target_os = "linux")]
mod a_reserved_write_is_submitted_ahead_of_its_surfaces_use_tests;
mod a_resolved_list_runs_ticks_with_new_values_tests;
mod a_retained_frame_program_tests;
mod a_retained_program_across_frames_tests;
mod a_retained_program_of_more_passes_than_enable_bits_tests;
#[cfg(target_os = "linux")]
mod a_retained_program_s_batches_tests;
mod a_retained_program_s_delta_refused_tests;
#[cfg(target_os = "linux")]
mod a_retained_program_s_imported_frame_tests;
#[cfg(target_os = "linux")]
mod a_retained_program_s_imported_storage_buffer_tests;
mod a_retained_program_s_patched_uniform_buffer_tests;
#[cfg(target_os = "linux")]
mod a_retained_program_s_render_graph_tests;
#[cfg(target_os = "linux")]
mod a_retained_program_s_storage_buffer_selector_tests;
#[cfg(target_os = "linux")]
mod a_retained_program_s_texture_not_held_tests;
#[cfg(target_os = "linux")]
mod a_retained_program_s_unnamed_import_tests;
#[cfg(unix)]
mod a_retained_program_ticked_over_its_channel_tests;
#[cfg(target_os = "linux")]
mod a_retired_frame_read_across_rates_tests;
#[cfg(unix)]
mod a_tensor_let_go_of_while_written_tests;
mod a_tensor_rewritten_while_a_batch_reads_it_tests;
mod a_texture_that_stays_in_the_node_tests;
#[cfg(target_os = "linux")]
mod a_tick_answered_before_its_submission_tests;
#[cfg(target_os = "linux")]
mod a_tick_answered_while_the_escalate_worker_is_held_tests;
mod a_tick_refused_for_its_values_tests;
#[cfg(target_os = "linux")]
mod a_tick_touching_a_one_off_joins_its_compile_tests;
#[cfg(target_os = "linux")]
mod a_write_being_submitted_is_read_with_its_layout_tests;
#[cfg(target_os = "linux")]
mod an_answer_before_the_submission_names_the_frames_read_tests;
mod an_export_left_in_the_layout_its_readers_read_it_in_tests;
#[cfg(target_os = "linux")]
mod an_import_of_a_frame_of_either_kind_tests;
mod an_indexed_draw_reading_index_ranges_tests;
mod batches_held_back_under_test;
mod binding_planner_tests;
mod bytes_read_from_mapped_memory_tests;
#[cfg(target_os = "linux")]
mod concurrent_helper_draw_batch_tests;
mod depth_tested_draw_tests;
mod depth_tested_mesh_draw_tests;
mod draws_sharing_a_rendering_scope_tests;
mod first_index_naming_no_vertex_tests;
#[cfg(target_os = "linux")]
mod frame_program_ticks_on_and_off_the_beat_measured_tests;
#[cfg(target_os = "linux")]
mod frame_programs_on_the_beat_compiled_at_one_point_tests;
mod geometry_buffer_draw_tests;
mod geometry_buffer_refill_failure_tests;
#[cfg(target_os = "linux")]
mod gpu_times_in_submit_order_tests;
mod graphics_draw_batch_tests;
mod graphics_draw_rendering_and_synchronization_tests;
mod graphics_kernel_registration_and_refusal_tests;
#[cfg(target_os = "linux")]
mod helpers_sharing_a_kernel_in_one_batch_tests;
mod kept_and_several_color_target_tests;
mod mip_chain_draw_fill_and_sampler_tests;
#[cfg(target_os = "linux")]
mod one_surface_backed_by_a_pool_frame_and_a_texture_tests;
mod pass_list_under_test;
#[cfg(target_os = "linux")]
mod pass_lists_not_submitted_with_the_rest_of_their_compile_tests;
#[cfg(target_os = "linux")]
mod pass_lists_of_one_compile_submitted_together_tests;
mod retained_frame_program_under_test;
mod texture_array_draw_tests;
mod textures_acquired_under_test;
mod textures_the_engine_holds_for_a_list_tests;
#[cfg(target_os = "linux")]
mod transients_of_one_project_tests;
#[cfg(target_os = "linux")]
mod two_ticks_of_a_retained_program_in_flight_tests;
mod uniform_buffer_draw_tests;
mod volume_texture_tests;
#[cfg(target_os = "linux")]
mod what_a_batch_reads_is_let_go_once_its_submission_completes_tests;
#[cfg(target_os = "linux")]
mod what_a_tick_in_flight_reads_rewritten_tests;
#[cfg(target_os = "linux")]
mod what_the_card_did_in_each_recorded_pass_tests;
#[cfg(target_os = "linux")]
mod what_the_shaders_told_in_each_recorded_pass_tests;
mod wire_pipeline_state_to_rhi_tests;

/// A fragment stage drawing `frame_number` over the whole picture, in red, as
/// unorm8.
pub(super) fn frame_number_fragment_slang(frame_number: u8) -> String {
    format!(
        "float4 main(float4 position : SV_Position) : SV_Target {{\n    \
         return float4({frame_number}.0 / 255.0, 0.0, 0.0, 1.0);\n}}\n"
    )
}

/// The value a batch's reply names for `surface_id`'s completion timeline,
/// `None` when it names none.
pub(super) fn completion_value_the_reply_names(
    response: &EscalateResponse,
    surface_id: &str,
) -> Option<u64> {
    let EscalateResponse::Ok(ok) = response else {
        panic!("the batch was refused: {response:?}");
    };
    ok.texture_layouts_after_the_run
        .iter()
        .flatten()
        .find(|layout| layout.surface_id == surface_id)
        .and_then(|layout| layout.timeline_value.as_deref())
        .map(|value| value.parse().expect("a decimal completion value"))
}

/// Graphics is an always-present capability now, so there is no bridge
/// to install — only a device to have or not have.
fn make_gpu_sandbox_if_available() -> Option<GpuContextLimitedAccess> {
    GpuContext::init_for_platform_sync()
        .ok()
        .map(GpuContextLimitedAccess::new)
}

/// Whether the device of `sandbox` tells when a pass ran on the machine's clock.
fn the_card_tells_when_a_pass_ran(sandbox: &GpuContextLimitedAccess) -> bool {
    let mut recorder = sandbox
        .host_inner()
        .create_command_recorder("clock support")
        .expect("a recorder");
    recorder.time_each_recording_on_the_gpu(1).expect("timing");
    recorder
        .host_inner()
        .tells_when_its_submissions_ran_on_the_machines_clock()
}

fn refusal_message(response: EscalateResponse) -> String {
    match response {
        EscalateResponse::Err(err) => err.message,
        other => panic!("expected Err, got {other:?}"),
    }
}

/// Fabricates a full-screen triangle out of the vertex index alone —
/// the only vertex source a draw over this op can have, since no
/// escalate op mints a vertex buffer.
const FULL_SCREEN_TRIANGLE_VERTEX_SLANG: &str = "\
float4 main(uint vertex_index : SV_VulkanVertexID) : SV_Position {
    float2 corner = float2((vertex_index << 1) & 2, vertex_index & 2);
    return float4(corner * 2.0 - 1.0, 0.0, 1.0);
}
";

/// Inverts the sampled input's color and keeps its alpha, so the
/// rendered pixels prove which surface the named binding resolved to.
const INVERT_SAMPLED_INPUT_FRAGMENT_SLANG: &str = "\
[[vk::binding(0, 0)]] Sampler2D source_image;
float4 main(float4 fragment_position : SV_Position) : SV_Target {
    float4 source = source_image.Load(int3(int2(fragment_position.xy), 0));
    return float4(float3(1.0) - source.rgb, source.a);
}
";

/// The same pass with the fragment constant folded in, so registering
/// it produces a different pipeline — and therefore a different kernel
/// id — from [`INVERT_SAMPLED_INPUT_FRAGMENT_SLANG`].
const HALVE_SAMPLED_INPUT_FRAGMENT_SLANG: &str = "\
[[vk::binding(0, 0)]] Sampler2D source_image;
float4 main(float4 fragment_position : SV_Position) : SV_Target {
    float4 source = source_image.Load(int3(int2(fragment_position.xy), 0));
    return float4(source.rgb * 0.5, source.a);
}
";

/// Each seed channel inverts exactly in unorm8: out = 255 - in.
const SEED_RGBA: [u8; 4] = [10, 20, 30, 255];
const INVERTED_RGBA: [u8; 4] = [245, 235, 225, 255];

/// Seeded into a color target no draw fully covers: neither stage of
/// the kernel writes it, so a pixel still carrying it was loaded rather
/// than cleared.
const UNCOVERED_SENTINEL_RGBA: [u8; 4] = [3, 5, 7, 255];

/// What the handler's clear color leaves in a pixel the draw missed.
const TRANSPARENT_BLACK_RGBA: [u8; 4] = [0, 0, 0, 0];

/// The baseline pipeline state every register request starts from —
/// TriangleList, no blending, no depth, one `rgba8_unorm` attachment.
fn baseline_pipeline_state() -> EscalateRequestRegisterGraphicsKernelPipelineState {
    EscalateRequestRegisterGraphicsKernelPipelineState {
        topology: EscalateRequestRegisterGraphicsKernelPipelineStateTopology::TriangleList,
        vertex_input_bindings: Vec::new(),
        vertex_input_attributes: Vec::new(),
        rasterization_polygon_mode:
            EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationPolygonMode::Fill,
        rasterization_cull_mode:
            EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationCullMode::None,
        rasterization_front_face:
            EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationFrontFace::CounterClockwise,
        rasterization_line_width: 1.0,
        multisample_samples: 1,
        depth_stencil_enabled: false,
        depth_compare_op:
            EscalateRequestRegisterGraphicsKernelPipelineStateDepthCompareOp::Always,
        depth_write: false,
        color_blend_enabled: false,
        color_write_mask: 0b1111,
        color_blend_src_color_factor:
            EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendSrcColorFactor::One,
        color_blend_dst_color_factor:
            EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendDstColorFactor::Zero,
        color_blend_color_op:
            EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendColorOp::Add,
        color_blend_src_alpha_factor:
            EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendSrcAlphaFactor::One,
        color_blend_dst_alpha_factor:
            EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendDstAlphaFactor::Zero,
        color_blend_alpha_op:
            EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendAlphaOp::Add,
        attachment_color_formats: vec!["rgba8_unorm".to_string()],
        dynamic_state:
            EscalateRequestRegisterGraphicsKernelPipelineStateDynamicState::ViewportScissor,
        attachment_depth_format: None,
    }
}

/// A `register_graphics_kernel` request carrying pre-compiled SPIR-V
/// hex for both stages. Tests that need a specific shape mutate fields
/// after calling.
fn make_register_req(
    request_id: &str,
    vertex_hex: &str,
    fragment_hex: &str,
) -> EscalateRequestRegisterGraphicsKernel {
    EscalateRequestRegisterGraphicsKernel {
        samplers: Vec::new(),
        fragment_source: "".to_string(),
        vertex_source: "".to_string(),
        request_id: request_id.to_string(),
        label: "test-graphics".to_string(),
        vertex_spv_hex: vertex_hex.to_string(),
        fragment_spv_hex: fragment_hex.to_string(),
        vertex_entry_point: "main".to_string(),
        fragment_entry_point: "main".to_string(),
        bindings: Vec::new(),
        push_constant_size: 0,
        push_constant_stages: 0,
        descriptor_sets_in_flight: 2,
        pipeline_state: baseline_pipeline_state(),
    }
}

/// The same request built from Slang, which is what the wire carries.
fn register_from_slang(
    request_id: &str,
    fragment_source: &str,
) -> EscalateRequestRegisterGraphicsKernel {
    let mut req = make_register_req(request_id, "", "");
    req.vertex_source = FULL_SCREEN_TRIANGLE_VERTEX_SLANG.to_string();
    req.fragment_source = fragment_source.to_string();
    req
}

/// One draw a test sends, and the request id its batch of one answers
/// under. Dereferences to the draw, so a test changes its fields in place.
struct DrawRequest {
    request_id: String,
    wire_draw: DrawUnderTest,
}

impl std::ops::Deref for DrawRequest {
    type Target = DrawUnderTest;

    fn deref(&self) -> &Self::Target {
        &self.wire_draw
    }
}

impl std::ops::DerefMut for DrawRequest {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.wire_draw
    }
}

/// `run` alone, a list of one draw, the way a helper's `kernel.draw()` sends
/// it, for a test to change before it is sent.
fn batch_of_one_under_test(run: DrawRequest) -> BatchUnderTest {
    BatchUnderTest {
        request_id: run.request_id,
        draws: vec![run.wire_draw],
        copies_after_the_draws: Vec::new(),
        copies_before_the_draws: Vec::new(),
        frame_number: None,
    }
}

/// `run` as the `declare_frame_program` op of it alone.
fn batch_of_one(run: DrawRequest) -> EscalateRequest {
    frame_program_of(batch_of_one_under_test(run))
}

/// Several draws as one list under `request_id`, for a test to change before
/// it is sent.
fn batch_under_test_of(request_id: &str, draws: Vec<DrawRequest>) -> BatchUnderTest {
    BatchUnderTest {
        request_id: request_id.to_string(),
        draws: draws.into_iter().map(|run| run.wire_draw).collect(),
        copies_after_the_draws: Vec::new(),
        copies_before_the_draws: Vec::new(),
        frame_number: None,
    }
}

/// Several draws as one `declare_frame_program` op under `request_id`.
fn batch_of(request_id: &str, draws: Vec<DrawRequest>) -> EscalateRequest {
    frame_program_of(batch_under_test_of(request_id, draws))
}

/// Baseline draw — vertex-fabricating (no vertex buffers, no index buffer),
/// one color target, a simple Draw of the full-screen triangle's three
/// vertices.
fn make_run_req(request_id: &str, kernel_id: &str, surface_uuid: &str) -> DrawRequest {
    DrawRequest {
        request_id: request_id.to_string(),
        wire_draw: DrawUnderTest {
            kernel_id: kernel_id.to_string(),
            bindings: Vec::new(),
            vertex_buffers: Vec::new(),
            color_target_uuids: vec![surface_uuid.to_string()],
            color_target_mip_levels: Vec::new(),
            color_target_array_layers: Vec::new(),
            keep_color_targets: vec![false],
            keep_depth_target: false,
            extent_width: 320,
            extent_height: 240,
            push_constants_hex: String::new(),
            uniform_buffers: Vec::new(),
            draw: EscalateRequestDrawPassDraw {
                kind: EscalateRequestDrawPassDrawKind::Draw,
                vertex_count: 3,
                index_count: 0,
                instance_count: 1,
                first_vertex: 0,
                first_instance: 0,
                first_index: 0,
                vertex_offset: 0,
                first_range: 0,
                range_count: 0,
            },
            index_buffer: None,
            index_ranges: None,
            depth_target_uuid: None,
            shading_rates: None,
            viewport: None,
            scissor: None,
        },
    }
}

/// The GPU times a reply of `registry`'s helper carries for the batch
/// `answered` answered: its own reply's, for a batch waited on, or a later
/// one's, asked for with batches of nothing until one carries them.
fn gpu_times_a_later_reply_carries_for(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    answered: &EscalateResponseOk,
) -> EscalateResponseGpuTimesOfACompletedBatch {
    let batch_number = answered
        .batch_number
        .expect("a batch's reply carries its number");
    let carried_for_the_batch = |reply: &EscalateResponseOk| {
        reply
            .gpu_times_of_completed_batches
            .iter()
            .flatten()
            .find(|times| times.batch_number == batch_number)
            .cloned()
    };
    if let Some(times) = carried_for_the_batch(answered) {
        return times;
    }
    let asking_since = std::time::Instant::now();
    loop {
        match handle_escalate_op(
            sandbox,
            registry,
            &WhatAHelperPlacedNodeReaches::default(),
            batch_of("asking-for-the-gpu-times", Vec::new()),
        )
        .expect("must produce a response")
        {
            EscalateResponse::Ok(reply) => {
                if let Some(times) = carried_for_the_batch(&reply) {
                    return times;
                }
            }
            other => panic!("a batch of nothing failed: {other:?}"),
        }
        assert!(
            asking_since.elapsed() < std::time::Duration::from_secs(10),
            "no reply carried the GPU times of batch {batch_number}"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

/// One draw through the op handler as a batch of one, answered.
fn draw(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    run: DrawRequest,
) -> EscalateResponse {
    handle_escalate_op(
        sandbox,
        registry,
        &WhatAHelperPlacedNodeReaches::default(),
        batch_of_one(run),
    )
    .expect("must produce a response")
}

fn register_graphics_kernel_or_panic(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    req: EscalateRequestRegisterGraphicsKernel,
) -> EscalateResponseOk {
    let response = handle_escalate_op(
        sandbox,
        registry,
        &WhatAHelperPlacedNodeReaches::default(),
        EscalateRequest::RegisterGraphicsKernel(req),
    )
    .expect("must produce a response");
    match response {
        EscalateResponse::Ok(ok) => ok,
        other => panic!("registering the graphics kernel failed: {other:?}"),
    }
}

/// Hands each fragment the color its vertex stage passed on.
const PASS_THE_COLOR_THROUGH_FRAGMENT_SLANG: &str = "\
float4 main(float4 position : SV_Position, float4 color : COLOR0) : SV_Target {
    return color;
}
";

const LESS: Option<EscalateRequestRegisterGraphicsKernelPipelineStateDepthCompareOp> =
    Some(EscalateRequestRegisterGraphicsKernelPipelineStateDepthCompareOp::Less);

fn hex_of(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Depth tests with `depth_test` and writes depth into a `depth32_float`
/// attachment.
fn depth_tested_with(
    pipeline_state: &mut EscalateRequestRegisterGraphicsKernelPipelineState,
    depth_test: EscalateRequestRegisterGraphicsKernelPipelineStateDepthCompareOp,
) {
    pipeline_state.depth_stencil_enabled = true;
    pipeline_state.attachment_depth_format = Some("depth32_float".to_string());
    pipeline_state.depth_compare_op = depth_test;
    pipeline_state.depth_write = true;
}

/// Answer one escalate op through the handler.
fn answered(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    op: EscalateRequest,
) -> EscalateResponse {
    handle_escalate_op(
        sandbox,
        registry,
        &WhatAHelperPlacedNodeReaches::of_a_helper_answered_in_this_process(),
        op,
    )
    .expect("must produce a response")
}

/// A `gray8` pixel buffer one row long holding `contents` at its start, as a
/// helper stages the bytes of a refill; answered with its surface id.
fn staged_in_a_pixel_buffer(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    contents: &[u8],
) -> String {
    let acquired = answered(
        sandbox,
        registry,
        EscalateRequest::AcquirePixelBuffer(EscalateRequestAcquirePixelBuffer {
            request_id: "acquire-staging".to_string(),
            format: "gray8".to_string(),
            width: contents.len().max(1) as u32,
            height: 1,
        }),
    );
    let EscalateResponse::Ok(ok) = acquired else {
        panic!("acquiring the staging pixel buffer failed: {acquired:?}");
    };
    registry.read_the_one_off_held_under(&ok.handle_id, |held| {
        let Some(RegisteredHandle::PixelBuffer(staging)) = held else {
            panic!("the staging is not a pixel buffer");
        };
        let mut plane = vec![0u8; staging.plane_size(0) as usize];
        plane[..contents.len()].copy_from_slice(contents);
        staging
            .write_this_plane_from(0, &plane)
            .expect("the staging takes the bytes");
    });
    ok.handle_id
}

/// Copy `contents` into the geometry buffer `surface_id` from `byte_offset`
/// on, through a staging pixel buffer released after.
fn refill_geometry_buffer(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    surface_id: &str,
    byte_offset: u64,
    contents: &[u8],
) -> EscalateResponse {
    let staging_surface_id = staged_in_a_pixel_buffer(sandbox, registry, contents);
    let refilled = answered(
        sandbox,
        registry,
        EscalateRequest::RefillGeometryBuffer(EscalateRequestRefillGeometryBuffer {
            request_id: "refill-geometry".to_string(),
            surface_id: surface_id.to_string(),
            staging_surface_id: staging_surface_id.clone(),
            byte_offset: byte_offset.to_string(),
            byte_count: contents.len().to_string(),
        }),
    );
    registry.remove_handle(&staging_surface_id);
    refilled
}

/// Create a geometry buffer of `contents.len()` bytes and fill it with them,
/// as a helper does; answered with the create's answer, or the refill's
/// refusal.
fn create_geometry_buffer(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    contents: &[u8],
    usage: Vec<EscalateGeometryBufferUsage>,
) -> EscalateResponse {
    let created = answered(
        sandbox,
        registry,
        EscalateRequest::CreateGeometryBuffer(EscalateRequestCreateGeometryBuffer {
            request_id: "create-geometry".to_string(),
            byte_size: contents.len().to_string(),
            usage,
        }),
    );
    let EscalateResponse::Ok(ok) = &created else {
        return created;
    };
    match refill_geometry_buffer(sandbox, registry, &ok.handle_id, 0, contents) {
        EscalateResponse::Ok(_) => created,
        refused => refused,
    }
}

fn create_geometry_buffer_or_panic(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    contents: &[u8],
    usage: Vec<EscalateGeometryBufferUsage>,
) -> String {
    match create_geometry_buffer(sandbox, registry, contents, usage) {
        EscalateResponse::Ok(ok) => ok.handle_id,
        other => panic!("creating the geometry buffer failed: {other:?}"),
    }
}

/// A `color_side`² color target and a `depth_side`² depth target
/// registered under the given ids, returned held so neither slot is recycled
/// under its registration.
fn registered_color_and_depth_targets(
    sandbox: &GpuContextLimitedAccess,
    color_surface_id: &str,
    depth_surface_id: &str,
    color_side: u32,
    depth_side: u32,
) -> (
    crate::core::context::PooledTextureHandle,
    crate::core::context::PooledTextureHandle,
) {
    sandbox
        .escalate(|full| {
            let color = full.host_inner().acquire_texture(
                &TexturePoolDescriptor::new(color_side, color_side, TextureFormat::Rgba8Unorm)
                    .with_usage(TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC),
            )?;
            let depth = full.host_inner().acquire_texture(
                &TexturePoolDescriptor::new(depth_side, depth_side, TextureFormat::Depth32Float)
                    .with_usage(TextureUsages::DEPTH_ATTACHMENT),
            )?;
            full.register_texture(color_surface_id, color.texture().clone());
            full.register_texture(depth_surface_id, depth.texture().clone());
            Ok((color, depth))
        })
        .expect("a color target and a depth target")
}

/// Every RGBA8 pixel of the `side`² color target `color`, read back.
fn every_pixel_of(
    sandbox: &GpuContextLimitedAccess,
    color: &crate::core::rhi::Texture,
    side: u32,
) -> Vec<u8> {
    every_pixel_of_a_texture_in(
        sandbox,
        color,
        side,
        crate::core::rhi::TextureSourceLayout::ColorAttachment,
    )
}

/// Every RGBA8 pixel of the `side`² texture `texture`, read back from
/// `layout`, the layout the last write left it in.
fn every_pixel_of_a_texture_in(
    sandbox: &GpuContextLimitedAccess,
    texture: &crate::core::rhi::Texture,
    side: u32,
    layout: crate::core::rhi::TextureSourceLayout,
) -> Vec<u8> {
    sandbox
        .escalate(|full| {
            let readback = full.create_texture_readback(
                "color-readback",
                side,
                side,
                TextureFormat::Rgba8Unorm,
            )?;
            let ticket = readback.submit(texture, layout)?;
            Ok(readback
                .wait_and_read(ticket, A_TEST_READBACK_WAITS_AT_MOST_NS)?
                .to_vec())
        })
        .expect("the color target reads back")
}

/// Makes `run` an indexed draw of `index_count` `u16` indices from
/// `index_buffer` over the vertices `vertex_buffer` holds at binding 0.
fn with_indexed_geometry(
    run: &mut DrawUnderTest,
    vertex_buffer: &str,
    index_buffer: &str,
    index_count: u32,
) {
    run.vertex_buffers = vec![VertexBufferUnderTest {
        binding: 0,
        offset: "0".to_string(),
        surface_uuid: vertex_buffer.to_string(),
    }];
    run.index_buffer = Some(IndexBufferUnderTest {
        index_type: EscalateRequestDrawPassIndexType::Uint16,
        offset: "0".to_string(),
        surface_uuid: index_buffer.to_string(),
    });
    run.draw.kind = EscalateRequestDrawPassDrawKind::DrawIndexed;
    run.draw.vertex_count = 0;
    run.draw.index_count = index_count;
}
