// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A list of a copy alone, or of a mip-chain fill alone, writing a texture
//! whose writes signal a completion timeline, signals it in its own
//! submission and is answered at its submit, as a list that draws or
//! dispatches is.

use std::sync::Arc;
use std::time::Duration;

use super::super::super::gpu_held_back_by_a_test_fixture::GpuLetGoOnDrop;
use super::super::super::pass_lists::one_pass_lists_for_tests::{a_copy_of, a_mip_chain_fill_of};
use super::a_picture_handed_off_at_its_submit_tests::A_WAIT_RUNS_OUT_WHILE_HELD_BACK_AFTER;
use super::*;
use crate::vulkan::rhi::HostVulkanTimelineSemaphore;

const SIDE: u32 = 64;

/// The bound on a wait for a value the GPU reaches once it is let go.
const A_LET_GO_LIST_LANDS_WITHIN: Duration = Duration::from_secs(10);

/// A `SIDE`² RGBA8 texture of `mip_level_count` levels registered as
/// `surface_id`, its level 0 filled from the CPU, whose writes signal a
/// completion timeline of its own where `carries_a_completion_timeline`.
fn a_filled_texture(
    sandbox: &GpuContextLimitedAccess,
    surface_id: &str,
    mip_level_count: u32,
    carries_a_completion_timeline: bool,
) -> (
    crate::core::context::PooledTextureHandle,
    Option<Arc<HostVulkanTimelineSemaphore>>,
) {
    sandbox
        .escalate(|full| {
            let texture = full.host_inner().acquire_texture(
                &TexturePoolDescriptor::new(SIDE, SIDE, TextureFormat::Rgba8Unorm)
                    .with_usage(
                        TextureUsages::TEXTURE_BINDING
                            | TextureUsages::COPY_SRC
                            | TextureUsages::COPY_DST,
                    )
                    .with_mip_level_count(mip_level_count),
            )?;
            let completion_timeline = if carries_a_completion_timeline {
                Some(Arc::new(HostVulkanTimelineSemaphore::new(
                    full.host_vulkan_device_arc()?.device(),
                    0,
                )?))
            } else {
                None
            };
            full.register_texture_with_completion_timeline(
                surface_id,
                texture.texture().clone(),
                completion_timeline.clone(),
            );
            let (_pool_id, filled_from) =
                full.acquire_pixel_buffer(SIDE, SIDE, PixelFormat::Rgba32)?;
            filled_from.write_this_plane_from(0, &vec![0x80; (SIDE * SIDE * 4) as usize])?;
            full.copy_pixel_buffer_to_texture(
                &filled_from,
                texture.texture(),
                surface_id,
                SIDE,
                SIDE,
            )?;
            Ok((texture, completion_timeline))
        })
        .expect("a filled texture")
}

/// Answer `list` while the GPU is held back from running it, and check it was
/// answered at its submit without a host wait on the GPU, naming a value on
/// `written`'s completion timeline the timeline has not reached; let go, the
/// timeline reaches it.
fn a_list_alone_answered_at_its_submit(
    sandbox: &GpuContextLimitedAccess,
    list: EscalateRequest,
    written: &str,
    completion_timeline: &HostVulkanTimelineSemaphore,
) {
    let registry = EscalateHandleRegistry::new();
    let host_device = Arc::clone(&sandbox.host_inner().device().inner);
    let gate = Arc::new(
        HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a host timeline"),
    );
    sandbox
        .host_inner()
        .hold_the_next_pass_list_back_until(Arc::clone(&gate), 1);
    let mut gpu = GpuLetGoOnDrop {
        host_device: &host_device,
        timeline: &gate,
        let_go: false,
    };
    sandbox
        .host_inner()
        .wait_on_a_batchs_submission_at_most(Some(A_WAIT_RUNS_OUT_WHILE_HELD_BACK_AFTER));
    let waits_before = sandbox.host_inner().counted_host_waits_on_gpu_work_count();
    let response = answered(sandbox, &registry, list);
    let waited = sandbox.host_inner().counted_host_waits_on_gpu_work_count() - waits_before;
    sandbox
        .host_inner()
        .wait_on_a_batchs_submission_at_most(None);
    assert!(
        matches!(response, EscalateResponse::Ok(_)),
        "the list was not answered at its submit: {response:?}"
    );
    assert_eq!(waited, 0, "the list waited on the GPU");
    let value_signaled = completion_value_the_reply_names(&response, written)
        .expect("the list signals the texture it writes");
    assert!(
        completion_timeline
            .current_value()
            .expect("the timeline reads")
            < value_signaled,
        "the texture's timeline reached the list's value while the GPU was held back"
    );
    gpu.let_go();
    gpu.drain();
    completion_timeline
        .wait(value_signaled, A_LET_GO_LIST_LANDS_WITHIN.as_nanos() as u64)
        .expect("let go, the list signals the texture's completion timeline");
}

/// A list of a copy alone into a texture carrying a completion timeline is
/// answered at its submit while the GPU is held back, naming the value its
/// submission signals on the texture's timeline.
///
/// Fail-without-fix: leave a copy's destination out of what a list writes,
/// and the reply names no value for it.
#[test]
fn a_list_of_a_copy_alone_signals_the_texture_it_writes_and_is_answered_at_its_submit() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_list_of_a_copy_alone: no GPU — skipping");
        return;
    };
    let (_source, _) = a_filled_texture(&sandbox, "copied-from", 1, false);
    let (_destination, completion_timeline) = a_filled_texture(&sandbox, "copied-into", 1, true);
    a_list_alone_answered_at_its_submit(
        &sandbox,
        a_copy_of("copy-alone", "copied-from", "copied-into"),
        "copied-into",
        &completion_timeline.expect("the destination carries a completion timeline"),
    );
}

/// A list of a mip-chain fill alone of a texture carrying a completion
/// timeline is answered at its submit while the GPU is held back, naming the
/// value its submission signals on the texture's timeline.
///
/// Fail-without-fix: leave a fill's texture out of what a list writes, and
/// the reply names no value for it.
#[test]
fn a_list_of_a_mip_chain_fill_alone_signals_the_texture_it_writes_and_is_answered_at_its_submit() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_list_of_a_mip_chain_fill_alone: no GPU — skipping");
        return;
    };
    let (_chain, completion_timeline) = a_filled_texture(
        &sandbox,
        "chain-filled",
        crate::core::rhi::full_mip_chain_level_count(SIDE, SIDE),
        true,
    );
    a_list_alone_answered_at_its_submit(
        &sandbox,
        a_mip_chain_fill_of("fill-alone", "chain-filled"),
        "chain-filled",
        &completion_timeline.expect("the chain carries a completion timeline"),
    );
}
