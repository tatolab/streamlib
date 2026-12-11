// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a hardware-gated RHI test reads an imported image back with on a
//! consumer device: one-shot submissions, whole-image barriers, and a
//! readback buffer the host exports and the consumer imports.

#![cfg(all(test, target_os = "linux"))]

use std::os::fd::{FromRawFd as _, OwnedFd};
use std::sync::Arc;

use streamlib_consumer_rhi::{
    ConsumerVulkanBuffer, ConsumerVulkanDevice, ConsumerVulkanTexture, VulkanLayout,
};
use vulkanalia::prelude::v1_4::*;

use crate::vulkan::rhi::{HostVulkanBuffer, HostVulkanDevice};

/// Record `record` into a one-shot command buffer on `queue`, submit it and
/// wait for its fence.
pub(crate) fn submit_one_shot_commands_and_wait(
    device: &vulkanalia::Device,
    queue: vk::Queue,
    queue_family_index: u32,
    record: impl FnOnce(vk::CommandBuffer),
) {
    // SAFETY: every handle is created and destroyed here, on `device`, and
    // the fence wait retires the submission before the pool is destroyed.
    unsafe {
        let command_pool = device
            .create_command_pool(
                &vk::CommandPoolCreateInfo::builder()
                    .queue_family_index(queue_family_index)
                    .flags(vk::CommandPoolCreateFlags::TRANSIENT),
                None,
            )
            .expect("a command pool");
        let command_buffer = device
            .allocate_command_buffers(
                &vk::CommandBufferAllocateInfo::builder()
                    .command_pool(command_pool)
                    .level(vk::CommandBufferLevel::PRIMARY)
                    .command_buffer_count(1),
            )
            .expect("a command buffer")[0];
        device
            .begin_command_buffer(
                command_buffer,
                &vk::CommandBufferBeginInfo::builder()
                    .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )
            .expect("the command buffer begins");
        record(command_buffer);
        device
            .end_command_buffer(command_buffer)
            .expect("the command buffer ends");
        let fence = device
            .create_fence(&vk::FenceCreateInfo::default(), None)
            .expect("a fence");
        let command_buffers = [command_buffer];
        let submit_info = vk::SubmitInfo::builder().command_buffers(&command_buffers);
        device
            .queue_submit(queue, &[submit_info], fence)
            .expect("the commands submit");
        device
            .wait_for_fences(&[fence], true, u64::MAX)
            .expect("the commands complete");
        device.destroy_fence(fence, None);
        device.destroy_command_pool(command_pool, None);
    }
}

/// A barrier of the whole color image from `old_layout` to `new_layout`.
pub(crate) fn whole_color_image_barrier(
    image: vk::Image,
    old_layout: vk::ImageLayout,
    new_layout: vk::ImageLayout,
) -> vk::ImageMemoryBarrier {
    vk::ImageMemoryBarrier::builder()
        .src_access_mask(vk::AccessFlags::MEMORY_WRITE)
        .dst_access_mask(vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE)
        .old_layout(old_layout)
        .new_layout(new_layout)
        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .image(image)
        .subresource_range(
            vk::ImageSubresourceRange::builder()
                .aspect_mask(vk::ImageAspectFlags::COLOR)
                .level_count(1)
                .layer_count(1)
                .build(),
        )
        .build()
}

/// A host-visible buffer the host exports and a consumer device imports, so
/// what the consumer copies into it reads straight back on the host.
pub(crate) struct ReadbackSharedWithConsumer {
    on_the_host: HostVulkanBuffer,
    on_the_consumer: ConsumerVulkanBuffer,
    byte_size: u64,
}

impl ReadbackSharedWithConsumer {
    /// `byte_size` bytes exported by `host_device` and imported onto
    /// `consumer_device`.
    pub(crate) fn new(
        host_device: &Arc<HostVulkanDevice>,
        consumer_device: &Arc<ConsumerVulkanDevice>,
        byte_size: u64,
    ) -> Self {
        let on_the_host = HostVulkanBuffer::new_opaque_fd_export(host_device, byte_size)
            .expect("a host-visible readback buffer the host exports");
        let readback_fd = on_the_host
            .export_opaque_fd_memory()
            .expect("the readback buffer's fd");
        let on_the_consumer = ConsumerVulkanBuffer::from_opaque_fd_at_stated_memory_type_index(
            consumer_device,
            // SAFETY: a fresh fd the export just returned; nothing else holds it.
            unsafe { OwnedFd::from_raw_fd(readback_fd) },
            byte_size as vk::DeviceSize,
            on_the_host
                .vma_allocation_memory_type_index()
                .expect("the readback buffer states its memory type index"),
        )
        .expect("the readback buffer imports onto the consumer");
        Self {
            on_the_host,
            on_the_consumer,
            byte_size,
        }
    }

    /// The RGBA8 pixels of `imported`, `width` by `height`, copied on
    /// `consumer_device`'s own queue; the image is acquired in, and left in,
    /// `resting_layout`.
    pub(crate) fn read_back_on_the_consumer(
        &self,
        consumer_device: &ConsumerVulkanDevice,
        imported: &ConsumerVulkanTexture,
        resting_layout: VulkanLayout,
        width: u32,
        height: u32,
    ) -> &[u8] {
        imported
            .acquire_from_foreign_layout(resting_layout)
            .expect("the consumer acquires the image");
        let resting_layout = resting_layout.as_vk();
        let consumer = consumer_device.device();
        let image = imported.image();
        submit_one_shot_commands_and_wait(
            consumer,
            consumer_device.queue(),
            consumer_device.queue_family_index(),
            |command_buffer| unsafe {
                consumer.cmd_pipeline_barrier(
                    command_buffer,
                    vk::PipelineStageFlags::ALL_COMMANDS,
                    vk::PipelineStageFlags::TRANSFER,
                    vk::DependencyFlags::empty(),
                    &[] as &[vk::MemoryBarrier],
                    &[] as &[vk::BufferMemoryBarrier],
                    &[whole_color_image_barrier(
                        image,
                        resting_layout,
                        vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                    )],
                );
                consumer.cmd_copy_image_to_buffer(
                    command_buffer,
                    image,
                    vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                    self.on_the_consumer.buffer(),
                    &[vk::BufferImageCopy::builder()
                        .image_subresource(
                            vk::ImageSubresourceLayers::builder()
                                .aspect_mask(vk::ImageAspectFlags::COLOR)
                                .layer_count(1)
                                .build(),
                        )
                        .image_extent(vk::Extent3D {
                            width,
                            height,
                            depth: 1,
                        })
                        .build()],
                );
                consumer.cmd_pipeline_barrier(
                    command_buffer,
                    vk::PipelineStageFlags::TRANSFER,
                    vk::PipelineStageFlags::ALL_COMMANDS,
                    vk::DependencyFlags::empty(),
                    &[] as &[vk::MemoryBarrier],
                    &[] as &[vk::BufferMemoryBarrier],
                    &[whole_color_image_barrier(
                        image,
                        vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                        resting_layout,
                    )],
                );
            },
        );
        let pixels_byte_size = u64::from(width) * u64::from(height) * 4;
        assert!(
            pixels_byte_size <= self.byte_size,
            "{width}x{height} RGBA8 needs {pixels_byte_size} bytes; the readback holds {}",
            self.byte_size
        );
        // SAFETY: the copy above completed, and the host's buffer is a
        // host-visible coherent export of the memory the consumer copied into.
        unsafe {
            std::slice::from_raw_parts(self.on_the_host.mapped_ptr(), pixels_byte_size as usize)
        }
    }
}
