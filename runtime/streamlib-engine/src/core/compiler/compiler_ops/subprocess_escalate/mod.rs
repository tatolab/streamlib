// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

#[cfg(all(test, target_os = "linux"))]
mod a_pass_list_waits_for_what_a_write_outside_it_left_tests;
#[cfg(all(test, target_os = "linux"))]
mod a_texture_acquired_back_signals_its_completion_tests;
mod acquisition;
#[cfg(all(test, target_os = "linux"))]
mod an_upload_or_an_input_transition_signals_the_completion_of_what_it_writes_tests;
mod clear_value_of_the_wire;
mod compute;
mod computed_value_builds_reports;
mod device_frames_on_the_beat;
#[cfg(test)]
mod device_frames_on_the_beat_tests;
mod device_idle;
mod export_staging;
pub(crate) mod failure_the_node_reported_of_itself;
mod frame_program_epochs_of_one_node;
mod function_node_raising_reports;
#[cfg(all(test, target_os = "linux"))]
mod gpu_held_back_by_a_test_fixture;
#[cfg(test)]
mod gpu_sandbox_test_fixture;
pub(crate) mod gpu_work_of_one_native_node;
mod graphics;
pub(super) mod handle_lifecycle;
mod helper_log_record;
mod hex_encoded_wire_bytes;
mod kernel_sampler_choice;
mod kernel_shader_stage_source;
pub(crate) mod node_background_work_reports;
pub(crate) mod node_contents_reports;
pub(crate) mod node_not_ready_reports;
mod node_store;
mod pass_lists;
mod port_stream_facts;
pub(crate) mod process_raising_the_node_reports;
mod raw_handle_export;
mod ray_tracing;
#[cfg(test)]
pub(crate) mod registered_texture_readback_test_fixture;
mod room_for_another_frame;
pub(crate) mod shared_native_service_lease;
mod surface_bound_kernel_binding;
mod surface_color_conversion;
#[cfg(test)]
mod tests;

pub(crate) use self::frame_program_epochs_of_one_node::FrameProgramEpochsOfOneNode;
#[cfg(test)]
pub(crate) use self::gpu_sandbox_test_fixture::a_gpu_sandbox;
use self::handle_lifecycle::EscalateHandleRegistry;
pub(crate) use self::pass_lists::{
    nanoseconds_of, refused_naming_no_program, run_a_frame_program_tick,
};
pub(crate) use self::port_stream_facts::WhatAHelperPlacedNodeReaches;
use super::subprocess_escalate_wire_types::escalate_response::EscalateResponseErr;
use super::subprocess_escalate_wire_types::{EscalateRequest, EscalateResponse};
use crate::core::context::GpuContextLimitedAccess;
#[cfg(test)]
use crate::core::error::{Error, Result};
use crate::core::logging::push_polyglot_record;

/// Wire tag marking a message as an escalate request. Bridges demux on this
/// before falling through to lifecycle dispatch.
pub(crate) const ESCALATE_REQUEST_RPC: &str = "escalate_request";

/// Wire tag for responses written back to the subprocess.
pub(crate) const ESCALATE_RESPONSE_RPC: &str = "escalate_response";

/// The `op` tag of the one escalate request answered by nothing,
/// [`EscalateRequest::Log`] — the bridge dispatches it on its reader rather
/// than queueing it behind GPU work.
pub(crate) const ESCALATE_OP_ANSWERED_BY_NOTHING: &str = "log";

/// The `op` tag of the escalate request that builds a compute kernel,
/// [`EscalateRequest::RegisterComputeKernel`], which a helper's handle registry
/// counts, so an answer made after the helper was given up on releases it.
pub(crate) const ESCALATE_OP_BUILDING_A_COMPUTE_KERNEL: &str = "register_compute_kernel";

/// The `op` tag of the escalate request that builds a graphics kernel,
/// [`EscalateRequest::RegisterGraphicsKernel`], which the context's kernel cache
/// keeps for its life, so it owes no release.
pub(crate) const ESCALATE_OP_BUILDING_A_GRAPHICS_KERNEL: &str = "register_graphics_kernel";

/// The `op` tag of the escalate request that runs a pass list once or declares
/// a retained one, [`EscalateRequest::DeclareFrameProgram`]: the helper's
/// escalate worker answers it, in order with the rest of its GPU work, and no
/// other thread may.
pub(crate) const ESCALATE_OP_DECLARING_A_FRAME_PROGRAM: &str = "declare_frame_program";

/// The `op` tags of the escalate requests that build a kernel — the bridge
/// answers them on a worker of its own, so a frame's dispatch or draw never
/// waits out a shader compile and pipeline build queued ahead of it.
pub(crate) const ESCALATE_OPS_BUILDING_A_KERNEL: [&str; 2] = [
    ESCALATE_OP_BUILDING_A_COMPUTE_KERNEL,
    ESCALATE_OP_BUILDING_A_GRAPHICS_KERNEL,
];

/// The `op` tag of the wait for room for another frame,
/// [`EscalateRequest::WaitForRoomForAnotherFrame`], which the bridge answers on
/// a worker of its own: the helper's other threads load and release meanwhile.
pub(crate) const ESCALATE_OP_WAITING_FOR_ROOM_FOR_ANOTHER_FRAME: &str =
    "wait_for_room_for_another_frame";

/// Whether `request`, a kernel build, registers a kernel the helper's handle
/// registry counts, which an answer made after the helper was given up on
/// releases: a compute kernel does; a graphics kernel stays in the context's
/// kernel cache for its life.
pub(crate) fn a_build_registers_a_counted_kernel(request: &serde_json::Value) -> bool {
    request.get("op").and_then(serde_json::Value::as_str)
        == Some(ESCALATE_OP_BUILDING_A_COMPUTE_KERNEL)
}

/// Extract `request_id` from a request/response-shaped op. Returns `None`
/// for fire-and-forget ops ([`EscalateRequest::Log`]), which carry no
/// correlation token because the host never writes a reply.
fn request_id(op: &EscalateRequest) -> Option<&str> {
    match op {
        EscalateRequest::AcquirePixelBuffer(p) => Some(&p.request_id),
        EscalateRequest::AcquireStorageBuffer(p) => Some(&p.request_id),
        EscalateRequest::AcquireTexture(p) => Some(&p.request_id),
        EscalateRequest::AcquireImage(p) => Some(&p.request_id),
        EscalateRequest::AcquireSharedNativeServiceLease(p) => Some(&p.request_id),
        EscalateRequest::ReadSharedNativeServiceLeaseState(p) => Some(&p.request_id),
        EscalateRequest::ReleaseSharedNativeServiceLease(p) => Some(&p.request_id),
        EscalateRequest::RunCpuReadbackCopy(p) => Some(&p.request_id),
        EscalateRequest::OrderARawHandleExport(p) => Some(&p.request_id),
        EscalateRequest::OrderAStorageBufferRewrite(p) => Some(&p.request_id),
        EscalateRequest::WaitForTheGpuReadsOfAPixelBuffer(p) => Some(&p.request_id),
        EscalateRequest::BuildSceneOfTriangleMeshes(p) => Some(&p.request_id),
        EscalateRequest::PlaceTheMeshesOfAScene(p) => Some(&p.request_id),
        EscalateRequest::CreateGeometryBuffer(p) => Some(&p.request_id),
        EscalateRequest::ConvertSurfaceInto(p) => Some(&p.request_id),
        EscalateRequest::WaitDeviceIdle(p) => Some(&p.request_id),
        EscalateRequest::WaitForRoomForAnotherFrame(p) => Some(&p.request_id),
        EscalateRequest::OpenCpuReadbackStaging(p) => Some(&p.request_id),
        EscalateRequest::OpenDeviceExportStaging(p) => Some(&p.request_id),
        EscalateRequest::ReadInboundLinkStreamFacts(p) => Some(&p.request_id),
        EscalateRequest::RefillDeviceExportStaging(p) => Some(&p.request_id),
        EscalateRequest::RefillGeometryBuffer(p) => Some(&p.request_id),
        EscalateRequest::NameTheMeshesOfAVertexBuffer(p) => Some(&p.request_id),
        EscalateRequest::CopyDeviceExportStagingBackToSurface(p) => Some(&p.request_id),
        EscalateRequest::RegisterComputeKernel(p) => Some(&p.request_id),
        EscalateRequest::RegisterGraphicsKernel(p) => Some(&p.request_id),
        EscalateRequest::DeclareFrameProgram(p) => Some(&p.request_id),
        EscalateRequest::DecideTheBeatTickOfADeviceFrame(p) => Some(&p.request_id),
        EscalateRequest::ReportTheDeviceFrameWritten(p) => Some(&p.request_id),
        EscalateRequest::RegisterAccelerationStructureBlas(p) => Some(&p.request_id),
        EscalateRequest::RegisterAccelerationStructureTlas(p) => Some(&p.request_id),
        EscalateRequest::RegisterRayTracingKernel(p) => Some(&p.request_id),
        EscalateRequest::RunRayTracingKernel(p) => Some(&p.request_id),
        EscalateRequest::ReleaseHandle(p) => Some(&p.request_id),
        EscalateRequest::SetOutputPortStreamFacts(p) => Some(&p.request_id),
        EscalateRequest::FailTheNode(p) => Some(&p.request_id),
        EscalateRequest::ReadNodeStoreKey(p) => Some(&p.request_id),
        EscalateRequest::WriteNodeStoreKey(p) => Some(&p.request_id),
        EscalateRequest::RemoveNodeStoreKey(p) => Some(&p.request_id),
        EscalateRequest::SetFunctionNodeRaisingBecause(p) => Some(&p.request_id),
        EscalateRequest::SetProcessRaisingBecause(p) => Some(&p.request_id),
        EscalateRequest::SetNotReadyBecause(p) => Some(&p.request_id),
        EscalateRequest::SetNodeBackgroundWork(p) => Some(&p.request_id),
        EscalateRequest::SetNodeContents(p) => Some(&p.request_id),
        EscalateRequest::SetComputedValueBuilds(p) => Some(&p.request_id),
        EscalateRequest::Log(_) => None,
    }
}

/// Whether `op` asks for the GPU or for memory it reads or writes.
fn asks_for_the_gpu(op: &EscalateRequest) -> bool {
    match op {
        EscalateRequest::AcquireImage(_)
        | EscalateRequest::AcquirePixelBuffer(_)
        | EscalateRequest::AcquireStorageBuffer(_)
        | EscalateRequest::AcquireTexture(_)
        | EscalateRequest::ConvertSurfaceInto(_)
        | EscalateRequest::CopyDeviceExportStagingBackToSurface(_)
        | EscalateRequest::BuildSceneOfTriangleMeshes(_)
        | EscalateRequest::PlaceTheMeshesOfAScene(_)
        | EscalateRequest::CreateGeometryBuffer(_)
        | EscalateRequest::DeclareFrameProgram(_)
        | EscalateRequest::OpenCpuReadbackStaging(_)
        | EscalateRequest::OpenDeviceExportStaging(_)
        | EscalateRequest::OrderARawHandleExport(_)
        | EscalateRequest::OrderAStorageBufferRewrite(_)
        | EscalateRequest::RefillDeviceExportStaging(_)
        | EscalateRequest::RefillGeometryBuffer(_)
        | EscalateRequest::RegisterAccelerationStructureBlas(_)
        | EscalateRequest::RegisterAccelerationStructureTlas(_)
        | EscalateRequest::RegisterComputeKernel(_)
        | EscalateRequest::RegisterGraphicsKernel(_)
        | EscalateRequest::RegisterRayTracingKernel(_)
        | EscalateRequest::RunCpuReadbackCopy(_)
        | EscalateRequest::RunRayTracingKernel(_)
        | EscalateRequest::WaitDeviceIdle(_)
        | EscalateRequest::WaitForTheGpuReadsOfAPixelBuffer(_) => true,
        EscalateRequest::AcquireSharedNativeServiceLease(_)
        | EscalateRequest::DecideTheBeatTickOfADeviceFrame(_)
        | EscalateRequest::FailTheNode(_)
        | EscalateRequest::Log(_)
        | EscalateRequest::NameTheMeshesOfAVertexBuffer(_)
        | EscalateRequest::ReadInboundLinkStreamFacts(_)
        | EscalateRequest::ReadNodeStoreKey(_)
        | EscalateRequest::ReadSharedNativeServiceLeaseState(_)
        | EscalateRequest::ReleaseHandle(_)
        | EscalateRequest::ReleaseSharedNativeServiceLease(_)
        | EscalateRequest::RemoveNodeStoreKey(_)
        | EscalateRequest::ReportTheDeviceFrameWritten(_)
        | EscalateRequest::SetComputedValueBuilds(_)
        | EscalateRequest::SetFunctionNodeRaisingBecause(_)
        | EscalateRequest::SetNodeBackgroundWork(_)
        | EscalateRequest::SetNodeContents(_)
        | EscalateRequest::SetNotReadyBecause(_)
        | EscalateRequest::SetOutputPortStreamFacts(_)
        | EscalateRequest::SetProcessRaisingBecause(_)
        | EscalateRequest::WaitForRoomForAnotherFrame(_)
        | EscalateRequest::WriteNodeStoreKey(_) => false,
    }
}

/// Whether `op` may read, write or let go of a one-off surface the helper
/// holds, or place a scene anew, with no value reserved on it to wait for.
fn may_touch_a_one_off(op: &EscalateRequest) -> bool {
    matches!(
        op,
        EscalateRequest::ConvertSurfaceInto(_)
            | EscalateRequest::CopyDeviceExportStagingBackToSurface(_)
            | EscalateRequest::DeclareFrameProgram(_)
            | EscalateRequest::OpenCpuReadbackStaging(_)
            | EscalateRequest::OpenDeviceExportStaging(_)
            | EscalateRequest::OrderARawHandleExport(_)
            | EscalateRequest::PlaceTheMeshesOfAScene(_)
            | EscalateRequest::RefillDeviceExportStaging(_)
            | EscalateRequest::ReleaseHandle(_)
            | EscalateRequest::RunCpuReadbackCopy(_)
            | EscalateRequest::RunRayTracingKernel(_)
            | EscalateRequest::WaitDeviceIdle(_)
    )
}

/// Dispatch an [`EscalateRequest`] against `sandbox`, or — for a stream-facts,
/// node failure, shared native service lease or node store op — against what the helper's node
/// reaches. Returns
/// `Some(EscalateResponse)` for request/response ops so the bridge can
/// write a reply; returns `None` for fire-and-forget ops
/// ([`EscalateRequest::Log`]) whose effect lands directly in the unified
/// logging pathway and needs no correlated reply.
///
/// Never panics — errors inside `escalate()` become [`EscalateResponse::Err`]
/// with the original request_id preserved so the subprocess can correlate.
///
/// On Linux, acquisition handlers additionally check the freshly-allocated
/// resource in with the surface-share service's [`SurfaceStore`](crate::core::context::SurfaceStore) so the polyglot subprocess
/// can `check_out` the DMA-BUF FD by the same handle_id. The `handle_id`
/// returned to the subprocess is the surface-share service-assigned `surface_id`.
pub(crate) fn handle_escalate_op(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    what_the_node_reaches: &WhatAHelperPlacedNodeReaches,
    op: EscalateRequest,
) -> Option<EscalateResponse> {
    let rid = request_id(&op).map(str::to_string).unwrap_or_default();
    if asks_for_the_gpu(&op) {
        what_the_node_reaches.works_on_the_gpu.note_it_does();
    }
    if may_touch_a_one_off(&op) {
        let trial = std::time::Instant::now();
        registry
            .frame_programs_of_the_helper()
            .have_a_tick_answered_submitted_ahead_of_a_request();
        crate::core::trial_times::since("waiting for the tick answered", trial);
    }
    match op {
        EscalateRequest::AcquirePixelBuffer(req) => Some(acquisition::handle_acquire_pixel_buffer(
            sandbox, registry, rid, req,
        )),
        EscalateRequest::AcquireTexture(req) => Some(acquisition::handle_acquire_texture(
            sandbox,
            registry,
            what_the_node_reaches.process_id_of_the_helper,
            rid,
            req,
        )),
        EscalateRequest::AcquireStorageBuffer(req) => Some(
            acquisition::handle_acquire_storage_buffer(sandbox, registry, rid, req),
        ),
        EscalateRequest::AcquireImage(req) => Some(acquisition::handle_acquire_image(
            sandbox, registry, rid, req,
        )),
        EscalateRequest::RunCpuReadbackCopy(req) => Some(
            export_staging::handle_run_cpu_readback_copy(sandbox, rid, req),
        ),
        EscalateRequest::OrderARawHandleExport(req) => Some(
            raw_handle_export::handle_order_a_raw_handle_export(sandbox, registry, rid, req),
        ),
        EscalateRequest::ConvertSurfaceInto(req) => Some(
            surface_color_conversion::handle_convert_surface_into(sandbox, registry, rid, req),
        ),
        EscalateRequest::WaitDeviceIdle(req) => {
            Some(device_idle::handle_wait_device_idle(sandbox, rid, req))
        }
        EscalateRequest::WaitForRoomForAnotherFrame(req) => Some(
            room_for_another_frame::handle_wait_for_room_for_another_frame(
                sandbox, registry, rid, req,
            ),
        ),
        EscalateRequest::SetOutputPortStreamFacts(req) => Some(
            port_stream_facts::handle_set_output_port_stream_facts(what_the_node_reaches, rid, req),
        ),
        EscalateRequest::ReadInboundLinkStreamFacts(req) => {
            Some(port_stream_facts::handle_read_inbound_link_stream_facts(
                what_the_node_reaches,
                rid,
                req,
            ))
        }
        EscalateRequest::ReadNodeStoreKey(req) => Some(node_store::handle_read_node_store_key(
            what_the_node_reaches,
            rid,
            req,
        )),
        EscalateRequest::WriteNodeStoreKey(req) => Some(node_store::handle_write_node_store_key(
            what_the_node_reaches,
            rid,
            req,
        )),
        EscalateRequest::RemoveNodeStoreKey(req) => Some(node_store::handle_remove_node_store_key(
            what_the_node_reaches,
            rid,
            req,
        )),
        EscalateRequest::DecideTheBeatTickOfADeviceFrame(req) => Some(
            device_frames_on_the_beat::handle_decide_the_beat_tick_of_a_device_frame(
                what_the_node_reaches,
                rid,
                req,
            ),
        ),
        EscalateRequest::ReportTheDeviceFrameWritten(req) => Some(
            device_frames_on_the_beat::handle_report_the_device_frame_written(
                what_the_node_reaches,
                rid,
                req,
            ),
        ),
        EscalateRequest::FailTheNode(req) => {
            Some(failure_the_node_reported_of_itself::handle_fail_the_node(
                what_the_node_reaches,
                rid,
                req,
            ))
        }
        EscalateRequest::SetFunctionNodeRaisingBecause(req) => Some(
            function_node_raising_reports::handle_set_function_node_raising_because(
                what_the_node_reaches,
                rid,
                req,
            ),
        ),
        EscalateRequest::SetProcessRaisingBecause(req) => Some(
            process_raising_the_node_reports::handle_set_process_raising_because(
                what_the_node_reaches,
                rid,
                req,
            ),
        ),
        EscalateRequest::SetNotReadyBecause(req) => Some(
            node_not_ready_reports::handle_set_not_ready_because(what_the_node_reaches, rid, req),
        ),
        EscalateRequest::SetNodeBackgroundWork(req) => Some(
            node_background_work_reports::handle_set_node_background_work(
                what_the_node_reaches,
                rid,
                req,
            ),
        ),
        EscalateRequest::SetNodeContents(req) => Some(
            node_contents_reports::handle_set_node_contents(what_the_node_reaches, rid, req),
        ),
        EscalateRequest::SetComputedValueBuilds(req) => Some(
            computed_value_builds_reports::handle_set_computed_value_builds(
                what_the_node_reaches,
                rid,
                req,
            ),
        ),
        EscalateRequest::AcquireSharedNativeServiceLease(req) => Some(
            shared_native_service_lease::handle_acquire_shared_native_service_lease(
                &what_the_node_reaches.shared_native_service_leases,
                rid,
                req,
            ),
        ),
        EscalateRequest::ReadSharedNativeServiceLeaseState(req) => Some(
            shared_native_service_lease::handle_read_shared_native_service_lease_state(
                &what_the_node_reaches.shared_native_service_leases,
                rid,
                req,
            ),
        ),
        EscalateRequest::ReleaseSharedNativeServiceLease(req) => Some(
            shared_native_service_lease::handle_release_shared_native_service_lease(
                &what_the_node_reaches.shared_native_service_leases,
                rid,
                req,
            ),
        ),
        EscalateRequest::OpenCpuReadbackStaging(req) => Some(
            export_staging::handle_open_cpu_readback_staging(sandbox, rid, req),
        ),
        EscalateRequest::OpenDeviceExportStaging(req) => Some(
            export_staging::handle_open_device_export_staging(sandbox, rid, req),
        ),
        EscalateRequest::RefillDeviceExportStaging(req) => Some(
            export_staging::handle_refill_device_export_staging(sandbox, rid, req),
        ),
        EscalateRequest::CopyDeviceExportStagingBackToSurface(req) => Some(
            export_staging::handle_copy_device_export_staging_back_to_surface(sandbox, rid, req),
        ),
        EscalateRequest::RegisterComputeKernel(req) => Some(
            compute::handle_register_compute_kernel(sandbox, registry, rid, req),
        ),
        EscalateRequest::RegisterGraphicsKernel(req) => Some(
            graphics::handle_register_graphics_kernel(sandbox, registry, rid, req),
        ),
        EscalateRequest::DeclareFrameProgram(req) => {
            Some(pass_lists::handle_declare_frame_program(
                sandbox,
                registry,
                &what_the_node_reaches.frame_program_epochs,
                rid,
                req,
            ))
        }
        EscalateRequest::CreateGeometryBuffer(req) => Some(
            graphics::handle_create_geometry_buffer(sandbox, registry, rid, req),
        ),
        EscalateRequest::RefillGeometryBuffer(req) => Some({
            let trial = std::time::Instant::now();
            let done = graphics::handle_refill_geometry_buffer(sandbox, registry, rid, req);
            crate::core::trial_times::since("refill, whole", trial);
            done
        }),
        EscalateRequest::NameTheMeshesOfAVertexBuffer(req) => Some(
            graphics::handle_name_the_meshes_of_a_vertex_buffer(registry, rid, req),
        ),
        EscalateRequest::OrderAStorageBufferRewrite(req) => Some(
            graphics::handle_order_a_storage_buffer_rewrite(sandbox, registry, rid, req),
        ),
        EscalateRequest::WaitForTheGpuReadsOfAPixelBuffer(req) => Some(
            graphics::handle_wait_for_the_gpu_reads_of_a_pixel_buffer(sandbox, registry, rid, req),
        ),
        EscalateRequest::RegisterAccelerationStructureBlas(req) => Some(
            ray_tracing::handle_register_acceleration_structure_blas(sandbox, registry, rid, req),
        ),
        EscalateRequest::RegisterAccelerationStructureTlas(req) => Some(
            ray_tracing::handle_register_acceleration_structure_tlas(sandbox, registry, rid, req),
        ),
        EscalateRequest::BuildSceneOfTriangleMeshes(req) => Some(
            ray_tracing::handle_build_scene_of_triangle_meshes(sandbox, registry, rid, req),
        ),
        EscalateRequest::PlaceTheMeshesOfAScene(req) => Some({
            let trial = std::time::Instant::now();
            let done = ray_tracing::handle_place_the_meshes_of_a_scene(sandbox, rid, req);
            crate::core::trial_times::since("place, whole", trial);
            done
        }),
        EscalateRequest::RegisterRayTracingKernel(req) => Some(
            ray_tracing::handle_register_ray_tracing_kernel(sandbox, rid, req),
        ),
        EscalateRequest::RunRayTracingKernel(req) => Some(
            ray_tracing::handle_run_ray_tracing_kernel(sandbox, rid, req),
        ),
        EscalateRequest::ReleaseHandle(req) => Some(handle_lifecycle::handle_release_handle(
            sandbox, registry, rid, req,
        )),
        EscalateRequest::Log(log_op) => {
            push_polyglot_record(helper_log_record::log_record_from_wire(log_op));
            None
        }
    }
}

/// The response refusing one escalate request by its frame, carrying `message`
/// — what a bridge answers a request it will not dispatch.
pub(crate) fn refusal_of_an_escalate_request(
    request_frame: &serde_json::Value,
    message: String,
) -> serde_json::Value {
    envelope_response(EscalateResponse::Err(EscalateResponseErr {
        request_id: request_frame
            .get("request_id")
            .and_then(|request_id| request_id.as_str())
            .unwrap_or_default()
            .to_string(),
        message,
    }))
}

/// Wrap an [`EscalateRequest`] in the outer `{ rpc, op, payload… }` envelope a
/// helper sends, for a request the bridge makes of its own dispatch.
pub(crate) fn envelope_request(request: EscalateRequest) -> serde_json::Value {
    let mut obj = serde_json::to_value(&request).unwrap_or(serde_json::Value::Null);
    if let Some(map) = obj.as_object_mut() {
        map.insert(
            "rpc".to_string(),
            serde_json::Value::String(ESCALATE_REQUEST_RPC.to_string()),
        );
    }
    obj
}

/// The `handle_id` an enveloped `ok` response carries; `None` for an `err`, or
/// a frame that is not a response at all.
pub(crate) fn handle_id_of_an_enveloped_ok_response(answer: &serde_json::Value) -> Option<String> {
    let mut response = answer.clone();
    response.as_object_mut()?.remove("rpc");
    match serde_json::from_value::<EscalateResponse>(response).ok()? {
        EscalateResponse::Ok(ok) => Some(ok.handle_id),
        EscalateResponse::Err(_) => None,
    }
}

/// Wrap an [`EscalateResponse`] in the outer `{ rpc, payload… }` envelope the
/// bridge's escalate worker writes to the subprocess.
pub(crate) fn envelope_response(result: EscalateResponse) -> serde_json::Value {
    let mut obj = serde_json::to_value(&result).unwrap_or(serde_json::Value::Null);
    if let Some(map) = obj.as_object_mut() {
        map.insert(
            "rpc".to_string(),
            serde_json::Value::String(ESCALATE_RESPONSE_RPC.to_string()),
        );
    }
    obj
}

/// Try to parse an incoming bridge message as an [`EscalateRequest`].
/// Returns `None` when the message isn't an escalate request (lifecycle
/// traffic). Returns `Some(Err(...))` when the message was tagged as an
/// escalate request but the payload couldn't be decoded — the bridge still
/// replies with an `Err` response keyed by `request_id` if possible.
pub(crate) fn try_parse_escalate_request(
    value: &serde_json::Value,
) -> Option<std::result::Result<EscalateRequest, EscalateParseError>> {
    let rpc = value.get("rpc").and_then(|v| v.as_str())?;
    if rpc != ESCALATE_REQUEST_RPC {
        return None;
    }
    let request_id = value
        .get("request_id")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    // The `rpc` field is the bridge-layer envelope tag, not part of the
    // typed escalate schema. Strip it before deserializing so the generated
    // variant structs (which carry `#[serde(deny_unknown_fields)]`) don't
    // reject it.
    let mut inner = value.clone();
    if let Some(obj) = inner.as_object_mut() {
        obj.remove("rpc");
    }
    match serde_json::from_value::<EscalateRequest>(inner) {
        Ok(op) => Some(Ok(op)),
        Err(e) => Some(Err(EscalateParseError {
            request_id,
            message: format!("failed to decode escalate_request: {e}"),
        })),
    }
}

/// Error detail for a malformed escalate request. The bridge converts this
/// into an [`EscalateResponse::Err`] response so the subprocess doesn't
/// block forever waiting on a correlated response.
pub(crate) struct EscalateParseError {
    pub(crate) request_id: Option<String>,
    pub(crate) message: String,
}

impl EscalateParseError {
    pub(crate) fn into_response(self) -> EscalateResponse {
        EscalateResponse::Err(EscalateResponseErr {
            request_id: self.request_id.unwrap_or_default(),
            message: self.message,
        })
    }
}

pub(crate) fn process_bridge_message(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    what_the_node_reaches: &WhatAHelperPlacedNodeReaches,
    value: &serde_json::Value,
) -> Option<serde_json::Value> {
    let decode_started = std::time::Instant::now();
    let parsed = try_parse_escalate_request(value)?;
    let decoded = decode_started.elapsed();
    let is_a_frame_program = matches!(parsed, Ok(EscalateRequest::DeclareFrameProgram(_)));
    let mut response = match parsed {
        // Fire-and-forget ops (log) return `None` from the handler — no
        // reply is written back to the subprocess.
        Ok(op) => registry.counting_its_host_waits_on_gpu_work(|| {
            handle_escalate_op(sandbox, registry, what_the_node_reaches, op)
        })?,
        Err(err) => err.into_response(),
    };
    // A batch's reply says how long its decode and its whole handling took, so
    // the helper can tell the parent's time from the wire's.
    if is_a_frame_program && let EscalateResponse::Ok(answered) = &mut response {
        answered.parent_decode_ms = Some(milliseconds_of(decoded));
        answered.parent_handled_ms = Some(milliseconds_of(decode_started.elapsed()));
    }
    Some(envelope_response(response))
}

/// Public view of a failure to unwrap a response envelope. Hoisted so tests
/// can assert on the error text without stringly comparisons against
/// serde_json diagnostics.
#[cfg(test)]
pub(crate) fn parse_op_for_tests(value: &serde_json::Value) -> Result<EscalateRequest> {
    try_parse_escalate_request(value)
        .ok_or_else(|| Error::Runtime("not an escalate_request".to_string()))?
        .map_err(|e| Error::Runtime(e.message))
}

/// Frames a gate-held test runs at one fixed extent: a second of the starter
/// project's 30 fps.
#[cfg(test)]
pub(super) const FRAMES_AT_A_FIXED_EXTENT: usize = 30;

/// Run [`FRAMES_AT_A_FIXED_EXTENT`] frames of one per-frame op with the escalate
/// gate held on this thread, failing the test if a frame enters the gate — it
/// panics as a re-entry rather than blocking — or is refused.
#[cfg(test)]
pub(super) fn run_frames_with_the_escalate_gate_held(
    sandbox: &GpuContextLimitedAccess,
    per_frame_op_name: &str,
    mut run_one_frame: impl FnMut(usize) -> EscalateResponse,
) {
    use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};

    const ESCALATE_GATE_REENTRY_PANIC: &str = "EscalateGate::enter() called twice";

    let frames_under_the_held_gate = {
        let _escalate_gate_held_on_this_thread =
            sandbox.host_inner().escalate_gate().enter_scoped();
        catch_unwind(AssertUnwindSafe(|| {
            (0..FRAMES_AT_A_FIXED_EXTENT)
                .map(&mut run_one_frame)
                .collect::<Vec<_>>()
        }))
    };
    let responses = frames_under_the_held_gate.unwrap_or_else(|panic_payload| {
        let panic_message = panic_payload
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| panic_payload.downcast_ref::<&str>().copied())
            .unwrap_or_default();
        if panic_message.contains(ESCALATE_GATE_REENTRY_PANIC) {
            panic!("a per-frame {per_frame_op_name} entered the escalate gate: {panic_message}");
        }
        resume_unwind(panic_payload)
    });
    for (frame_index, response) in responses.into_iter().enumerate() {
        if let EscalateResponse::Err(refusal) = response {
            panic!(
                "frame {frame_index}'s {per_frame_op_name} was refused: {}",
                refusal.message
            );
        }
    }
}

/// Assert a per-frame op waits while another holder has its kernel, then runs
/// and succeeds once `held_kernel` is let go.
#[cfg(test)]
pub(super) fn assert_a_per_frame_op_waits_for_its_held_kernel_then_succeeds<HeldKernel>(
    per_frame_op_name: &str,
    held_kernel: HeldKernel,
    run_the_op: impl FnOnce() -> EscalateResponse + Send,
) {
    use std::sync::mpsc::{RecvTimeoutError, channel};
    use std::time::Duration;

    const AN_UNBLOCKED_OP_REPLIES_WITHIN: Duration = Duration::from_millis(300);
    const A_RELEASED_OP_REPLIES_WITHIN: Duration = Duration::from_secs(10);

    let (op_reply_sender, op_reply_receiver) = channel();
    std::thread::scope(|scope| {
        scope.spawn(move || {
            // Fails only once the test thread has stopped listening.
            let _ = op_reply_sender.send(run_the_op());
        });
        match op_reply_receiver.recv_timeout(AN_UNBLOCKED_OP_REPLIES_WITHIN) {
            Err(RecvTimeoutError::Timeout) => {}
            Ok(reply) => {
                panic!("the {per_frame_op_name} ran while another holder had its kernel: {reply:?}")
            }
            // The op panicked; the scope re-raises that panic when it joins.
            Err(RecvTimeoutError::Disconnected) => {
                drop(held_kernel);
                return;
            }
        }
        drop(held_kernel);
        let reply = op_reply_receiver
            .recv_timeout(A_RELEASED_OP_REPLIES_WITHIN)
            .unwrap_or_else(|_| {
                panic!("the {per_frame_op_name} never ran once its kernel was let go")
            });
        assert!(
            matches!(reply, EscalateResponse::Ok(_)),
            "the {per_frame_op_name} that waited must then succeed: {reply:?}"
        );
    });
}

/// A duration in milliseconds, as an escalate reply carries times.
fn milliseconds_of(duration: std::time::Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}
