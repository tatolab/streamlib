// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A reader on another device, as another process reads a surface it
//! imported, sees the frame a batch of draws drew: the moment a batch that
//! waits on the GPU returns, and, for a batch that hands its picture off at its
//! submit, once the picture's completion timeline reaches the value the batch's
//! reply names, even while the GPU is held back from running it.

use std::sync::Arc;
use std::time::{Duration, Instant};

use streamlib_consumer_rhi::{
    ConsumerVulkanDevice, ConsumerVulkanTexture, ConsumerVulkanTimelineSemaphore,
};

use super::a_picture_handed_off_at_its_submit_tests::note_each_frame_names_its_completion_value;
use super::concurrent_helper_draw_batch_tests::A_BATCH_REACHES_THE_QUEUE_WITHIN;
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_held_back_by_a_test_fixture::GpuLetGoOnDrop;
use crate::core::rhi::TextureDescriptor;
use crate::host_rhi::HostTextureExt as _;
use crate::vulkan::rhi::opaque_fd_consumer_readback_test_fixture::ReadbackSharedWithConsumer;
use crate::vulkan::rhi::{HostVulkanDevice, HostVulkanTimelineSemaphore, VulkanTextureLike as _};

const SIDE: u32 = 64;
const READBACK_BYTE_SIZE: u64 = SIDE as u64 * SIDE as u64 * 4;
/// How long the test holds the GPU back while the batch it held back stays
/// blocked, before letting it run.
const HELD_BACK_FOR: Duration = Duration::from_millis(100);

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
            let joined = batch.join();
            // The batch returned before the GPU drew it, so its draw may still run.
            gpu.drain();
            (joined, red)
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

/// How long a reader on another device waits for a picture's completion
/// timeline before the test gives up on the value ever being signaled.
const A_READER_WAITS_FOR_THE_COMPLETION_AT_MOST: Duration = Duration::from_secs(10);

/// A batch drawing frame 2 over frame 1, held back on the GPU behind a host
/// timeline, hands the picture off at its submit, naming the value its
/// submission signals on the picture's `produce_done` timeline. The consumer
/// imports that timeline with the picture, as a helper process does, and waits
/// on its own device for the value before it reads: it is still waiting while
/// the GPU is held, and once let go it sees frame 2 in every pixel. A device
/// that exports no timeline semaphore crosses the picture with none, and the
/// batch then waits on the GPU before it returns.
#[test]
fn another_device_reading_a_picture_handed_off_at_its_submit_waits_on_its_completion_timeline() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    sandbox
        .host_inner()
        .let_graphics_batches_hand_off_at_their_submit();
    let host_device = Arc::clone(&sandbox.host_inner().device().inner);
    let descriptor = TextureDescriptor::new(SIDE, SIDE, TextureFormat::Rgba8Unorm).with_usage(
        TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_SRC,
    );
    let picture = sandbox
        .host_inner()
        .device()
        .create_texture_opaque_fd_export(&descriptor)
        .expect("an OPAQUE_FD render target");
    let produce_done = host_device.supports_semaphore_export().then(|| {
        Arc::new(
            HostVulkanTimelineSemaphore::new_exportable(host_device.device(), 0)
                .expect("an exportable produce_done timeline"),
        )
    });
    sandbox
        .escalate(|full| match &produce_done {
            Some(produce_done) => {
                full.register_texture_with_completion_timeline(
                    "handed-off-picture",
                    picture.clone(),
                    Some(Arc::clone(produce_done)),
                );
                note_each_frame_names_its_completion_value(full.host_inner(), "handed-off-picture");
                Ok(())
            }
            None => {
                full.register_texture("handed-off-picture", picture.clone());
                Ok(())
            }
        })
        .expect("the picture registers");
    let reader = PictureReadOnAnotherDevice::importing(&host_device, &picture);
    let produce_done_on_the_reader = produce_done.as_ref().map(|produce_done| {
        ConsumerVulkanTimelineSemaphore::from_imported_opaque_fd(
            &reader.consumer_device,
            produce_done
                .export_opaque_fd()
                .expect("the produce_done timeline's OPAQUE_FD"),
        )
        .expect("the produce_done timeline imports onto the consumer")
    });
    // What the consumer does with a frame's descriptor: wait on the GPU for
    // the value it names, then read.
    let read_once_drawn = |completion_value: Option<u64>| {
        if let (Some(produce_done), Some(value)) = (&produce_done_on_the_reader, completion_value) {
            produce_done
                .wait(
                    value,
                    A_READER_WAITS_FOR_THE_COMPLETION_AT_MOST.as_nanos() as u64,
                )
                .unwrap_or_else(|wait_failure| {
                    panic!(
                        "the picture's produce_done timeline never reached {value}, the value \
                         the batch's reply names: {wait_failure}"
                    )
                });
        }
        reader.red_of_every_pixel()
    };
    let registry = EscalateHandleRegistry::new();
    let kernel_drawing = |frame_number: u8| {
        register_graphics_kernel_or_panic(
            &sandbox,
            &registry,
            register_from_slang(
                &format!("handed-off-frame-{frame_number}"),
                &frame_number_fragment_slang(frame_number),
            ),
        )
        .handle_id
    };
    let (frame_1, frame_2) = (kernel_drawing(1), kernel_drawing(2));
    let drawing = |request_id: &str, kernel_id: &str| {
        let mut run = make_run_req(request_id, kernel_id, "handed-off-picture");
        run.wire_draw.extent_width = SIDE;
        run.wire_draw.extent_height = SIDE;
        draw(&sandbox, &registry, run)
    };
    let frame_1_drawn = drawing("frame-1", &frame_1);
    let frame_1_value = completion_value_the_reply_names(&frame_1_drawn, "handed-off-picture");
    assert_eq!(
        frame_1_value.is_some(),
        produce_done.is_some(),
        "the reply names a completion value exactly for a picture crossing with a timeline: \
         {frame_1_drawn:?}"
    );
    assert!(
        read_once_drawn(frame_1_value).iter().all(|&red| red == 1),
        "frame 1, read once its completion value was reached, is not drawn"
    );

    let gate = Arc::new(
        HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a host timeline"),
    );
    sandbox
        .host_inner()
        .hold_the_next_graphics_batch_back_until(Arc::clone(&gate), 1);
    let (returned_while_held_back, read_while_held_back, red_read) = std::thread::scope(|scope| {
        // Dropped before the scope joins the threads, a panic included.
        let mut gpu = GpuLetGoOnDrop {
            host_device: &host_device,
            timeline: &gate,
            let_go: false,
        };
        let batch = scope.spawn(|| drawing("frame-2", &frame_2));
        // A batch handing off at its submit returns however late its thread
        // starts; one that waits on the GPU is watched only briefly.
        let watched_at_most = if produce_done.is_some() {
            A_BATCH_REACHES_THE_QUEUE_WITHIN
        } else {
            HELD_BACK_FOR
        };
        let held_back_since = Instant::now();
        while !batch.is_finished() && held_back_since.elapsed() < watched_at_most {
            std::thread::sleep(Duration::from_millis(5));
        }
        let returned_while_held_back = batch.is_finished();
        if !returned_while_held_back {
            // A batch that waits on the GPU returns once let go.
            gpu.let_go();
            let response = batch.join().expect("the batch's thread");
            let frame_2_value = completion_value_the_reply_names(&response, "handed-off-picture");
            return (false, false, read_once_drawn(frame_2_value));
        }
        let response = batch.join().expect("the batch's thread");
        let frame_2_value = completion_value_the_reply_names(&response, "handed-off-picture");
        // The reader's own wait, bounded short while the GPU is held: reaching
        // the value now would mean it was signaled before the GPU drew.
        let read_while_held_back = match (&produce_done_on_the_reader, frame_2_value) {
            (Some(produce_done), Some(value)) => produce_done
                .wait(value, HELD_BACK_FOR.as_nanos() as u64)
                .is_ok(),
            _ => true,
        };
        gpu.let_go();
        let red_read = read_once_drawn(frame_2_value);
        // The batch returned before the GPU drew it, so its draw may still run.
        gpu.drain();
        (true, read_while_held_back, red_read)
    });

    let pixels_not_frame_2 = red_read.iter().filter(|&&red| red != 2).count();
    assert_eq!(
        pixels_not_frame_2,
        0,
        "{pixels_not_frame_2} of {} pixels the consumer read are not frame 2 (first reads {})",
        SIDE * SIDE,
        red_read[0]
    );
    assert_eq!(
        returned_while_held_back,
        produce_done.is_some(),
        "a batch hands a picture crossing with a completion timeline off at its submit, and \
         waits on the GPU for one crossing without"
    );
    assert!(
        !read_while_held_back,
        "the consumer read the picture while the GPU was held back from drawing it"
    );
}
