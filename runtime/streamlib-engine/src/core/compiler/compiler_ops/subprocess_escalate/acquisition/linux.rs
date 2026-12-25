// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Render-target DMA-BUF images.

use std::sync::Arc;

use uuid::Uuid;

use super::super::handle_lifecycle::{EscalateHandleRegistry, RegisteredHandle};
use super::linux_and_windows::timeline_edge_pair_where_the_device_exports_one;
use super::parse_texture_format;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::EscalateResponse;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateRequestAcquireImage;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::{
    EscalateResponseErr, EscalateResponseOk,
};
use crate::core::context::{GpuContextLimitedAccess, OneOffAcquisitionShape};
use crate::host_rhi::HostSurfaceStoreExt;

/// Acquire a render-target DMA-BUF image on behalf of a helper process,
/// holding it and its timeline pair in `registry` until the helper releases
/// it; counted against the node's one-off acquisitions of its shape.
pub(in super::super) fn handle_acquire_image(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    rid: String,
    request: EscalateRequestAcquireImage,
) -> EscalateResponse {
    let EscalateRequestAcquireImage {
        request_id: _,
        width,
        height,
        format,
    } = request;
    let parsed_format = match parse_texture_format(&format) {
        Ok(f) => f,
        Err(e) => {
            return EscalateResponse::Err(EscalateResponseErr {
                request_id: rid,
                message: e,
            });
        }
    };
    // Render-target images carry their own usage signature —
    // they can be sampled, copied, AND used as render attachments.
    // The wire op deliberately does not take a usage list (that's
    // an acquire_texture concern); here the host knows the exact
    // set because the consumer is always a render-target adapter.
    let acquired = registry.acquire_a_one_off_for_the_helper_counted_under_its_shape(
        sandbox,
        OneOffAcquisitionShape::RenderTargetImage {
            width,
            height,
            format: parsed_format,
        },
        |full| {
            let texture = full.host_inner().acquire_render_target_dma_buf_image(
                width,
                height,
                parsed_format,
            )?;
            let (handle_id, produce_done, consume_done) = assign_image_handle_id(full, &texture)?;
            // The timeline pair, where the device exports one, is held with
            // the image so the FDs handed to surface-share stay valid for the
            // registration's lifetime.
            Ok((
                handle_id,
                RegisteredHandle::Image {
                    texture,
                    produce_done,
                    consume_done,
                },
            ))
        },
    );
    match acquired {
        Ok(handle_id) => EscalateResponse::Ok(EscalateResponseOk {
            request_id: rid,
            handle_id,
            width: Some(width),
            height: Some(height),
            format: Some(parsed_format.wire_name().to_string()),
            usage: Some(vec![
                "render_attachment".to_string(),
                "texture_binding".to_string(),
                "copy_src".to_string(),
            ]),
            ..Default::default()
        }),
        Err(e) => EscalateResponse::Err(EscalateResponseErr {
            request_id: rid,
            message: format!("acquire_image failed: {e}"),
        }),
    }
}

/// Resolve the `handle_id` for a render-target DMA-BUF image.
///
/// Registers the image's DMA-BUF (with the chosen DRM modifier and
/// per-plane row pitches) with the surface-share service under a fresh UUID
/// so the subprocess can `check_out` it; the surface-share registration
/// carries the modifier and strides the consumer-side EGL import requires.
///
/// Also allocates a single-writer-per-edge timeline pair, where the device
/// exports a timeline semaphore, and registers it with surface-share.
/// Returns the timelines so the caller can stash them in the
/// [`EscalateHandleRegistry`].
pub(super) fn assign_image_handle_id(
    full: &crate::core::context::GpuContextFullAccess,
    texture: &crate::core::rhi::Texture,
) -> crate::core::error::Result<(
    String,
    Option<Arc<crate::vulkan::rhi::HostVulkanTimelineSemaphore>>,
    Option<Arc<crate::vulkan::rhi::HostVulkanTimelineSemaphore>>,
)> {
    let handle_id = Uuid::new_v4().to_string();
    let host_device = full.host_vulkan_device_arc()?;
    let (produce_done, consume_done) =
        timeline_edge_pair_where_the_device_exports_one(&host_device, "assign_image_handle_id")?
            .unzip();
    if let Some(store) = full.surface_store() {
        // Render-target images are freshly allocated and unwritten at
        // registration time — declare UNDEFINED and let the first
        // producer publish their post-release layout via
        // `update_image_layout` once they've issued their QFOT
        // release barrier (#633).
        store.register_texture(
            &handle_id,
            texture,
            produce_done.as_deref(),
            consume_done.as_deref(),
            streamlib_consumer_rhi::VulkanLayout::UNDEFINED,
        )?;
    }
    Ok((handle_id, produce_done, consume_done))
}
