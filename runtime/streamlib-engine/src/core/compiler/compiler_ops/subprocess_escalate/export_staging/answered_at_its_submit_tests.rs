// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A device-export copy whose readers each learn when it is done from a
//! timeline is answered at its submit, while the GPU is held back from running
//! it: a refill of a texture, whose staging the helper reads once it has waited
//! on the staging's exported timeline, and a copy back into a texture carrying
//! a completion timeline, whose readers wait on that timeline for the value
//! the reply names, and a refill of a tensor carrying a completion timeline,
//! which it signals. A copy whose readers learn when it is done from nothing
//! but its wait, one touching a pixel buffer, a texture carrying no completion
//! timeline, a texture handed out as a raw handle or a tensor carrying no
//! completion timeline, and a CPU readback copy, are each answered once they
//! have completed.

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
use crate::core::context::texture_pools_and_rings::surface_completion_timeline::SurfaceCompletionTimeline;
use crate::core::context::{
    GpuContextLimitedAccess, StorageBufferAllocationFlavor, SurfaceExportStagingResidency,
};
use crate::core::rhi::{
    PixelFormat, TensorElementType, TensorStorageBufferLayout, TextureFormat, TextureUsages,
};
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
        .hold_the_next_write_outside_a_pass_list_back_until(Arc::clone(&held_back), 1);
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
/// copy answered only once it completes is answered after that. The thread
/// lets it go however the test ends, so the GPU is never left waiting.
fn let_the_gpu_go_after_a_while(
    held_back: &Arc<HostVulkanTimelineSemaphore>,
) -> std::thread::JoinHandle<()> {
    let held_back = Arc::clone(held_back);
    std::thread::spawn(move || {
        std::thread::sleep(HELD_BACK_FOR);
        held_back.signal_host(1).expect("the GPU is let go");
    })
}

/// A staging copy's answer, asked for while the GPU was held back until
/// another thread let it go, with what was true the moment it was answered.
struct AnsweredWhileTheGpuWasHeldBack {
    ok: EscalateResponseOk,
    answered_after: Duration,
    staging_value_reached_when_answered: u64,
}

impl AnsweredWhileTheGpuWasHeldBack {
    /// The answer of the staging copy `request` of `surface_id` at
    /// `residency`, its GPU work held back until `HELD_BACK_FOR` has passed.
    /// How long it took and how far the staging's timeline had reached are
    /// read as it is answered, before the thread letting the GPU go is joined.
    fn asking(
        sandbox: &GpuContextLimitedAccess,
        registry: &EscalateHandleRegistry,
        request: EscalateRequest,
        surface_id: &str,
        residency: SurfaceExportStagingResidency,
    ) -> Self {
        let held_back = hold_the_next_staging_copy_back(sandbox);
        let asked_at = Instant::now();
        let gpu_let_go = let_the_gpu_go_after_a_while(&held_back);
        let ok = answered(sandbox, registry, request);
        let answered_after = asked_at.elapsed();
        let staging_value_reached_when_answered =
            staging_timeline_of(sandbox, surface_id, residency)
                .current_value()
                .expect("a timeline read");
        gpu_let_go.join().expect("the GPU is let go");
        Self {
            ok,
            answered_after,
            staging_value_reached_when_answered,
        }
    }

    /// Fail, naming `copy`, unless it was answered only once it completed:
    /// after the GPU was let go, with the staging's timeline at the value
    /// the answer names.
    fn assert_answered_once_it_completed(&self, copy: &str) {
        assert!(
            self.staging_value_reached_when_answered >= staging_value_named(&self.ok),
            "{copy} was answered before it completed"
        );
        assert!(
            self.answered_after >= HELD_BACK_FOR,
            "{copy} was answered before the GPU was let go"
        );
    }
}

/// A pooled pixel buffer, its own sole backing, so a copy back may write it;
/// answered with the surface id it is named by.
fn a_pooled_pixel_buffer(
    sandbox: &GpuContextLimitedAccess,
) -> (String, crate::core::rhi::PixelBuffer) {
    let (pool_id, pooled_backing) = sandbox
        .host_inner()
        .acquire_pixel_buffer(SIDE, SIDE, PixelFormat::Rgba32)
        .expect("a pooled pixel buffer, its own sole backing");
    (pool_id.to_string(), pooled_backing)
}

/// A refill of a pixel buffer, whose staging the helper reads through its
/// own mapping, is answered only once it has completed: held back on the GPU
/// until another thread lets it go, it is answered after the staging's
/// timeline reached the value it names.
///
/// Fail-without-fix: answer a copy touching a pixel buffer at its submit, and
/// the reply lands while the timeline is still short of its value.
#[test]
fn a_refill_of_a_pixel_buffer_is_answered_once_it_completes() {
    let Some(sandbox) = sandbox_whose_staging_timelines_cross() else {
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let (surface_id, _pooled_backing) = a_pooled_pixel_buffer(&sandbox);

    AnsweredWhileTheGpuWasHeldBack::asking(
        &sandbox,
        &registry,
        refill(&surface_id),
        &surface_id,
        SurfaceExportStagingResidency::DeviceLocal,
    )
    .assert_answered_once_it_completed("the refill of a pixel buffer");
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
    let registry = EscalateHandleRegistry::new();
    let (surface_id, _pooled_backing) = a_pooled_pixel_buffer(&sandbox);
    read_the_frame_in(&sandbox, &registry, &surface_id);

    let written_back = AnsweredWhileTheGpuWasHeldBack::asking(
        &sandbox,
        &registry,
        copy_back(&surface_id),
        &surface_id,
        SurfaceExportStagingResidency::DeviceLocal,
    );
    written_back.assert_answered_once_it_completed("the copy back into a pixel buffer");
    assert_eq!(written_back.ok.texture_layouts_after_the_run, None);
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
    let registry = EscalateHandleRegistry::new();
    let (_texture, _completion_timeline) =
        texture_carrying_a_completion_timeline(&sandbox, "a-texture-read-on-the-cpu");

    AnsweredWhileTheGpuWasHeldBack::asking(
        &sandbox,
        &registry,
        EscalateRequest::RunCpuReadbackCopy(EscalateRequestRunCpuReadbackCopy {
            request_id: "cpu-readback".into(),
            surface_id: "a-texture-read-on-the-cpu".into(),
            direction: EscalateRequestRunCpuReadbackCopyDirection::ImageToBuffer,
        }),
        "a-texture-read-on-the-cpu",
        SurfaceExportStagingResidency::HostVisible,
    )
    .assert_answered_once_it_completed("the CPU readback copy");
}

/// Read `surface_id`'s frame into its device-export staging, and wait for it
/// to land, so a copy back of it is asked for over a frame already read in.
fn read_the_frame_in(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    surface_id: &str,
) {
    let read_in = answered(sandbox, registry, refill(surface_id));
    staging_timeline_of(
        sandbox,
        surface_id,
        SurfaceExportStagingResidency::DeviceLocal,
    )
    .wait(staging_value_named(&read_in), A_LET_GO_COPY_LANDS_WITHIN_NS)
    .expect("the frame is read in");
}

/// A copy back into a texture carrying no completion timeline, which another
/// process may import, is answered only once it has completed: its readers
/// learn when it is done from nothing else.
///
/// Fail-without-fix: answer every device-export copy at its submit whatever
/// its readers wait on, and the reply lands while the staging's timeline is
/// still short of its value.
#[test]
fn a_copy_back_into_a_crossing_texture_carrying_no_completion_timeline_is_answered_once_it_completes()
 {
    let Some(sandbox) = sandbox_whose_staging_timelines_cross() else {
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let surface_id = "a-crossing-texture-with-no-completion-timeline";
    let _texture = sandbox
        .escalate(|full| {
            let texture = full.host_inner().acquire_texture(
                &TexturePoolDescriptor::new(SIDE, SIDE, TextureFormat::Rgba8Unorm).with_usage(
                    TextureUsages::TEXTURE_BINDING
                        | TextureUsages::COPY_SRC
                        | TextureUsages::COPY_DST,
                ),
            )?;
            full.register_texture(surface_id, texture.texture().clone());
            Ok(texture)
        })
        .expect("a texture whose writes signal no completion timeline");
    let registration = sandbox
        .host_inner()
        .producer_registered_texture_for_surface_id(surface_id)
        .expect("the texture is registered");
    assert!(registration.completion_timeline().is_none());
    assert!(registration.may_cross_a_process());
    read_the_frame_in(&sandbox, &registry, surface_id);

    AnsweredWhileTheGpuWasHeldBack::asking(
        &sandbox,
        &registry,
        copy_back(surface_id),
        surface_id,
        SurfaceExportStagingResidency::DeviceLocal,
    )
    .assert_answered_once_it_completed(
        "the copy back into a crossing texture carrying no completion timeline",
    );
}

/// A copy back into a texture handed out as a raw handle is answered only
/// once it has completed, though the texture carries a completion timeline:
/// a holder of the raw handle waits on no timeline.
///
/// Fail-without-fix: answer every device-export copy at its submit whatever
/// its readers wait on, and the reply lands while the staging's timeline is
/// still short of its value.
#[test]
fn a_copy_back_into_a_texture_exported_as_a_raw_handle_is_answered_once_it_completes() {
    let Some(sandbox) = sandbox_whose_staging_timelines_cross() else {
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let surface_id = "a-texture-exported-as-a-raw-handle";
    let (_texture, _completion_timeline) =
        texture_carrying_a_completion_timeline(&sandbox, surface_id);
    sandbox
        .host_inner()
        .order_a_raw_handle_export_after_every_write(surface_id)
        .expect("the texture is handed out as a raw handle");
    read_the_frame_in(&sandbox, &registry, surface_id);

    AnsweredWhileTheGpuWasHeldBack::asking(
        &sandbox,
        &registry,
        copy_back(surface_id),
        surface_id,
        SurfaceExportStagingResidency::DeviceLocal,
    )
    .assert_answered_once_it_completed("the copy back into a texture exported as a raw handle");
}

/// A tensor another process may import, registered under a fresh surface id
/// as a helper's acquisition registers it, carrying a completion timeline of
/// its own where `carries_a_completion_timeline`; returned with its id.
fn a_registered_crossing_tensor(
    sandbox: &GpuContextLimitedAccess,
    carries_a_completion_timeline: bool,
) -> (crate::core::rhi::Buffer, String) {
    let gpu = sandbox.host_inner();
    let tensor = gpu
        .acquire_storage_buffer_of_flavor(
            &TensorStorageBufferLayout::new(vec![478, 3], TensorElementType::Float32)
                .expect("a 478x3 float32 layout"),
            StorageBufferAllocationFlavor::CrossesToAHelperProcess,
        )
        .expect("acquire a tensor that crosses to a helper");
    assert!(tensor.completion_timeline().is_none());
    if carries_a_completion_timeline {
        let produce_done = gpu.create_timeline_semaphore(0).expect("a timeline");
        tensor
            .host_inner()
            .carry_a_completion_timeline(Arc::new(SurfaceCompletionTimeline::over(produce_done)))
            .expect("a tensor carrying no timeline takes one");
    }
    let slot_id = uuid::Uuid::new_v4().to_string();
    gpu.register_buffer_in_the_parent_wide_map(&slot_id, tensor.clone());
    (tensor, format!("{slot_id}#1"))
}

/// A refill of a tensor carrying no completion timeline is answered only once
/// it has completed: the tensor's rewrite outside the engine is ordered
/// against the copy's read of it by nothing else.
///
/// Fail-without-fix: answer every device-export copy at its submit whatever
/// its readers wait on, and the reply lands while the staging's timeline is
/// still short of its value.
#[test]
fn a_refill_of_a_tensor_carrying_no_completion_timeline_is_answered_once_it_completes() {
    let Some(sandbox) = sandbox_whose_staging_timelines_cross() else {
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let (_tensor, surface_id) = a_registered_crossing_tensor(&sandbox, false);

    AnsweredWhileTheGpuWasHeldBack::asking(
        &sandbox,
        &registry,
        refill(&surface_id),
        &surface_id,
        SurfaceExportStagingResidency::DeviceLocal,
    )
    .assert_answered_once_it_completed("the refill of a tensor carrying no completion timeline");
}

/// A refill of a tensor carrying a completion timeline is answered while the
/// GPU is held back from running it, and signals the tensor's timeline, so a
/// rewrite of the tensor outside the engine waits for the copy's read; let
/// go, both timelines reach the values the copy signals.
///
/// Fail-without-fix: retire every copy reading a tensor on the host before
/// its reply, and the refill waits for a GPU held back past the wait's
/// bound, so it is refused; signal nothing on the tensor's timeline, and its
/// latest submitted write is not the copy's.
#[test]
fn a_refill_of_a_tensor_carrying_a_completion_timeline_is_answered_at_its_submit() {
    let Some(sandbox) = sandbox_whose_staging_timelines_cross() else {
        return;
    };
    let host_device = Arc::clone(&sandbox.host_inner().device().inner);
    let registry = EscalateHandleRegistry::new();
    let (tensor, surface_id) = a_registered_crossing_tensor(&sandbox, true);
    let completion_timeline = Arc::clone(
        tensor
            .completion_timeline()
            .expect("the tensor carries a completion timeline"),
    );

    let held_back = hold_the_next_staging_copy_back(&sandbox);
    let mut gpu = GpuLetGoOnDrop {
        host_device: &host_device,
        timeline: &held_back,
        let_go: false,
    };
    let refilled = answered(&sandbox, &registry, refill(&surface_id));
    let staging_timeline = staging_timeline_of(
        &sandbox,
        &surface_id,
        SurfaceExportStagingResidency::DeviceLocal,
    );
    let staging_value = staging_value_named(&refilled);
    assert!(
        staging_timeline.current_value().expect("a timeline read") < staging_value,
        "the refill was answered before the GPU ran it"
    );
    let completion_value = completion_timeline
        .latest_submitted_write()
        .expect("the refill signals the tensor's completion timeline");
    assert!(
        completion_timeline
            .timeline()
            .current_value()
            .expect("a timeline read")
            < completion_value
    );
    assert_eq!(refilled.texture_layouts_after_the_run, None);

    gpu.let_go();
    staging_timeline
        .wait(staging_value, A_LET_GO_COPY_LANDS_WITHIN_NS)
        .expect("let go, the refill lands");
    completion_timeline
        .timeline()
        .wait(completion_value, A_LET_GO_COPY_LANDS_WITHIN_NS)
        .expect("let go, the refill signals the tensor's completion timeline");
}
