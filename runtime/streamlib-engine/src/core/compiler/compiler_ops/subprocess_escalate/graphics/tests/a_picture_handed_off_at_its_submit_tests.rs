// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A batch of draws that hands its picture off at its submit, while the GPU is
//! held back from drawing it: a GPU node in this engine reading the picture
//! reaches the queue meanwhile and is ordered after the batch on the GPU, and a
//! CPU readback of it waits for the GPU and reads the new pixels.

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::concurrent_helper_draw_batch_tests::{
    A_BATCH_REACHES_THE_QUEUE_WITHIN, wait_for_the_batch_count_to_reach,
};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_held_back_by_a_test_fixture::GpuLetGoOnDrop;
use crate::core::test_support::rig_only_capability_skip::{
    RigOnlyCapability, skip_because_this_machine_lacks_naming_the_refusal,
};
use crate::host_rhi::HostTextureExt as _;
use crate::vulkan::rhi::HostVulkanTimelineSemaphore;

const SIDE: u32 = 64;
/// How long a reader is watched while the GPU stays held back, before the test
/// lets it go.
const HELD_BACK_FOR: Duration = Duration::from_millis(100);

/// The pixel at the fragment's position of `source_image`.
const SAMPLED_INPUT_FRAGMENT_SLANG: &str = "\
[[vk::binding(0, 0)]] Sampler2D source_image;
float4 main(float4 fragment_position : SV_Position) : SV_Target {
    return source_image.Load(int3(int2(fragment_position.xy), 0));
}
";

/// A `SIDE`² color texture registered under `surface_id` with a completion
/// timeline of its own, so a batch writing it hands it off at its submit on
/// any device; returned held with the timeline.
fn picture_whose_writes_signal(
    sandbox: &GpuContextLimitedAccess,
    surface_id: &str,
) -> (
    crate::core::context::PooledTextureHandle,
    Arc<HostVulkanTimelineSemaphore>,
) {
    sandbox
        .escalate(|full| {
            let picture = full.host_inner().acquire_texture(
                &TexturePoolDescriptor::new(SIDE, SIDE, TextureFormat::Rgba8Unorm).with_usage(
                    TextureUsages::RENDER_ATTACHMENT
                        | TextureUsages::TEXTURE_BINDING
                        | TextureUsages::COPY_SRC,
                ),
            )?;
            let completion_timeline = Arc::new(HostVulkanTimelineSemaphore::new(
                full.host_vulkan_device_arc()?.device(),
                0,
            )?);
            full.register_texture_with_completion_timeline(
                surface_id,
                picture.texture().clone(),
                Some(Arc::clone(&completion_timeline)),
            )?;
            note_each_frame_names_its_completion_value(full.host_inner(), surface_id);
            Ok((picture, completion_timeline))
        })
        .expect("a picture whose writes signal a completion timeline")
}

/// Record that each frame of the texture registered as `surface_id` names its
/// completion value, as a node output pool slot's does once a claim table
/// covers it.
pub(super) fn note_each_frame_names_its_completion_value(
    host: &crate::core::context::GpuContext,
    surface_id: &str,
) {
    host.producer_registered_texture_for_surface_id(surface_id)
        .expect("the texture is registered")
        .completion_timeline()
        .expect("the texture is registered with a completion timeline")
        .note_each_frame_names_its_completion_value();
}

/// A draw of the full-screen triangle of `kernel_id` into `target_surface_id`.
fn drawing_into(request_id: &str, kernel_id: &str, target_surface_id: &str) -> DrawRequest {
    let mut run = make_run_req(request_id, kernel_id, target_surface_id);
    run.extent_width = SIDE;
    run.extent_height = SIDE;
    run
}

/// The red channel of every pixel of `texture`, read back through the engine's
/// CPU readback, which copies on the engine's queue and waits for its copy.
fn red_of_every_pixel(
    sandbox: &GpuContextLimitedAccess,
    texture: &crate::core::rhi::Texture,
) -> Vec<u8> {
    every_pixel_of(sandbox, texture, SIDE)
        .as_chunks::<4>()
        .0
        .iter()
        .map(|pixel| pixel[0])
        .collect()
}

/// Each `(kernel id, frame number)` drawing that frame number over a picture.
fn kernels_drawing_frames(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    frame_numbers: &[u8],
) -> Vec<String> {
    frame_numbers
        .iter()
        .map(|&frame_number| {
            register_graphics_kernel_or_panic(
                sandbox,
                registry,
                register_from_slang(
                    &format!("handed-off-frame-{frame_number}"),
                    &frame_number_fragment_slang(frame_number),
                ),
            )
            .handle_id
        })
        .collect()
}

/// A batch drawing frame 2 over frame 1 is held back on the GPU and hands the
/// picture off at its submit. Another helper's batch sampling the picture into
/// a target of its own reaches the queue while the first is still held, and
/// returns at its submit too: neither waited on the CPU for the GPU. Let go,
/// the reader's target holds frame 2 in every pixel, so the GPU ran the reader
/// after the batch it read; under sync validation a reader the queue did not
/// order after the batch's write is a hazard the layer reports.
#[test]
fn a_gpu_node_reading_a_picture_handed_off_at_its_submit_is_ordered_after_its_batch_on_the_gpu() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    sandbox
        .host_inner()
        .let_graphics_batches_hand_off_at_their_submit();
    let host_device = Arc::clone(&sandbox.host_inner().device().inner);
    let (_picture, _) = picture_whose_writes_signal(&sandbox, "handed-off-picture");
    let (read_into, _) = picture_whose_writes_signal(&sandbox, "what-the-gpu-node-read");
    let producer = EscalateHandleRegistry::new();
    let reader = EscalateHandleRegistry::new();
    let frames = kernels_drawing_frames(&sandbox, &producer, &[1, 2]);
    let sampling_kernel = register_graphics_kernel_or_panic(
        &sandbox,
        &reader,
        register_from_slang("sampling-the-picture", SAMPLED_INPUT_FRAGMENT_SLANG),
    )
    .handle_id;
    let mut reading_the_picture = drawing_into("read", &sampling_kernel, "what-the-gpu-node-read");
    reading_the_picture.bindings = vec![EscalateRequestRunGraphicsDrawBinding {
        element: 0,
        kind: EscalateGraphicsBindingKind::SampledTexture,
        name: "source_image".to_string(),
        surface_uuid: "handed-off-picture".to_string(),
    }];
    assert!(matches!(
        draw(
            &sandbox,
            &producer,
            drawing_into("frame-1", &frames[0], "handed-off-picture")
        ),
        EscalateResponse::Ok(_)
    ));

    let gate = Arc::new(
        HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a host timeline"),
    );
    let batches_before = sandbox.host_inner().graphics_batches_submitted();
    sandbox
        .host_inner()
        .hold_the_next_graphics_batch_back_until(Arc::clone(&gate), 1);
    let mut gpu = GpuLetGoOnDrop {
        host_device: &host_device,
        timeline: &gate,
        let_go: false,
    };
    let producer_returned = draw(
        &sandbox,
        &producer,
        drawing_into("frame-2", &frames[1], "handed-off-picture"),
    );
    assert!(
        matches!(producer_returned, EscalateResponse::Ok(_)),
        "{producer_returned:?}"
    );
    let reader_returned = draw(&sandbox, &reader, reading_the_picture);
    assert!(
        matches!(reader_returned, EscalateResponse::Ok(_)),
        "{reader_returned:?}"
    );
    wait_for_the_batch_count_to_reach(
        &sandbox,
        batches_before + 2,
        "the reader's batch never reached the queue while the batch it reads was held back",
    );
    // Both returned with the GPU still held back, so neither waited on the
    // CPU for the batch drawing the picture.
    gpu.let_go();

    let pixels_not_frame_2 = red_of_every_pixel(&sandbox, read_into.texture())
        .iter()
        .filter(|&&red| red != 2)
        .count();
    assert_eq!(
        pixels_not_frame_2, 0,
        "{pixels_not_frame_2} pixels the GPU node read are not frame 2: it ran before the \
         batch whose picture it reads"
    );
}

/// A batch drawing frame 2 over frame 1 is held back on the GPU and hands the
/// picture off at its submit. A CPU readback of the picture then waits for the
/// GPU, not for the batch: it is still waiting while the GPU is held, and once
/// let go it reads frame 2 in every pixel.
#[test]
fn a_cpu_readback_of_a_picture_handed_off_at_its_submit_waits_for_the_gpu_and_reads_the_new_pixels()
{
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    sandbox
        .host_inner()
        .let_graphics_batches_hand_off_at_their_submit();
    let host_device = Arc::clone(&sandbox.host_inner().device().inner);
    let (picture, completion_timeline) = picture_whose_writes_signal(&sandbox, "picture-read-back");
    let registry = EscalateHandleRegistry::new();
    let frames = kernels_drawing_frames(&sandbox, &registry, &[1, 2]);
    assert!(matches!(
        draw(
            &sandbox,
            &registry,
            drawing_into("frame-1", &frames[0], "picture-read-back")
        ),
        EscalateResponse::Ok(_)
    ));

    let gate = Arc::new(
        HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a host timeline"),
    );
    sandbox
        .host_inner()
        .hold_the_next_graphics_batch_back_until(Arc::clone(&gate), 1);
    let (read_while_held, red_read) = std::thread::scope(|scope| {
        // Dropped before the scope joins the readback's thread, a panic included.
        let mut gpu = GpuLetGoOnDrop {
            host_device: &host_device,
            timeline: &gate,
            let_go: false,
        };
        let frame_2 = draw(
            &sandbox,
            &registry,
            drawing_into("frame-2", &frames[1], "picture-read-back"),
        );
        let frame_2_value = completion_value_the_reply_names(&frame_2, "picture-read-back")
            .expect("the reply names the picture's completion value");
        assert!(
            completion_timeline.current_value().expect("its value") < frame_2_value,
            "the picture's completion timeline reached frame 2's value while its batch is held \
             back on the GPU"
        );
        let readback = scope.spawn(|| red_of_every_pixel(&sandbox, picture.texture()));
        let held_since = Instant::now();
        while !readback.is_finished() && held_since.elapsed() < HELD_BACK_FOR {
            std::thread::sleep(Duration::from_millis(5));
        }
        let read_while_held = readback.is_finished();
        gpu.let_go();
        let red_read = readback.join().expect("the readback's thread");
        completion_timeline
            .wait(
                frame_2_value,
                A_BATCH_REACHES_THE_QUEUE_WITHIN.as_nanos() as u64,
            )
            .expect("the picture's completion timeline reaches frame 2's value once let go");
        (read_while_held, red_read)
    });

    let pixels_not_frame_2 = red_read.iter().filter(|&&red| red != 2).count();
    assert_eq!(
        pixels_not_frame_2,
        0,
        "{pixels_not_frame_2} of {} pixels read back are not frame 2 (first reads {})",
        SIDE * SIDE,
        red_read[0]
    );
    assert!(
        !read_while_held,
        "the readback finished while the GPU was held back from drawing what it reads"
    );
}

/// A picture whose frames cross without a GPU pool slot descriptor, as a
/// one-off acquisition's do, gives its readers no completion value to wait
/// for: a batch drawing it waits on the GPU before it hands the picture off,
/// even where batches hand off at their submit.
#[test]
fn a_picture_whose_frames_name_no_completion_value_is_handed_off_only_once_drawn() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    sandbox
        .host_inner()
        .let_graphics_batches_hand_off_at_their_submit();
    let host_device = Arc::clone(&sandbox.host_inner().device().inner);
    let (_picture, completion_timeline) = sandbox
        .escalate(|full| {
            let picture = full.host_inner().acquire_texture(
                &TexturePoolDescriptor::new(SIDE, SIDE, TextureFormat::Rgba8Unorm)
                    .with_usage(TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC),
            )?;
            let completion_timeline = Arc::new(HostVulkanTimelineSemaphore::new(
                full.host_vulkan_device_arc()?.device(),
                0,
            )?);
            full.register_texture_with_completion_timeline(
                "a-one-off-picture",
                picture.texture().clone(),
                Some(Arc::clone(&completion_timeline)),
            )?;
            Ok((picture, completion_timeline))
        })
        .expect("a picture whose frames name no completion value");
    let registry = EscalateHandleRegistry::new();
    let frames = kernels_drawing_frames(&sandbox, &registry, &[1]);

    let gate = Arc::new(
        HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a host timeline"),
    );
    sandbox
        .host_inner()
        .hold_the_next_graphics_batch_back_until(Arc::clone(&gate), 1);
    let (returned_while_held_back, response) = std::thread::scope(|scope| {
        let mut gpu = GpuLetGoOnDrop {
            host_device: &host_device,
            timeline: &gate,
            let_go: false,
        };
        let batch = scope.spawn(|| {
            draw(
                &sandbox,
                &registry,
                drawing_into("frame-1", &frames[0], "a-one-off-picture"),
            )
        });
        let held_since = Instant::now();
        while !batch.is_finished() && held_since.elapsed() < HELD_BACK_FOR {
            std::thread::sleep(Duration::from_millis(5));
        }
        let returned_while_held_back = batch.is_finished();
        gpu.let_go();
        (
            returned_while_held_back,
            batch.join().expect("the batch's thread"),
        )
    });

    assert!(matches!(response, EscalateResponse::Ok(_)), "{response:?}");
    assert!(
        !returned_while_held_back,
        "the batch handed off a picture whose readers learn no completion value before the GPU \
         drew it"
    );
    assert!(
        completion_timeline.current_value().expect("its value") >= 1,
        "the batch returned before the picture's write completed"
    );
}

/// A viewer importing a frame for a display reads the frame's own pool slot
/// when it is a tiled DMA-BUF image, with nothing it can wait on. A batch
/// drawing the slot is held back on the GPU and hands it off at its submit:
/// the engine's answer naming the slot waits until the GPU has drawn it.
#[test]
fn a_viewer_importing_a_frame_for_a_display_is_answered_once_the_gpu_has_drawn_it() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    sandbox
        .host_inner()
        .let_graphics_batches_hand_off_at_their_submit();
    let host_device = Arc::clone(&sandbox.host_inner().device().inner);
    let mut render_target_refused = None;
    let slot = match sandbox.escalate(|full| {
        full.host_inner()
            .acquire_render_target_dma_buf_image(SIDE, SIDE, TextureFormat::Rgba8Unorm)
            .inspect_err(|refusal| render_target_refused = Some(refusal.to_string()))
    }) {
        Ok(slot)
            if slot
                .vulkan_inner()
                .is_a_dma_buf_image_with_a_tiled_drm_format_modifier() =>
        {
            slot
        }
        Ok(_) => {
            skip_because_this_machine_lacks_naming_the_refusal(
                RigOnlyCapability::DmaBufModifiers,
                "this device allocates render targets only LINEAR",
            );
            return;
        }
        Err(failed) => {
            let refusal = render_target_refused.unwrap_or_else(|| {
                panic!("acquiring the slot failed past its render target: {failed}")
            });
            skip_because_this_machine_lacks_naming_the_refusal(
                RigOnlyCapability::DmaBufModifiers,
                format!("no DMA-BUF render target on this device: {refusal}"),
            );
            return;
        }
    };
    let completion_timeline = Arc::new(
        HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a completion timeline"),
    );
    sandbox
        .escalate(|full| {
            full.register_texture_with_completion_timeline(
                "viewed-slot",
                slot.clone(),
                Some(Arc::clone(&completion_timeline)),
            )?;
            note_each_frame_names_its_completion_value(full.host_inner(), "viewed-slot");
            Ok(())
        })
        .expect("the slot registers");
    let registry = EscalateHandleRegistry::new();
    let frames = kernels_drawing_frames(&sandbox, &registry, &[1, 2]);
    assert!(matches!(
        draw(
            &sandbox,
            &registry,
            drawing_into("frame-1", &frames[0], "viewed-slot")
        ),
        EscalateResponse::Ok(_)
    ));

    let gate = Arc::new(
        HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a host timeline"),
    );
    sandbox
        .host_inner()
        .hold_the_next_graphics_batch_back_until(Arc::clone(&gate), 1);
    let (answered_while_held_back, answer) = std::thread::scope(|scope| {
        let mut gpu = GpuLetGoOnDrop {
            host_device: &host_device,
            timeline: &gate,
            let_go: false,
        };
        let frame_2 = draw(
            &sandbox,
            &registry,
            drawing_into("frame-2", &frames[1], "viewed-slot"),
        );
        assert!(matches!(frame_2, EscalateResponse::Ok(_)), "{frame_2:?}");
        let viewer = scope.spawn(|| {
            sandbox
                .host_inner()
                .surface_share_id_a_viewer_reads_the_frame_through(
                    "viewed-slot#2",
                    streamlib_surface_client::ViewedFrameReadBy::DisplayImport,
                    None,
                )
        });
        let held_since = Instant::now();
        while !viewer.is_finished() && held_since.elapsed() < HELD_BACK_FOR {
            std::thread::sleep(Duration::from_millis(5));
        }
        let answered_while_held_back = viewer.is_finished();
        gpu.let_go();
        let answer = viewer.join().expect("the viewer's thread");
        gpu.drain();
        (answered_while_held_back, answer)
    });

    assert_eq!(
        answer.expect("the viewer is answered"),
        "viewed-slot",
        "a display reads a tiled DMA-BUF slot itself"
    );
    assert!(
        !answered_while_held_back,
        "the viewer was handed the slot for a display while the GPU was held back from drawing \
         it: the display would show the frame before"
    );
    let pixels_not_frame_2 = red_of_every_pixel(&sandbox, &slot)
        .iter()
        .filter(|&&red| red != 2)
        .count();
    assert_eq!(pixels_not_frame_2, 0, "the slot does not hold frame 2");
}

/// A tensor storage buffer `scores` a draw binds, read into the red channel.
const STORAGE_BUFFER_READ_FRAGMENT_SLANG: &str = "\
[[vk::binding(0, 0)]] StructuredBuffer<int> scores;
float4 main(float4 position : SV_Position) : SV_Target {
    return float4(float(scores[0] & 255) / 255.0, 0.0, 0.0, 1.0);
}
";

/// A batch binding a tensor storage buffer another process may import names
/// no completion value for it, as a storage buffer carries none: the batch
/// waits on the GPU before its reply, even where batches hand off at their
/// submit and the picture it draws names its own.
#[test]
fn a_batch_binding_a_storage_buffer_another_process_reads_is_handed_off_only_once_drawn() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    sandbox
        .host_inner()
        .let_graphics_batches_hand_off_at_their_submit();
    let host_device = Arc::clone(&sandbox.host_inner().device().inner);
    let (_picture, _) = picture_whose_writes_signal(&sandbox, "picture-beside-a-tensor");
    let registry = EscalateHandleRegistry::new();
    let storage = answered(
        &sandbox,
        &registry,
        EscalateRequest::AcquireStorageBuffer(EscalateRequestAcquireStorageBuffer {
            request_id: "acquire-tensor".to_string(),
            dtype: "int32".to_string(),
            shape: vec![4],
            node_output_pool: None,
        }),
    );
    let EscalateResponse::Ok(storage) = storage else {
        panic!("acquiring a tensor storage buffer failed: {storage:?}");
    };
    let kernel_id = register_graphics_kernel_or_panic(
        &sandbox,
        &registry,
        register_from_slang("reading-a-tensor", STORAGE_BUFFER_READ_FRAGMENT_SLANG),
    )
    .handle_id;
    let mut drawing = drawing_into("frame-1", &kernel_id, "picture-beside-a-tensor");
    drawing.bindings = vec![EscalateRequestRunGraphicsDrawBinding {
        element: 0,
        kind: EscalateGraphicsBindingKind::StorageBuffer,
        name: "scores".to_string(),
        surface_uuid: storage.handle_id.clone(),
    }];

    let gate = Arc::new(
        HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a host timeline"),
    );
    sandbox
        .host_inner()
        .hold_the_next_graphics_batch_back_until(Arc::clone(&gate), 1);
    let (returned_while_held_back, response) = std::thread::scope(|scope| {
        let mut gpu = GpuLetGoOnDrop {
            host_device: &host_device,
            timeline: &gate,
            let_go: false,
        };
        let batch = scope.spawn(|| draw(&sandbox, &registry, drawing));
        let held_since = Instant::now();
        while !batch.is_finished() && held_since.elapsed() < HELD_BACK_FOR {
            std::thread::sleep(Duration::from_millis(5));
        }
        let returned_while_held_back = batch.is_finished();
        gpu.let_go();
        let response = batch.join().expect("the batch's thread");
        gpu.drain();
        (returned_while_held_back, response)
    });

    assert!(matches!(response, EscalateResponse::Ok(_)), "{response:?}");
    assert!(
        !returned_while_held_back,
        "the batch handed off a tensor storage buffer another process reads before the GPU ran \
         it"
    );
}
