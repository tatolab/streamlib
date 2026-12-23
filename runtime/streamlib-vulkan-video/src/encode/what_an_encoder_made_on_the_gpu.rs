// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! An encoder's teardown: everything it made on the GPU, destroyed at once
//! when the GPU finishes within the teardown's bound and handed to the
//! process's reaper when it does not.

use std::sync::Arc;

use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;
use vulkanalia_vma as vma;

use crate::rgb_to_nv12::RgbToNv12Converter;
use crate::stalled_teardown_reaper::{
    TeardownTheGpuOutlasted, hand_a_teardown_the_gpu_outlasted_to_the_reaper,
};
use crate::{
    VideoResult, VulkanQueryPool, VulkanVideoDpbImage, VulkanVideoEncodeContext,
    VulkanVideoSession, VulkanVideoSessionParameters,
};

use super::SimpleEncoder;
use super::config::DpbSlot;
use super::encodes_in_flight::{
    EncodesInFlight, every_value_is_reached, every_value_the_gpu_signals_last,
};

/// Everything an encoder made that the GPU may use, the source of each frame
/// on the GPU included: the ring keeps it.
struct WhatAnEncoderMadeOnTheGpu {
    video_session: Option<Arc<VulkanVideoSession>>,
    session_params: Option<Arc<VulkanVideoSessionParameters>>,
    dpb_texture: Option<VulkanVideoDpbImage>,
    dpb_separate_textures: Vec<VulkanVideoDpbImage>,
    dpb_slots: Vec<DpbSlot>,
    command_pool: vk::CommandPool,
    query_pool: Option<VulkanQueryPool>,
    encodes_in_flight: Option<EncodesInFlight>,
    source_image: vk::Image,
    source_view: vk::ImageView,
    source_allocation: vma::Allocation,
    staging_buffer: vk::Buffer,
    staging_allocation: vma::Allocation,
    transfer_pool: vk::CommandPool,
    transfer_fence: vk::Fence,
    rgb_to_nv12: Option<RgbToNv12Converter>,
    configured: bool,
    /// Keeps the device, and the conversion the picture views were made
    /// with, past everything above.
    ctx: Arc<VulkanVideoEncodeContext>,
}

// SAFETY: neither a Vulkan nor a VMA handle belongs to the thread that made
// it, and one thread at a time holds these.
unsafe impl Send for WhatAnEncoderMadeOnTheGpu {}

impl WhatAnEncoderMadeOnTheGpu {
    /// Take everything out of `encoder`, which is dropping.
    fn taken_from(encoder: &mut SimpleEncoder) -> Self {
        // The raw handles below name what the encoder's own `Arc`s and
        // images hold, so none is used after this.
        encoder.session_params = vk::VideoSessionParametersKHR::null();
        encoder.video_session = vk::VideoSessionKHR::null();
        encoder.staging_mapped_ptr = std::ptr::null_mut();
        Self {
            video_session: encoder.video_session_arc.take(),
            session_params: encoder.session_params_arc.take(),
            dpb_texture: encoder.dpb_texture.take(),
            dpb_separate_textures: std::mem::take(&mut encoder.dpb_separate_textures),
            dpb_slots: std::mem::take(&mut encoder.dpb_slots),
            command_pool: std::mem::take(&mut encoder.command_pool),
            query_pool: encoder.query_pool.take(),
            encodes_in_flight: encoder.encodes_in_flight.take(),
            source_image: std::mem::take(&mut encoder.source_image),
            source_view: std::mem::take(&mut encoder.source_view),
            source_allocation: encoder.source_allocation,
            staging_buffer: std::mem::take(&mut encoder.staging_buffer),
            staging_allocation: encoder.staging_allocation,
            transfer_pool: std::mem::take(&mut encoder.transfer_pool),
            transfer_fence: std::mem::take(&mut encoder.transfer_fence),
            rgb_to_nv12: encoder.rgb_to_nv12.take(),
            configured: encoder.configured,
            ctx: Arc::clone(&encoder.ctx),
        }
    }

    /// Destroy everything, each before what it was made from.
    ///
    /// # Safety
    /// The GPU is done with every encode and conversion the encoder submitted.
    unsafe fn destroy(mut self) {
        let ctx = Arc::clone(&self.ctx);
        let device = ctx.device();
        let allocator = ctx.allocator();
        unsafe {
            drop(self.rgb_to_nv12.take());

            if self.transfer_fence != vk::Fence::null() {
                device.destroy_fence(self.transfer_fence, None);
            }
            if self.transfer_pool != vk::CommandPool::null() {
                device.destroy_command_pool(self.transfer_pool, None);
            }
            if self.staging_buffer != vk::Buffer::null() {
                allocator.destroy_buffer(self.staging_buffer, self.staging_allocation);
            }
            if self.source_view != vk::ImageView::null() {
                device.destroy_image_view(self.source_view, None);
            }
            if self.source_image != vk::Image::null() {
                allocator.destroy_image(self.source_image, self.source_allocation);
            }

            if self.configured {
                if let Some(encodes_in_flight) = self.encodes_in_flight.take() {
                    encodes_in_flight.destroy(device);
                }
                self.query_pool = None;
                if self.command_pool != vk::CommandPool::null() {
                    device.destroy_command_pool(self.command_pool, None);
                }
                // The views before the images they were made over.
                for slot in &self.dpb_slots {
                    if slot.view != vk::ImageView::null() {
                        device.destroy_image_view(slot.view, None);
                    }
                }
                self.dpb_texture = None;
                self.dpb_separate_textures.clear();
                // The parameters before the session they were made under.
                self.session_params = None;
                self.video_session = None;
            }
        }
    }
}

impl TeardownTheGpuOutlasted for WhatAnEncoderMadeOnTheGpu {
    fn the_gpu_is_done(&self) -> VideoResult<bool> {
        every_value_is_reached(
            self.ctx.device(),
            &every_value_the_gpu_signals_last(
                self.encodes_in_flight.as_ref(),
                self.rgb_to_nv12.as_ref(),
            ),
        )
    }

    fn let_go_of_everything(self: Box<Self>) {
        // SAFETY: called only once `the_gpu_is_done` said so.
        unsafe { self.destroy() };
    }
}

impl Drop for SimpleEncoder {
    fn drop(&mut self) {
        // Only a configured encoder has submitted work; one whose configure
        // was refused, such as at the driver's video session limit, has
        // nothing in flight and must not stall every other session on the
        // shared device.
        let the_gpu_is_done = !self.configured || self.the_gpu_is_done_with_every_submission();
        let made_on_the_gpu = WhatAnEncoderMadeOnTheGpu::taken_from(self);
        if the_gpu_is_done {
            // SAFETY: the GPU was just read to be done with every submission.
            unsafe { made_on_the_gpu.destroy() };
        } else {
            hand_a_teardown_the_gpu_outlasted_to_the_reaper(
                "a video encoder".to_string(),
                Box::new(made_on_the_gpu),
            );
        }
    }
}
