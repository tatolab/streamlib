// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A batch of draws returns with its pictures drawn: a reader on another
//! device, as another process reads a surface it imported, sees the frame the
//! batch drew the moment the batch returns, even while the GPU is held back
//! from running it.

use std::os::fd::{FromRawFd as _, OwnedFd};
use std::sync::Arc;
use std::time::{Duration, Instant};

use streamlib_consumer_rhi::{ConsumerVulkanBuffer, ConsumerVulkanDevice, ConsumerVulkanTexture};
use vulkanalia::prelude::v1_4::*;

use super::*;
use crate::core::rhi::TextureDescriptor;
use crate::host_rhi::HostTextureExt as _;
use crate::vulkan::rhi::{
    HostVulkanBuffer, HostVulkanDevice, HostVulkanTimelineSemaphore, VulkanTextureLike as _,
    submit_one_shot_commands_and_wait, whole_color_image_barrier,
};

const SIDE: u32 = 64;
const READBACK_BYTE_SIZE: u64 = SIDE as u64 * SIDE as u64 * 4;
/// How long the test holds the GPU back while the batch it held back stays
/// blocked, before letting it run.
const HELD_BACK_FOR: Duration = Duration::from_millis(400);

/// The frame number each frame draws over the whole picture, in red, as unorm8.
fn frame_number_fragment_slang(frame_number: u8) -> String {
    format!(
        "float4 main(float4 position : SV_Position) : SV_Target {{\n    \
         return float4({}.0 / 255.0, 0.0, 0.0, 1.0);\n}}\n",
        frame_number
    )
}

/// What the consumer device reads of a picture the host exported to it.
struct PictureReadOnAnotherDevice {
    consumer_device: Arc<ConsumerVulkanDevice>,
    imported: ConsumerVulkanTexture,
    readback_on_the_consumer: ConsumerVulkanBuffer,
    readback_exported_by_the_host: HostVulkanBuffer,
}

impl PictureReadOnAnotherDevice {
    /// The red channel of every pixel, read on the consumer's own queue with
    /// no wait on anything the host submitted.
    fn red_of_every_pixel(&self) -> Vec<u8> {
        self.imported
            .acquire_from_foreign_layout(
                streamlib_consumer_rhi::VulkanLayout::COLOR_ATTACHMENT_OPTIMAL,
            )
            .expect("the consumer acquires the picture");
        let consumer = self.consumer_device.device();
        let image = self.imported.image();
        submit_one_shot_commands_and_wait(
            consumer,
            self.consumer_device.queue(),
            self.consumer_device.queue_family_index(),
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
                        vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
                        vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                    )],
                );
                consumer.cmd_copy_image_to_buffer(
                    command_buffer,
                    image,
                    vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                    self.readback_on_the_consumer.buffer(),
                    &[vk::BufferImageCopy::builder()
                        .image_subresource(
                            vk::ImageSubresourceLayers::builder()
                                .aspect_mask(vk::ImageAspectFlags::COLOR)
                                .layer_count(1)
                                .build(),
                        )
                        .image_extent(vk::Extent3D {
                            width: SIDE,
                            height: SIDE,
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
                        vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
                    )],
                );
            },
        );
        // SAFETY: the copy above completed, and the readback buffer is the
        // host's own host-visible coherent export of the same memory.
        let read_back = unsafe {
            std::slice::from_raw_parts(
                self.readback_exported_by_the_host.mapped_ptr(),
                READBACK_BYTE_SIZE as usize,
            )
        };
        read_back
            .as_chunks::<4>()
            .0
            .iter()
            .map(|pixel| pixel[0])
            .collect()
    }
}

/// `texture`, an OPAQUE_FD export of the host's device, imported onto a
/// consumer device of the same GPU with a readback buffer; `None`, saying
/// why, where this machine cannot.
fn read_on_another_device(
    host_device: &Arc<HostVulkanDevice>,
    texture: &crate::core::rhi::Texture,
) -> Option<PictureReadOnAnotherDevice> {
    let consumer_device = match ConsumerVulkanDevice::new_on_the_device_the_runtime_named(
        host_device.physical_device_uuid(),
    ) {
        Ok(device) => Arc::new(device),
        Err(refusal) => {
            println!("no consumer device on this GPU ({refusal}) — skipping");
            return None;
        }
    };
    let exported = texture.vulkan_inner();
    let imported = ConsumerVulkanTexture::from_opaque_fd(
        &consumer_device,
        exported
            .export_opaque_fd_memory()
            .expect("the picture's OPAQUE_FD"),
        SIDE,
        SIDE,
        TextureFormat::Rgba8Unorm,
        exported.vk_image_usage_flags().bits(),
        exported.vma_allocation_size(),
        exported
            .vma_allocation_memory_type_index()
            .expect("the picture states its memory type index"),
    )
    .expect("the picture imports onto the consumer");
    let readback_exported_by_the_host =
        HostVulkanBuffer::new_opaque_fd_export(host_device, READBACK_BYTE_SIZE)
            .expect("a host-visible readback buffer the host exports");
    let readback_fd = readback_exported_by_the_host
        .export_opaque_fd_memory()
        .expect("the readback buffer's fd");
    let readback_on_the_consumer =
        ConsumerVulkanBuffer::from_opaque_fd_at_stated_memory_type_index(
            &consumer_device,
            // SAFETY: a fresh fd the export just returned; nothing else holds it.
            unsafe { OwnedFd::from_raw_fd(readback_fd) },
            READBACK_BYTE_SIZE as vk::DeviceSize,
            readback_exported_by_the_host
                .vma_allocation_memory_type_index()
                .expect("the readback buffer states its memory type index"),
        )
        .expect("the readback buffer imports onto the consumer");
    Some(PictureReadOnAnotherDevice {
        consumer_device,
        imported,
        readback_on_the_consumer,
        readback_exported_by_the_host,
    })
}

/// A batch drawing frame 2 over frame 1, held back on the GPU behind a host
/// timeline: the batch returns only once the GPU has drawn it, so the
/// consumer, reading the moment it returns on a queue of its own, sees frame
/// 2 in every pixel. A batch that returned at its submission would hand the
/// consumer frame 1 while the GPU is still held back.
#[test]
fn another_device_reading_a_picture_as_its_batch_returns_sees_the_frame_the_batch_drew() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let host_device = Arc::clone(&sandbox.host_inner().device().inner);
    let descriptor = TextureDescriptor::new(SIDE, SIDE, TextureFormat::Rgba8Unorm).with_usage(
        TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_SRC,
    );
    let picture = match sandbox
        .host_inner()
        .device()
        .create_texture_opaque_fd_export(&descriptor)
    {
        Ok(picture) => picture,
        Err(refusal) => {
            println!("no OPAQUE_FD render target on this driver ({refusal}) — skipping");
            return;
        }
    };
    sandbox
        .escalate(|full| {
            full.register_texture("held-back-picture", picture.clone());
            Ok(())
        })
        .expect("the picture registers");
    let Some(reader) = read_on_another_device(&host_device, &picture) else {
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let kernel_drawing = |frame_number: u8| {
        register_graphics_kernel_or_panic(
            &sandbox,
            &registry,
            register_from_slang(
                &format!("held-back-frame-{frame_number}"),
                &frame_number_fragment_slang(frame_number),
            ),
        )
        .handle_id
    };
    let (frame_1, frame_2) = (kernel_drawing(1), kernel_drawing(2));
    let drawing = |request_id: &str, kernel_id: &str| {
        let mut run = make_run_req(request_id, kernel_id, "held-back-picture");
        run.wire_draw.extent_width = SIDE;
        run.wire_draw.extent_height = SIDE;
        draw(&sandbox, &registry, run)
    };
    assert!(matches!(
        drawing("frame-1", &frame_1),
        EscalateResponse::Ok(_)
    ));
    assert!(
        reader.red_of_every_pixel().iter().all(|&red| red == 1),
        "frame 1 is drawn before the held-back batch"
    );

    let gate = Arc::new(
        HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a host timeline"),
    );
    sandbox
        .host_inner()
        .hold_the_next_graphics_batch_back_until(Arc::clone(&gate), 1);
    let (returned_while_held_back, red_read_as_it_returned) = std::thread::scope(|scope| {
        let batch = scope.spawn(|| drawing("frame-2", &frame_2));
        let held_back_since = Instant::now();
        while !batch.is_finished() && held_back_since.elapsed() < HELD_BACK_FOR {
            std::thread::sleep(Duration::from_millis(5));
        }
        let returned_while_held_back = batch.is_finished();
        if !returned_while_held_back {
            gate.signal_host(1).expect("the GPU is let go");
        }
        let response = batch.join().expect("the batch's thread");
        // Read the moment the batch has returned, before the GPU is let go
        // where the batch returned while it was held back.
        let red_read_as_it_returned = reader.red_of_every_pixel();
        if returned_while_held_back {
            gate.signal_host(1).expect("the GPU is let go");
        }
        assert!(matches!(response, EscalateResponse::Ok(_)), "{response:?}");
        (returned_while_held_back, red_read_as_it_returned)
    });

    let pixels_not_frame_2 = red_read_as_it_returned
        .iter()
        .filter(|&&red| red != 2)
        .count();
    assert_eq!(
        pixels_not_frame_2,
        0,
        "{pixels_not_frame_2} of {} pixels read as the batch returned are not frame 2 (first \
         reads {}); the batch returned {} the GPU drew it",
        SIDE * SIDE,
        red_read_as_it_returned[0],
        if returned_while_held_back {
            "before"
        } else {
            "after"
        }
    );
}
