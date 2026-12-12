// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A batch of draws returns with its pictures drawn: a reader on another
//! device, as another process reads a surface it imported, sees the frame the
//! batch drew the moment the batch returns, even while the GPU is held back
//! from running it.

use std::sync::Arc;
use std::time::{Duration, Instant};

use streamlib_consumer_rhi::{ConsumerVulkanDevice, ConsumerVulkanTexture};

use super::*;
use crate::core::rhi::TextureDescriptor;
use crate::host_rhi::HostTextureExt as _;
use crate::vulkan::rhi::opaque_fd_consumer_readback_test_fixture::ReadbackSharedWithConsumer;
use crate::vulkan::rhi::{HostVulkanDevice, HostVulkanTimelineSemaphore, VulkanTextureLike as _};

const SIDE: u32 = 64;
const READBACK_BYTE_SIZE: u64 = SIDE as u64 * SIDE as u64 * 4;
/// How long the test holds the GPU back while the batch it held back stays
/// blocked, before letting it run.
const HELD_BACK_FOR: Duration = Duration::from_millis(100);

/// The frame number each frame draws over the whole picture, in red, as unorm8.
fn frame_number_fragment_slang(frame_number: u8) -> String {
    format!(
        "float4 main(float4 position : SV_Position) : SV_Target {{\n    \
         return float4({}.0 / 255.0, 0.0, 0.0, 1.0);\n}}\n",
        frame_number
    )
}

/// A picture the host exported, imported onto a consumer device of the same
/// GPU with a readback buffer.
struct PictureReadOnAnotherDevice {
    consumer_device: Arc<ConsumerVulkanDevice>,
    imported: ConsumerVulkanTexture,
    readback: ReadbackSharedWithConsumer,
}

impl PictureReadOnAnotherDevice {
    /// `texture`, an OPAQUE_FD export of `host_device`, imported onto a
    /// consumer device of the same GPU.
    fn importing(host_device: &Arc<HostVulkanDevice>, texture: &crate::core::rhi::Texture) -> Self {
        let consumer_device = Arc::new(
            ConsumerVulkanDevice::new_on_the_device_the_runtime_named(
                host_device.physical_device_uuid(),
            )
            .expect("a consumer device on the host's GPU"),
        );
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
        let readback =
            ReadbackSharedWithConsumer::new(host_device, &consumer_device, READBACK_BYTE_SIZE);
        Self {
            consumer_device,
            imported,
            readback,
        }
    }

    /// The red channel of every pixel, read on the consumer's own queue with
    /// no wait on anything the host submitted.
    fn red_of_every_pixel(&self) -> Vec<u8> {
        self.readback
            .read_back_on_the_consumer(
                &self.consumer_device,
                &self.imported,
                streamlib_consumer_rhi::VulkanLayout::COLOR_ATTACHMENT_OPTIMAL,
                SIDE,
                SIDE,
            )
            .as_chunks::<4>()
            .0
            .iter()
            .map(|pixel| pixel[0])
            .collect()
    }
}

/// Lets the GPU run the batch held back behind `timeline`, and when dropped,
/// lets it go if nothing has and waits for the device to drain: a test that
/// fails never leaves the GPU waiting, or writing into what the test frees.
struct GpuLetGoOnDrop<'test> {
    host_device: &'test HostVulkanDevice,
    timeline: &'test HostVulkanTimelineSemaphore,
    let_go: bool,
}

impl GpuLetGoOnDrop<'_> {
    fn let_go(&mut self) {
        if !self.let_go {
            self.let_go = true;
            self.timeline.signal_host(1).expect("the GPU is let go");
        }
    }
}

impl Drop for GpuLetGoOnDrop<'_> {
    fn drop(&mut self) {
        if !self.let_go {
            self.let_go = true;
            let _ = self.timeline.signal_host(1);
        }
        let _ = self.host_device.wait_idle();
    }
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
    let picture = sandbox
        .host_inner()
        .device()
        .create_texture_opaque_fd_export(&descriptor)
        .expect("an OPAQUE_FD render target");
    sandbox
        .escalate(|full| {
            full.register_texture("held-back-picture", picture.clone());
            Ok(())
        })
        .expect("the picture registers");
    let reader = PictureReadOnAnotherDevice::importing(&host_device, &picture);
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
        "frame 1, read as its own batch returned, is not drawn: the batch returned before the \
         GPU drew it"
    );

    let gate = Arc::new(
        HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a host timeline"),
    );
    sandbox
        .host_inner()
        .hold_the_next_graphics_batch_back_until(Arc::clone(&gate), 1);
    let (returned_while_held_back, red_read_as_it_returned) = std::thread::scope(|scope| {
        // Dropped before the scope joins the batch's thread, a panic included.
        let mut gpu = GpuLetGoOnDrop {
            host_device: &host_device,
            timeline: &gate,
            let_go: false,
        };
        let batch = scope.spawn(|| drawing("frame-2", &frame_2));
        let held_back_since = Instant::now();
        while !batch.is_finished() && held_back_since.elapsed() < HELD_BACK_FOR {
            std::thread::sleep(Duration::from_millis(5));
        }
        let returned_while_held_back = batch.is_finished();
        // Where the batch returned while the GPU is held back, read before
        // letting it go; otherwise the batch returns only once let go.
        let (response, red_read_as_it_returned) = if returned_while_held_back {
            let red = reader.red_of_every_pixel();
            gpu.let_go();
            (batch.join(), red)
        } else {
            gpu.let_go();
            let response = batch.join();
            (response, reader.red_of_every_pixel())
        };
        let response = response.expect("the batch's thread");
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
