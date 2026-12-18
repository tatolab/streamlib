// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A trace writing a storage image whose writes signal a completion timeline
//! signals it in its own submission, as a batch of passes writing the image
//! does, and its reply names the value.

use std::sync::Arc;

use super::super::super::gpu_held_back_by_a_test_fixture::a_write_outside_a_pass_list_held_back_on_the_gpu;
use super::*;
use crate::vulkan::rhi::HostVulkanTimelineSemaphore;

const SIGNALED_OUTPUT_SURFACE_ID: &str = "traced-output-carrying-a-completion-timeline";

/// A trace into a storage image whose writes signal a completion timeline,
/// held back on the GPU behind the barrier ahead of it: the trace records the
/// value it signals on the image's timeline after the barrier's, which the
/// timeline reaches once the GPU is let go; the reply names that value beside
/// the layout the image rests in.
///
/// Fail-without-fix: submit the trace signaling nothing, and the image's
/// latest write is the barrier's, so the reply names no value for it and a
/// reader checking it out waits for the barrier alone.
#[test]
fn a_trace_signals_the_completion_timeline_of_the_storage_image_it_writes() {
    let Some(scene) = make_ray_traced_scene_if_available() else {
        println!("a_trace_signals_the_completion_timeline: no RT device — skipping");
        return;
    };
    let _held_signaled_output = scene
        .sandbox
        .escalate(|full| {
            let output = full.host_inner().acquire_texture(
                &TexturePoolDescriptor::new(
                    TRACED_GRID_WIDTH,
                    TRACED_GRID_HEIGHT,
                    TextureFormat::Rgba8Unorm,
                )
                .with_usage(TextureUsages::STORAGE_BINDING | TextureUsages::COPY_SRC),
            )?;
            let completion_timeline = Arc::new(HostVulkanTimelineSemaphore::new(
                full.host_vulkan_device_arc()?.device(),
                0,
            )?);
            full.register_texture_with_completion_timeline(
                SIGNALED_OUTPUT_SURFACE_ID,
                output.texture().clone(),
                Some(completion_timeline),
            );
            Ok(output)
        })
        .expect("a storage image whose writes signal a completion timeline");

    let (response, value_signaled) = a_write_outside_a_pass_list_held_back_on_the_gpu(
        scene.sandbox.host_inner(),
        SIGNALED_OUTPUT_SURFACE_ID,
        || {
            scene.trace(make_run_req(
                "trace-held-back",
                &scene.kernel_id,
                &scene.tlas_id,
                SIGNALED_OUTPUT_SURFACE_ID,
            ))
        },
    );
    let EscalateResponse::Ok(ok) = response else {
        panic!("the trace was refused: {response:?}");
    };
    let image_after = ok
        .texture_layouts_after_the_run
        .expect("a trace names the layout each image it binds rests in");
    let signaled_output = image_after
        .iter()
        .find(|after| after.surface_id == SIGNALED_OUTPUT_SURFACE_ID)
        .expect("the trace names its storage image");
    assert_eq!(
        signaled_output.image_layout,
        streamlib_consumer_rhi::VulkanLayout::GENERAL.0
    );
    assert_eq!(
        signaled_output.timeline_value,
        Some(value_signaled.to_string()),
        "the reply names the value the trace signaled"
    );
}
