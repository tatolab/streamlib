// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! One slot of the RGB→NV12 converter's ring: the two NV12 images a
//! conversion writes — a STORAGE compute-output image and the
//! VIDEO_ENCODE_SRC_KHR image the encode reads — their views, and the
//! command buffer and descriptor set the conversion records with. A slot is
//! written again only once the encode that read it has completed, so a
//! conversion never waits on the CPU for the one before it.

use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;
use vulkanalia_vma::{self as vma, Alloc};

use crate::rgb_to_nv12::SINGLE_MIP_SINGLE_LAYER_COLOR_SUBRESOURCE_RANGE;
use crate::{VideoError, VulkanVideoEncodeContext};

/// The images and recording state of one conversion slot.
pub(crate) struct Nv12ConversionSlot {
    // Compute-output NV12 image — STORAGE + TRANSFER_SRC, no video profile.
    pub(crate) compute_nv12_image: vk::Image,
    compute_nv12_allocation: Option<vma::Allocation>,
    pub(crate) luma_view: vk::ImageView,
    pub(crate) chroma_view: vk::ImageView,

    // Encode-src NV12 image — VIDEO_ENCODE_SRC_KHR + TRANSFER_DST + SAMPLED,
    // with the encode video profile list chained at create time.
    pub(crate) encode_nv12_image: vk::Image,
    encode_nv12_allocation: Option<vma::Allocation>,
    pub(crate) encode_nv12_color_view: vk::ImageView,

    pub(crate) command_buffer: vk::CommandBuffer,
    pub(crate) descriptor_set: vk::DescriptorSet,
}

/// What every slot's images are created with.
pub(crate) struct Nv12ConversionSlotShape<'a> {
    pub(crate) width: u32,
    pub(crate) height: u32,
    /// The compute and encode queue families, which the encode-src image is
    /// shared between when they differ.
    pub(crate) queue_families: [u32; 2],
    /// The encode session's profile list, chained onto the encode-src image.
    pub(crate) encode_profile_list: &'a vk::VideoProfileListInfoKHR,
}

impl Nv12ConversionSlot {
    /// Create one slot's images and views; the slot records into
    /// `command_buffer` and binds `descriptor_set`.
    ///
    /// # Safety
    /// `command_buffer` and `descriptor_set` are the slot's own, on `ctx`'s
    /// device.
    pub(crate) unsafe fn new(
        ctx: &VulkanVideoEncodeContext,
        shape: &Nv12ConversionSlotShape<'_>,
        command_buffer: vk::CommandBuffer,
        descriptor_set: vk::DescriptorSet,
    ) -> Result<Self, VideoError> {
        let device = ctx.device();
        let allocator = ctx.allocator();
        let mut slot = Self {
            compute_nv12_image: vk::Image::null(),
            compute_nv12_allocation: None,
            luma_view: vk::ImageView::null(),
            chroma_view: vk::ImageView::null(),
            encode_nv12_image: vk::Image::null(),
            encode_nv12_allocation: None,
            encode_nv12_color_view: vk::ImageView::null(),
            command_buffer,
            descriptor_set,
        };
        let created = unsafe { slot.create_the_images_and_views(ctx, shape) };
        if let Err(refusal) = created {
            unsafe { slot.destroy(device, allocator) };
            return Err(refusal);
        }
        Ok(slot)
    }

    unsafe fn create_the_images_and_views(
        &mut self,
        ctx: &VulkanVideoEncodeContext,
        shape: &Nv12ConversionSlotShape<'_>,
    ) -> Result<(), VideoError> {
        let device = ctx.device();
        let allocator = ctx.allocator();
        let extent = vk::Extent3D {
            width: shape.width,
            height: shape.height,
            depth: 1,
        };
        let alloc_options = vma::AllocationOptions {
            required_flags: vk::MemoryPropertyFlags::DEVICE_LOCAL,
            ..Default::default()
        };

        // No video profile chained on the compute-output image — STORAGE on a
        // VIDEO_ENCODE_SRC image is not reported as a supported video format
        // by NVIDIA encode profiles (VUID-VkImageCreateInfo-pNext-06811).
        // Compute writes go here, then a per-plane vkCmdCopyImage moves the
        // result to the encode-src image.
        let compute_nv12_image_info = vk::ImageCreateInfo::builder()
            .image_type(vk::ImageType::_2D)
            .format(vk::Format::G8_B8R8_2PLANE_420_UNORM)
            .extent(extent)
            .mip_levels(1)
            .array_layers(1)
            .samples(vk::SampleCountFlags::_1)
            .tiling(vk::ImageTiling::OPTIMAL)
            .flags(vk::ImageCreateFlags::MUTABLE_FORMAT | vk::ImageCreateFlags::EXTENDED_USAGE)
            .usage(vk::ImageUsageFlags::STORAGE | vk::ImageUsageFlags::TRANSFER_SRC)
            .sharing_mode(vk::SharingMode::EXCLUSIVE)
            .initial_layout(vk::ImageLayout::UNDEFINED);
        let (compute_nv12_image, compute_nv12_allocation) =
            unsafe { allocator.create_image(compute_nv12_image_info, &alloc_options) }?;
        self.compute_nv12_image = compute_nv12_image;
        self.compute_nv12_allocation = Some(compute_nv12_allocation);

        // The profile list MUST match the video session profile exactly,
        // including the encode_usage pNext chain; without it the validation
        // layer reports VUID-vkCmdEncodeVideoKHR-pEncodeInfo-08206.
        let concurrent = shape.queue_families[0] != shape.queue_families[1];
        let mut encode_nv12_image_info = vk::ImageCreateInfo::builder()
            .image_type(vk::ImageType::_2D)
            .format(vk::Format::G8_B8R8_2PLANE_420_UNORM)
            .extent(extent)
            .mip_levels(1)
            .array_layers(1)
            .samples(vk::SampleCountFlags::_1)
            .tiling(vk::ImageTiling::OPTIMAL)
            .usage(
                vk::ImageUsageFlags::VIDEO_ENCODE_SRC_KHR
                    | vk::ImageUsageFlags::TRANSFER_DST
                    | vk::ImageUsageFlags::SAMPLED,
            )
            .initial_layout(vk::ImageLayout::UNDEFINED);
        if concurrent {
            encode_nv12_image_info = encode_nv12_image_info
                .sharing_mode(vk::SharingMode::CONCURRENT)
                .queue_family_indices(&shape.queue_families);
        } else {
            encode_nv12_image_info =
                encode_nv12_image_info.sharing_mode(vk::SharingMode::EXCLUSIVE);
        }
        encode_nv12_image_info.next = shape.encode_profile_list
            as *const vk::VideoProfileListInfoKHR
            as *const std::ffi::c_void;
        let (encode_nv12_image, encode_nv12_allocation) =
            unsafe { allocator.create_image(encode_nv12_image_info, &alloc_options) }?;
        self.encode_nv12_image = encode_nv12_image;
        self.encode_nv12_allocation = Some(encode_nv12_allocation);

        // COLOR view of the encode-src image for vkCmdEncodeVideoKHR.
        let mut color_view_ycbcr_info =
            vk::SamplerYcbcrConversionInfo::builder().conversion(ctx.nv12_ycbcr_conversion());
        self.encode_nv12_color_view = unsafe {
            device.create_image_view(
                &vk::ImageViewCreateInfo::builder()
                    .image(encode_nv12_image)
                    .view_type(vk::ImageViewType::_2D)
                    .format(vk::Format::G8_B8R8_2PLANE_420_UNORM)
                    .subresource_range(SINGLE_MIP_SINGLE_LAYER_COLOR_SUBRESOURCE_RANGE)
                    .push_next(&mut color_view_ycbcr_info),
                None,
            )
        }?;

        // Per-plane STORAGE views of the compute-output image for the shader.
        self.luma_view = unsafe {
            plane_storage_view(
                device,
                compute_nv12_image,
                vk::Format::R8_UNORM,
                vk::ImageAspectFlags::PLANE_0,
            )
        }?;
        self.chroma_view = unsafe {
            plane_storage_view(
                device,
                compute_nv12_image,
                vk::Format::R8G8_UNORM,
                vk::ImageAspectFlags::PLANE_1,
            )
        }?;
        Ok(())
    }

    /// Destroy the slot's views and images; its command buffer and
    /// descriptor set go with their pools.
    ///
    /// # Safety
    /// Nothing on the GPU uses the slot any more.
    pub(crate) unsafe fn destroy(
        &mut self,
        device: &vulkanalia::Device,
        allocator: &vma::Allocator,
    ) {
        unsafe {
            for view in [
                self.chroma_view,
                self.luma_view,
                self.encode_nv12_color_view,
            ] {
                if view != vk::ImageView::null() {
                    device.destroy_image_view(view, None);
                }
            }
            if let Some(allocation) = self.encode_nv12_allocation.take() {
                allocator.destroy_image(self.encode_nv12_image, allocation);
            }
            if let Some(allocation) = self.compute_nv12_allocation.take() {
                allocator.destroy_image(self.compute_nv12_image, allocation);
            }
        }
        self.chroma_view = vk::ImageView::null();
        self.luma_view = vk::ImageView::null();
        self.encode_nv12_color_view = vk::ImageView::null();
        self.encode_nv12_image = vk::Image::null();
        self.compute_nv12_image = vk::Image::null();
    }
}

/// One plane of a single-mip, single-layer image.
fn plane_subresource_range(plane: vk::ImageAspectFlags) -> vk::ImageSubresourceRange {
    vk::ImageSubresourceRange {
        aspect_mask: plane,
        ..SINGLE_MIP_SINGLE_LAYER_COLOR_SUBRESOURCE_RANGE
    }
}

unsafe fn plane_storage_view(
    device: &vulkanalia::Device,
    image: vk::Image,
    format: vk::Format,
    plane: vk::ImageAspectFlags,
) -> Result<vk::ImageView, VideoError> {
    let mut storage_usage =
        vk::ImageViewUsageCreateInfo::builder().usage(vk::ImageUsageFlags::STORAGE);
    let view = unsafe {
        device.create_image_view(
            &vk::ImageViewCreateInfo::builder()
                .image(image)
                .view_type(vk::ImageViewType::_2D)
                .format(format)
                .subresource_range(plane_subresource_range(plane))
                .push_next(&mut storage_usage),
            None,
        )
    }?;
    Ok(view)
}
