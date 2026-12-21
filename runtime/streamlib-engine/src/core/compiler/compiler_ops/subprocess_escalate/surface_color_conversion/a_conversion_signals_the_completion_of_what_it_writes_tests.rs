// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A conversion into a texture whose writes signal a completion timeline
//! signals it in its own submission, as a batch of passes writing the texture
//! does, and its reply names the value; a conversion refused before it is
//! submitted leaves the next one free to run.

use std::sync::Arc;

use super::super::gpu_held_back_by_a_test_fixture::a_write_outside_a_pass_list_held_back_on_the_gpu;
use super::super::handle_escalate_op;
use super::super::handle_lifecycle::EscalateHandleRegistry;
use super::tests::{
    PIXEL_HEIGHT, PIXEL_WIDTH, a_pooled_yuyv_frame, assert_white_left_and_black_right,
    bt709_limited, convert_through_the_escalate_op, fill_texture_with, gpu_or_skip,
    read_registered_texture, rgba_test_pattern, storage_and_copy_usage,
};
use crate::core::compiler::compiler_ops::subprocess_escalate::WhatAHelperPlacedNodeReaches;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateRequestConvertSurfaceInto;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::{
    EscalateRequest, EscalateResponse,
};
use crate::core::context::TextureAccessLeft;
use crate::core::context::gpu_context::one_pass_over_a_surface_test_fixture::OnePassOverASurface;
use crate::core::context::{GpuContext, GpuContextLimitedAccess};
use crate::core::rhi::{Texture, TextureDescriptor, TextureFormat, TextureUsages, VulkanLayout};
use crate::core::test_support::LiveSurfaceShareServiceForATest;
use crate::core::test_support::rig_only_capability_skip::{
    RigOnlyCapability, skip_because_this_machine_lacks_naming_the_refusal,
};
use crate::vulkan::rhi::HostVulkanTimelineSemaphore;

const DESTINATION_SURFACE_ID: &str = "converted-into-a-texture-carrying-a-completion-timeline";

/// Register an RGBA storage texture under `surface_id` whose writes signal a
/// completion timeline of its own.
fn a_destination_carrying_a_completion_timeline(gpu: &GpuContext, surface_id: &str) {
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
        surface_id,
        destination,
        Some(completion_timeline),
    );
}

/// An RGBA texture holding the test pattern, registered with the surface-share
/// service as another process registers one, with the id it is registered
/// under; `None` on a machine whose driver offers no DRM modifier for it.
fn an_rgba_texture_another_process_registered(gpu: &GpuContext) -> Option<(String, Texture)> {
    let source = match gpu.acquire_render_target_dma_buf_image(
        PIXEL_WIDTH,
        PIXEL_HEIGHT,
        TextureFormat::Rgba8Unorm,
    ) {
        Ok(source) => source,
        Err(refusal) if refusal.to_string().contains("no RT-capable DRM modifier") => {
            skip_because_this_machine_lacks_naming_the_refusal(
                RigOnlyCapability::DmaBufModifiers,
                format!("the driver offers no render-target DRM modifier: {refusal}"),
            );
            return None;
        }
        Err(refusal) => panic!("a render-target DMA-BUF image: {refusal}"),
    };
    fill_texture_with(gpu, &source, &rgba_test_pattern());
    let source_id = uuid::Uuid::new_v4().to_string();
    gpu.surface_store()
        .expect("the service's store is installed")
        .host_register_texture(&source_id, &source, None, None, VulkanLayout::GENERAL)
        .expect("the service registers the source texture");
    Some((source_id, source))
}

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
    a_destination_carrying_a_completion_timeline(&gpu, DESTINATION_SURFACE_ID);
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

/// An RGBA texture another process registered, converted into an RGBA texture
/// whose writes signal a completion timeline, held back on the GPU: the
/// conversion records the value it signals on the destination's timeline,
/// which the timeline has not reached while the GPU is held back, and reaches
/// once it is let go; the reply names that value, and the destination holds
/// every texel of the source.
///
/// Fail-without-fix: submit the RGBA conversion as a write of no texture, and
/// the destination records no latest write, so a reader checking it out
/// waits for nothing.
#[test]
fn an_rgba_conversion_signals_the_completion_timeline_of_the_texture_it_writes() {
    let Some(gpu) = gpu_or_skip("an_rgba_conversion_signals_the_completion_timeline") else {
        return;
    };
    let service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let Some((source_id, _source)) = an_rgba_texture_another_process_registered(&gpu) else {
        service.stop();
        return;
    };
    const RGBA_DESTINATION_SURFACE_ID: &str =
        "an-rgba-texture-converted-into-a-texture-carrying-a-completion-timeline";
    a_destination_carrying_a_completion_timeline(&gpu, RGBA_DESTINATION_SURFACE_ID);
    let registry = EscalateHandleRegistry::new();
    let sandbox = GpuContextLimitedAccess::new(gpu.clone());

    let (response, value_signaled) =
        a_write_outside_a_pass_list_held_back_on_the_gpu(&gpu, RGBA_DESTINATION_SURFACE_ID, || {
            handle_escalate_op(
                &sandbox,
                &registry,
                &WhatAHelperPlacedNodeReaches::default(),
                EscalateRequest::ConvertSurfaceInto(EscalateRequestConvertSurfaceInto {
                    request_id: "convert-an-rgba-texture-held-back".into(),
                    source_surface_id: source_id.clone(),
                    destination_surface_id: RGBA_DESTINATION_SURFACE_ID.into(),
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
    assert_eq!(texture_after[0].surface_id, RGBA_DESTINATION_SURFACE_ID);
    assert_eq!(
        texture_after[0].timeline_value,
        Some(value_signaled.to_string()),
        "the reply names the value the conversion signaled"
    );
    assert_eq!(
        read_registered_texture(&gpu, RGBA_DESTINATION_SURFACE_ID),
        rgba_test_pattern(),
        "the conversion copies every texel"
    );
    service.stop();
}

/// An RGBA texture another process registered, converted into a texture a
/// pass list samples before anything waited for the conversion: the list
/// draws every texel of the source. A list sampling the source as this process
/// imports it draws them too, from the layout the import acquired it in.
///
/// Fail-without-fix: leave the destination's registration as it was before
/// the conversion, and the list's barrier names the layout the clear before
/// it left.
#[test]
fn a_pass_list_samples_what_an_rgba_conversion_writes() {
    let Some(gpu) = gpu_or_skip("a_pass_list_samples_what_an_rgba_conversion_writes") else {
        return;
    };
    let service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let Some((source_id, _source)) = an_rgba_texture_another_process_registered(&gpu) else {
        service.stop();
        return;
    };
    const SAMPLED_DESTINATION_SURFACE_ID: &str = "an-rgba-texture-converted-and-sampled";
    let destination = gpu
        .device()
        .create_texture_local(
            &TextureDescriptor::new(PIXEL_WIDTH, PIXEL_HEIGHT, TextureFormat::Rgba8Unorm)
                .with_usage(storage_and_copy_usage() | TextureUsages::COPY_DST),
        )
        .expect("a texture whose memory cannot leave the process");
    gpu.register_texture(SAMPLED_DESTINATION_SURFACE_ID, destination);
    let clear = OnePassOverASurface::clearing(&gpu, SAMPLED_DESTINATION_SURFACE_ID, [0.0; 4]);
    clear.finish(clear.submit());
    let registry = EscalateHandleRegistry::new();
    let sampling = OnePassOverASurface::sampling(&gpu, SAMPLED_DESTINATION_SURFACE_ID);
    sampling
        .run_behind_a_write_nothing_waited_for(0, || {
            convert_through_the_escalate_op(
                &gpu,
                &registry,
                &source_id,
                SAMPLED_DESTINATION_SURFACE_ID,
                bt709_limited(),
            )
        })
        .expect("the conversion runs");
    assert_eq!(sampling.sampled_texels(), rgba_test_pattern());

    let imported = gpu
        .resolve_texture_registration_by_surface_id(&source_id, None, PIXEL_WIDTH, PIXEL_HEIGHT)
        .expect("the source is imported");
    assert_eq!(
        imported.access_left(),
        TextureAccessLeft::visible_to_every_later_command(VulkanLayout::GENERAL)
    );
    let sampling =
        OnePassOverASurface::sampling_the_texture_registered_as(&gpu, &source_id, imported);
    sampling.finish(sampling.submit());
    assert_eq!(sampling.sampled_texels(), rgba_test_pattern());
    service.stop();
}

/// A conversion refused after the session's recorder began, while noting what
/// it writes, abandons its recording: the next conversion through the same
/// session begins, runs and converts.
///
/// Fail-without-fix: abandon the recording only when recording or submitting
/// it is refused, and the refused noting leaves the recorder recording, so
/// the next conversion is refused at its begin.
#[test]
fn a_conversion_refused_while_noting_what_it_writes_leaves_the_next_one_free_to_run() {
    let Some(gpu) = gpu_or_skip("a_conversion_refused_while_noting_what_it_writes") else {
        return;
    };
    let (source_id, _pooled) = a_pooled_yuyv_frame(&gpu);
    const REFUSED_DESTINATION_SURFACE_ID: &str = "converted-into-after-a-refused-noting";
    a_destination_carrying_a_completion_timeline(&gpu, REFUSED_DESTINATION_SURFACE_ID);
    let registry = EscalateHandleRegistry::new();

    gpu.refuse_noting_the_next_write_outside_a_pass_list();
    let refusal = convert_through_the_escalate_op(
        &gpu,
        &registry,
        &source_id,
        REFUSED_DESTINATION_SURFACE_ID,
        bt709_limited(),
    )
    .expect_err("the conversion whose noting is refused is refused");
    assert!(
        refusal.contains("refused noting"),
        "the refusal names the noting: {refusal}"
    );

    convert_through_the_escalate_op(
        &gpu,
        &registry,
        &source_id,
        REFUSED_DESTINATION_SURFACE_ID,
        bt709_limited(),
    )
    .unwrap_or_else(|refusal| panic!("the conversion after the refused one is refused: {refusal}"));
    assert_white_left_and_black_right(&read_registered_texture(
        &gpu,
        REFUSED_DESTINATION_SURFACE_ID,
    ));
}
