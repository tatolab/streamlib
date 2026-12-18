// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A device-export copy whose readers each learn when it is done from a
//! timeline is answered at its submit, while the GPU is held back from running
//! it: a refill of a texture, whose staging the helper reads once it has waited
//! on the staging's exported timeline, and a copy back into a texture carrying
//! a completion timeline, whose readers wait on that timeline for the value
//! the reply names. A copy back into a pixel buffer, and a CPU readback copy,
//! are each answered once they have completed.

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::super::gpu_held_back_by_a_test_fixture::GpuLetGoOnDrop;
use super::super::handle_escalate_op;
use super::super::handle_lifecycle::EscalateHandleRegistry;
use crate::TexturePoolDescriptor;
use crate::core::compiler::compiler_ops::subprocess_escalate::WhatAHelperPlacedNodeReaches;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestCopyDeviceExportStagingBackToSurface, EscalateRequestRefillDeviceExportStaging,
    EscalateRequestRunCpuReadbackCopy, EscalateRequestRunCpuReadbackCopyDirection,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::EscalateResponseOk;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::{
    EscalateRequest, EscalateResponse,
};
use crate::core::context::{GpuContextLimitedAccess, SurfaceExportStagingResidency};
use crate::core::rhi::{PixelFormat, TextureFormat, TextureUsages};
use crate::core::test_support::rig_only_capability_skip::{
    RigOnlyCapability, skip_unless_this_machine_has,
};
use crate::vulkan::rhi::HostVulkanTimelineSemaphore;

const SIDE: u32 = 64;
/// How long the test keeps the GPU held back once a copy is asked for, before
/// it lets the GPU go from another thread.
const HELD_BACK_FOR: Duration = Duration::from_millis(200);
/// The bound on a wait for a value the GPU reaches once it is let go.
const A_LET_GO_COPY_LANDS_WITHIN_NS: u64 = 5_000_000_000;

/// The engine's context, where the device exports a timeline semaphore, so a
/// staging's timeline crosses to a helper; `None`, having printed the skip
/// line, where it exports none.
fn sandbox_whose_staging_timelines_cross() -> Option<GpuContextLimitedAccess> {
    let gpu = crate::core::context::GpuContext::init_for_platform_sync().ok()?;
    if skip_unless_this_machine_has(
        RigOnlyCapability::TimelineSemaphoreExport,
        gpu.gpu_capabilities().supports_semaphore_export,
    ) {
        return None;
    }
    Some(GpuContextLimitedAccess::new(gpu))
}

/// A `SIDE`² color texture copies may read and fill, registered under
/// `surface_id` with a completion timeline of its own; returned held with the
/// timeline.
fn texture_carrying_a_completion_timeline(
    sandbox: &GpuContextLimitedAccess,
    surface_id: &str,
) -> (
    crate::core::context::PooledTextureHandle,
    Arc<HostVulkanTimelineSemaphore>,
) {
    sandbox
        .escalate(|full| {
            let texture = full.host_inner().acquire_texture(
                &TexturePoolDescriptor::new(SIDE, SIDE, TextureFormat::Rgba8Unorm).with_usage(
                    TextureUsages::TEXTURE_BINDING
                        | TextureUsages::COPY_SRC
                        | TextureUsages::COPY_DST,
                ),
            )?;
            let completion_timeline = Arc::new(HostVulkanTimelineSemaphore::new(
                full.host_vulkan_device_arc()?.device(),
                0,
            )?);
            full.register_texture_with_completion_timeline(
                surface_id,
                texture.texture().clone(),
                Some(Arc::clone(&completion_timeline)),
            );
            Ok((texture, completion_timeline))
        })
        .expect("a texture whose writes signal a completion timeline")
}

/// The answer of `request`, refused as a test failure.
fn answered(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    request: EscalateRequest,
) -> EscalateResponseOk {
    match handle_escalate_op(
        sandbox,
        registry,
        &WhatAHelperPlacedNodeReaches::default(),
        request,
    )
    .expect("a staging copy always produces a response")
    {
        EscalateResponse::Ok(ok) => ok,
        refused => panic!("the copy was refused: {refused:?}"),
    }
}

fn refill(surface_id: &str) -> EscalateRequest {
    EscalateRequest::RefillDeviceExportStaging(EscalateRequestRefillDeviceExportStaging {
        request_id: "refill".into(),
        surface_id: surface_id.into(),
    })
}

fn copy_back(surface_id: &str) -> EscalateRequest {
    EscalateRequest::CopyDeviceExportStagingBackToSurface(
        EscalateRequestCopyDeviceExportStagingBackToSurface {
            request_id: "copy-back".into(),
            surface_id: surface_id.into(),
        },
    )
}

/// The value on the staging's timeline `ok` names.
fn staging_value_named(ok: &EscalateResponseOk) -> u64 {
    ok.timeline_value
        .as_deref()
        .expect("a staging whose timeline crosses names a value on it")
        .parse()
        .expect("a decimal value")
}

/// The staging `surface_id`'s copies at `residency` signal, and its timeline.
fn staging_timeline_of(
    sandbox: &GpuContextLimitedAccess,
    surface_id: &str,
    residency: SurfaceExportStagingResidency,
) -> Arc<HostVulkanTimelineSemaphore> {
    let staging = sandbox
        .surface_export_staging(surface_id, residency)
        .expect("the staging the copy minted");
    Arc::clone(
        staging
            .refill_done_timeline_another_process_waits_on()
            .expect("a staging whose timeline crosses"),
    )
}

/// A timeline the next staging copy waits on before the GPU runs it, held back
/// by the test.
fn hold_the_next_staging_copy_back(
    sandbox: &GpuContextLimitedAccess,
) -> Arc<HostVulkanTimelineSemaphore> {
    let held_back = Arc::new(
        HostVulkanTimelineSemaphore::new(sandbox.host_inner().device().inner.device(), 0)
            .expect("a timeline the test signals"),
    );
    sandbox
        .host_inner()
        .hold_the_next_staging_copy_back_until(Arc::clone(&held_back), 1);
    held_back
}

/// A refill of a texture is answered while the GPU is held back from running
/// it, naming the layout it leaves the texture in and no value on the
/// texture's completion timeline, as a copy only reading it signals none; let
/// go, the staging's timeline reaches the value answered.
///
/// Fail-without-fix: retire every device-export copy on the host before its
/// reply, and the refill waits for a GPU held back past the wait's bound, so
/// it is refused.
#[test]
fn a_refill_of_a_texture_is_answered_at_its_submit() {
    let Some(sandbox) = sandbox_whose_staging_timelines_cross() else {
        return;
    };
    let host_device = Arc::clone(&sandbox.host_inner().device().inner);
    let registry = EscalateHandleRegistry::new();
    let (_texture, completion_timeline) =
        texture_carrying_a_completion_timeline(&sandbox, "a-refilled-texture");

    let held_back = hold_the_next_staging_copy_back(&sandbox);
    let mut gpu = GpuLetGoOnDrop {
        host_device: &host_device,
        timeline: &held_back,
        let_go: false,
    };
    let refilled = answered(&sandbox, &registry, refill("a-refilled-texture"));
    let staging_timeline = staging_timeline_of(
        &sandbox,
        "a-refilled-texture",
        SurfaceExportStagingResidency::DeviceLocal,
    );
    let value_answered = staging_value_named(&refilled);
    assert!(
        staging_timeline.current_value().expect("a timeline read") < value_answered,
        "the refill was answered before the GPU ran it"
    );
    let texture_after = refilled
        .texture_layouts_after_the_run
        .as_deref()
        .expect("a copy of a texture names the layout it leaves it in");
    assert_eq!(texture_after.len(), 1);
    assert_eq!(texture_after[0].surface_id, "a-refilled-texture");
    assert_eq!(
        texture_after[0].image_layout,
        streamlib_consumer_rhi::VulkanLayout::GENERAL.0,
        "a never-written texture rests in GENERAL after a copy reads it"
    );
    assert_eq!(
        texture_after[0].timeline_value, None,
        "a copy only reading a texture signals nothing on its completion timeline"
    );
    assert_eq!(
        completion_timeline
            .current_value()
            .expect("a timeline read"),
        0
    );

    gpu.let_go();
    staging_timeline
        .wait(value_answered, A_LET_GO_COPY_LANDS_WITHIN_NS)
        .expect("let go, the refill lands");
}

/// A copy back into a texture carrying a completion timeline is answered
/// while the GPU is held back from running it, naming the value it signals on
/// that timeline, which the timeline has not reached; let go, the texture's
/// completion timeline and the staging's reach the values answered, and the
/// texture's latest submitted write is the copy's.
///
/// Fail-without-fix: retire every device-export copy on the host before its
/// reply, and the copy back waits for a GPU held back past the wait's bound,
/// so it is refused; name no completion value in its reply, and its readers
/// in other processes read the texture before the copy writes it.
#[test]
fn a_copy_back_into_a_texture_carrying_a_completion_timeline_is_answered_at_its_submit() {
    let Some(sandbox) = sandbox_whose_staging_timelines_cross() else {
        return;
    };
    let host_device = Arc::clone(&sandbox.host_inner().device().inner);
    let registry = EscalateHandleRegistry::new();
    let (_texture, completion_timeline) =
        texture_carrying_a_completion_timeline(&sandbox, "a-texture-written-back");
    let read_in = answered(&sandbox, &registry, refill("a-texture-written-back"));
    let staging_timeline = staging_timeline_of(
        &sandbox,
        "a-texture-written-back",
        SurfaceExportStagingResidency::DeviceLocal,
    );
    staging_timeline
        .wait(staging_value_named(&read_in), A_LET_GO_COPY_LANDS_WITHIN_NS)
        .expect("the frame is read in");

    let held_back = hold_the_next_staging_copy_back(&sandbox);
    let mut gpu = GpuLetGoOnDrop {
        host_device: &host_device,
        timeline: &held_back,
        let_go: false,
    };
    let written_back = answered(&sandbox, &registry, copy_back("a-texture-written-back"));
    let staging_value = staging_value_named(&written_back);
    let texture_after = written_back
        .texture_layouts_after_the_run
        .as_deref()
        .expect("a copy of a texture names the layout it leaves it in");
    assert_eq!(texture_after.len(), 1);
    assert_eq!(texture_after[0].surface_id, "a-texture-written-back");
    let completion_value: u64 = texture_after[0]
        .timeline_value
        .as_deref()
        .expect("a copy writing a texture names the value it signals on its completion timeline")
        .parse()
        .expect("a decimal value");
    assert!(
        completion_timeline
            .current_value()
            .expect("a timeline read")
            < completion_value,
        "the copy back was answered before the GPU ran it"
    );
    assert!(staging_timeline.current_value().expect("a timeline read") < staging_value);

    gpu.let_go();
    completion_timeline
        .wait(completion_value, A_LET_GO_COPY_LANDS_WITHIN_NS)
        .expect("let go, the copy back signals the texture's completion timeline");
    staging_timeline
        .wait(staging_value, A_LET_GO_COPY_LANDS_WITHIN_NS)
        .expect("let go, the copy back signals the staging's timeline");
    let registration = sandbox
        .host_inner()
        .producer_registered_texture_for_surface_id("a-texture-written-back")
        .expect("the texture stays registered");
    assert_eq!(
        registration
            .completion_timeline()
            .expect("the texture carries its completion timeline")
            .latest_submitted_write(),
        Some(completion_value),
        "a reader of the texture's latest write waits for the copy back"
    );
}

/// Let the GPU go from another thread once `HELD_BACK_FOR` has passed, so a
/// copy answered only once it completes is answered after that.
fn let_the_gpu_go_after_a_while(held_back: &Arc<HostVulkanTimelineSemaphore>) {
    let held_back = Arc::clone(held_back);
    std::thread::spawn(move || {
        std::thread::sleep(HELD_BACK_FOR);
        held_back.signal_host(1).expect("the GPU is let go");
    });
}

/// A copy back into a pixel buffer, which the helper writes through its own
/// mapping with no wait on the GPU, is answered only once it has completed:
/// held back on the GPU until another thread lets it go, it is answered
/// after the staging's timeline reached the value it names.
///
/// Fail-without-fix: answer a copy touching a pixel buffer at its submit, and
/// the reply lands while the timeline is still short of its value.
#[test]
fn a_copy_back_into_a_pixel_buffer_is_answered_once_it_completes() {
    let Some(sandbox) = sandbox_whose_staging_timelines_cross() else {
        return;
    };
    let host_device = Arc::clone(&sandbox.host_inner().device().inner);
    let registry = EscalateHandleRegistry::new();
    let (pool_id, _pooled_backing) = sandbox
        .host_inner()
        .acquire_pixel_buffer(SIDE, SIDE, PixelFormat::Rgba32)
        .expect("a pooled pixel buffer, its own sole backing");
    let surface_id = pool_id.to_string();
    let read_in = answered(&sandbox, &registry, refill(&surface_id));
    let staging_timeline = staging_timeline_of(
        &sandbox,
        &surface_id,
        SurfaceExportStagingResidency::DeviceLocal,
    );
    assert!(
        staging_timeline.current_value().expect("a timeline read") >= staging_value_named(&read_in),
        "a refill of a pixel buffer is answered once it completes"
    );

    let held_back = hold_the_next_staging_copy_back(&sandbox);
    let _gpu = GpuLetGoOnDrop {
        host_device: &host_device,
        timeline: &held_back,
        let_go: false,
    };
    let asked_at = Instant::now();
    let_the_gpu_go_after_a_while(&held_back);
    let written_back = answered(&sandbox, &registry, copy_back(&surface_id));
    assert!(
        staging_timeline.current_value().expect("a timeline read")
            >= staging_value_named(&written_back),
        "the copy back into a pixel buffer was answered before it completed"
    );
    assert!(asked_at.elapsed() >= HELD_BACK_FOR);
    assert_eq!(written_back.texture_layouts_after_the_run, None);
}

/// A CPU readback copy out of a texture carrying a completion timeline is
/// answered only once it has completed, as every CPU readback copy is: its
/// staging is written by the helper's CPU with no wait of its own.
///
/// Fail-without-fix: answer a CPU readback copy at its submit as a
/// device-export copy is, and the reply lands while the staging's timeline
/// is still short of its value.
#[test]
fn a_cpu_readback_copy_out_of_a_texture_is_answered_once_it_completes() {
    let Some(sandbox) = sandbox_whose_staging_timelines_cross() else {
        return;
    };
    let host_device = Arc::clone(&sandbox.host_inner().device().inner);
    let registry = EscalateHandleRegistry::new();
    let (_texture, _completion_timeline) =
        texture_carrying_a_completion_timeline(&sandbox, "a-texture-read-on-the-cpu");

    let held_back = hold_the_next_staging_copy_back(&sandbox);
    let _gpu = GpuLetGoOnDrop {
        host_device: &host_device,
        timeline: &held_back,
        let_go: false,
    };
    let_the_gpu_go_after_a_while(&held_back);
    let read_back = answered(
        &sandbox,
        &registry,
        EscalateRequest::RunCpuReadbackCopy(EscalateRequestRunCpuReadbackCopy {
            request_id: "cpu-readback".into(),
            surface_id: "a-texture-read-on-the-cpu".into(),
            direction: EscalateRequestRunCpuReadbackCopyDirection::ImageToBuffer,
        }),
    );
    let staging_timeline = staging_timeline_of(
        &sandbox,
        "a-texture-read-on-the-cpu",
        SurfaceExportStagingResidency::HostVisible,
    );
    assert!(
        staging_timeline.current_value().expect("a timeline read")
            >= staging_value_named(&read_back),
        "the CPU readback copy was answered before it completed"
    );
}
