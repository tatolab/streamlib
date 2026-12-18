// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A conversion into a texture whose writes signal a completion timeline
//! signals it in its own submission, as a batch of passes writing the texture
//! does, and its reply names the value.

use std::sync::Arc;

use super::super::gpu_held_back_by_a_test_fixture::a_write_outside_a_pass_list_held_back_on_the_gpu;
use super::super::handle_escalate_op;
use super::super::handle_lifecycle::EscalateHandleRegistry;
use super::tests::{
    PIXEL_HEIGHT, PIXEL_WIDTH, a_pooled_yuyv_frame, assert_white_left_and_black_right,
    bt709_limited, gpu_or_skip, read_registered_texture, storage_and_copy_usage,
};
use crate::core::compiler::compiler_ops::subprocess_escalate::WhatAHelperPlacedNodeReaches;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateRequestConvertSurfaceInto;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::{
    EscalateRequest, EscalateResponse,
};
use crate::core::context::GpuContextLimitedAccess;
use crate::core::rhi::{TextureDescriptor, TextureFormat, VulkanLayout};
use crate::vulkan::rhi::HostVulkanTimelineSemaphore;

const DESTINATION_SURFACE_ID: &str = "converted-into-a-texture-carrying-a-completion-timeline";

/// A pooled YUYV frame converted into an RGBA texture whose writes signal a
/// completion timeline, held back on the GPU: the conversion records the
/// value it signals on the texture's timeline, which the timeline has not
/// reached while the GPU is held back, and reaches once it is let go; the
/// reply names that value beside the layout the conversion left the texture
/// in, and the texture holds the converted pixels.
///
/// Fail-without-fix: submit the conversion signaling nothing, and the texture
/// records no latest write, so a reader checking it out waits for nothing.
#[test]
fn a_conversion_signals_the_completion_timeline_of_the_texture_it_writes() {
    let Some(gpu) = gpu_or_skip("a_conversion_signals_the_completion_timeline") else {
        return;
    };
    let (source_id, _pooled) = a_pooled_yuyv_frame(&gpu);
    let destination = gpu
        .device()
        .create_texture(
            &TextureDescriptor::new(PIXEL_WIDTH, PIXEL_HEIGHT, TextureFormat::Rgba8Unorm)
                .with_usage(storage_and_copy_usage()),
        )
        .expect("create a texture");
    let completion_timeline = Arc::new(
        HostVulkanTimelineSemaphore::new(gpu.device().inner.device(), 0)
            .expect("a completion timeline"),
    );
    gpu.register_texture_with_completion_timeline(
        DESTINATION_SURFACE_ID,
        destination,
        Some(completion_timeline),
    );
    let registry = EscalateHandleRegistry::new();
    let sandbox = GpuContextLimitedAccess::new(gpu.clone());

    let (response, value_signaled) =
        a_write_outside_a_pass_list_held_back_on_the_gpu(&gpu, DESTINATION_SURFACE_ID, || {
            handle_escalate_op(
                &sandbox,
                &registry,
                &WhatAHelperPlacedNodeReaches::default(),
                EscalateRequest::ConvertSurfaceInto(EscalateRequestConvertSurfaceInto {
                    request_id: "convert-held-back".into(),
                    source_surface_id: source_id.clone(),
                    destination_surface_id: DESTINATION_SURFACE_ID.into(),
                    ycbcr_side_color: bt709_limited(),
                }),
            )
            .expect("convert_surface_into is request/response")
        });
    let EscalateResponse::Ok(ok) = response else {
        panic!("the conversion was refused: {response:?}");
    };
    let texture_after = ok
        .texture_layouts_after_the_run
        .expect("a conversion names the layout it left its texture in");
    assert_eq!(texture_after.len(), 1);
    assert_eq!(texture_after[0].surface_id, DESTINATION_SURFACE_ID);
    assert_eq!(
        texture_after[0].image_layout,
        VulkanLayout::SHADER_READ_ONLY_OPTIMAL.0
    );
    assert_eq!(
        texture_after[0].timeline_value,
        Some(value_signaled.to_string()),
        "the reply names the value the conversion signaled"
    );
    assert_white_left_and_black_right(&read_registered_texture(&gpu, DESTINATION_SURFACE_ID));
}
