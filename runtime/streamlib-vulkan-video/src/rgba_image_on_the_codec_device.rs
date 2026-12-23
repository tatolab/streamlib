// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! An RGBA picture on the device that encodes it.

use std::sync::Arc;

use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;
use vulkanalia_vma::{self as vma, Alloc as _};

use crate::rgb_to_nv12::SINGLE_MIP_SINGLE_LAYER_COLOR_SUBRESOURCE_RANGE;
use crate::{VideoError, VideoResult, VulkanVideoCodecDevice};

/// A device-local `R8G8B8A8_UNORM` image a transfer fills and
/// [`SimpleEncoder::submit_image`](crate::SimpleEncoder::submit_image)
/// samples, with its allocation and its view, all freed on drop.
pub(crate) struct RgbaImageOnTheCodecDevice {
    codec_device: Arc<dyn VulkanVideoCodecDevice>,
    width: u32,
    height: u32,
    image: vk::Image,
    allocation: vma::Allocation,
    view: vk::ImageView,
}

// SAFETY: the handles are only read through `&self` and destroyed on drop.
unsafe impl Send for RgbaImageOnTheCodecDevice {}
unsafe impl Sync for RgbaImageOnTheCodecDevice {}

impl RgbaImageOnTheCodecDevice {
    /// Allocate the image, in `UNDEFINED`, under the device's resource lock.
    pub(crate) fn new(
        codec_device: &Arc<dyn VulkanVideoCodecDevice>,
        width: u32,
        height: u32,
    ) -> VideoResult<Self> {
        if width == 0 || height == 0 {
            return Err(VideoError::Configuration(format!(
                "an RGBA image on the codec device cannot be {width}x{height}"
            )));
        }
        let image_info = vk::ImageCreateInfo::builder()
            .image_type(vk::ImageType::_2D)
            .format(vk::Format::R8G8B8A8_UNORM)
            .extent(vk::Extent3D {
                width,
                height,
                depth: 1,
            })
            .mip_levels(1)
            .array_layers(1)
            .samples(vk::SampleCountFlags::_1)
            .tiling(vk::ImageTiling::OPTIMAL)
            .usage(vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::SAMPLED)
            .sharing_mode(vk::SharingMode::EXCLUSIVE)
            .initial_layout(vk::ImageLayout::UNDEFINED);
        let alloc_options = vma::AllocationOptions {
            required_flags: vk::MemoryPropertyFlags::DEVICE_LOCAL,
            ..Default::default()
        };
        let (image, allocation) = {
            let _device_lock = codec_device.lock_device();
            // SAFETY: the allocator is the live device's, whose resource lock
            // is held; the image is destroyed only as this value drops.
            unsafe {
                codec_device
                    .allocator()
                    .create_image(image_info, &alloc_options)
            }
            .map_err(|e| {
                VideoError::Rhi(format!(
                    "RGBA image on the codec device: vmaCreateImage failed: {e}"
                ))
            })?
        };
        let mut rgba_image = Self {
            codec_device: Arc::clone(codec_device),
            width,
            height,
            image,
            allocation,
            view: vk::ImageView::null(),
        };
        // SAFETY: the image was just made on this device, of the format and
        // the one layer and level the view names.
        rgba_image.view = unsafe {
            codec_device.device().create_image_view(
                &vk::ImageViewCreateInfo::builder()
                    .image(image)
                    .view_type(vk::ImageViewType::_2D)
                    .format(vk::Format::R8G8B8A8_UNORM)
                    .subresource_range(SINGLE_MIP_SINGLE_LAYER_COLOR_SUBRESOURCE_RANGE),
                None,
            )
        }?;
        Ok(rgba_image)
    }

    /// Width in pixels.
    pub(crate) fn width(&self) -> u32 {
        self.width
    }

    /// Height in pixels.
    pub(crate) fn height(&self) -> u32 {
        self.height
    }

    /// The `VkImage`, valid until this value drops.
    pub(crate) fn image(&self) -> vk::Image {
        self.image
    }

    /// The view of the whole image, valid until this value drops.
    pub(crate) fn view(&self) -> vk::ImageView {
        self.view
    }

    /// The device the image was made on.
    pub(crate) fn codec_device(&self) -> &Arc<dyn VulkanVideoCodecDevice> {
        &self.codec_device
    }
}

impl Drop for RgbaImageOnTheCodecDevice {
    fn drop(&mut self) {
        // SAFETY: both were made on this device and are named by nothing
        // else, and no GPU work uses them any more: whatever submits work over
        // the image holds an `Arc` of this value until that work is done, or
        // leaks one.
        unsafe {
            if self.view != vk::ImageView::null() {
                self.codec_device
                    .device()
                    .destroy_image_view(self.view, None);
            }
            self.codec_device
                .allocator()
                .destroy_image(self.image, self.allocation);
        }
    }
}
