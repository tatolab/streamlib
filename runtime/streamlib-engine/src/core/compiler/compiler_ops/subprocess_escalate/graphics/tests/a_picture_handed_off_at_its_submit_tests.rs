// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A batch of draws that hands its picture off at its submit, while the GPU is
//! held back from drawing it: a GPU node in this engine reading the picture
//! reaches the queue meanwhile and is ordered after the batch on the GPU, and a
//! CPU readback of it waits for the GPU and reads the new pixels.

use std::sync::Arc;
use std::time::Duration;

use super::concurrent_helper_draw_batch_tests::{
    A_BATCH_REACHES_THE_QUEUE_WITHIN, wait_for_the_batch_count_to_reach,
};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_held_back_by_a_test_fixture::GpuLetGoOnDrop;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateRequestNodeOutputPool;
use crate::core::test_support::rig_only_capability_skip::{
    RigOnlyCapability, skip_because_this_machine_lacks_naming_the_refusal,
};
use crate::host_rhi::HostTextureExt as _;
use crate::vulkan::rhi::HostVulkanTimelineSemaphore;

const SIDE: u32 = 64;
/// The bound on every wait of the engine on a batch's submission while the GPU
/// is held back, so a reader or a batch that waits on the GPU is seen refused
/// before the test lets the GPU go.
pub(super) const A_WAIT_RUNS_OUT_WHILE_HELD_BACK_AFTER: Duration = Duration::from_millis(200);

/// How long a reader is watched while the GPU stays held back, before the test
/// lets it go.
pub(super) const HELD_BACK_FOR: Duration = Duration::from_millis(100);

/// The pixel at the fragment's position of `source_image`.
const SAMPLED_INPUT_FRAGMENT_SLANG: &str = "\
[[vk::binding(0, 0)]] Sampler2D source_image;
float4 main(float4 fragment_position : SV_Position) : SV_Target {
    return source_image.Load(int3(int2(fragment_position.xy), 0));
}
";

/// A `SIDE`² color texture, which copies may read and fill, registered under `surface_id` with a completion
/// timeline of its own, so a batch writing it hands it off at its submit on
/// any device; returned held with the timeline.
pub(super) fn picture_whose_writes_signal(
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
                        | TextureUsages::COPY_SRC
                        | TextureUsages::COPY_DST,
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
            );
            Ok((picture, completion_timeline))
        })
        .expect("a picture whose writes signal a completion timeline")
}

/// A draw of the full-screen triangle of `kernel_id` into `target_surface_id`.
pub(super) fn drawing_into(
    request_id: &str,
    kernel_id: &str,
    target_surface_id: &str,
) -> DrawRequest {
    let mut run = make_run_req(request_id, kernel_id, target_surface_id);
    run.extent_width = SIDE;
    run.extent_height = SIDE;
    run
}

/// The red channel of every pixel of `texture`, read back through the engine's
/// CPU readback, which copies on the engine's queue and waits for its copy.
pub(super) fn red_of_every_pixel(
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
pub(super) fn kernels_drawing_frames(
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
    reading_the_picture.bindings = vec![DrawBindingUnderTest {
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
        .hold_the_next_pass_list_back_until(Arc::clone(&gate), 1);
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
/// GPU, not for the batch: its copy reaches the queue while the GPU is held and
/// has not completed by then, and once let go it reads frame 2 in every pixel.
#[test]
fn a_cpu_readback_of_a_picture_handed_off_at_its_submit_waits_for_the_gpu_and_reads_the_new_pixels()
{
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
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
    let readback = sandbox
        .escalate(|full| {
            full.create_texture_readback("picture-read-back", SIDE, SIDE, TextureFormat::Rgba8Unorm)
        })
        .expect("a readback of the picture");

    let gate = Arc::new(
        HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a host timeline"),
    );
    sandbox
        .host_inner()
        .hold_the_next_pass_list_back_until(Arc::clone(&gate), 1);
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
    let copy = readback
        .submit(
            picture.texture(),
            crate::core::rhi::TextureSourceLayout::ColorAttachment,
        )
        .expect("the readback's copy reaches the queue while the GPU is held back");
    let read_while_held = readback
        .try_read_copy(copy)
        .expect("the readback's copy is polled");
    gpu.let_go();
    let red_read: Vec<u8> = readback
        .wait_and_copy(copy, A_TEST_READBACK_WAITS_AT_MOST_NS)
        .expect("the readback's copy completes once the GPU is let go")
        .as_chunks::<4>()
        .0
        .iter()
        .map(|pixel| pixel[0])
        .collect();
    completion_timeline
        .wait(
            frame_2_value,
            A_BATCH_REACHES_THE_QUEUE_WITHIN.as_nanos() as u64,
        )
        .expect("the picture's completion timeline reaches frame 2's value once let go");

    assert!(
        read_while_held.is_none(),
        "the readback's copy completed while the GPU was held back from drawing what it reads"
    );
    let pixels_not_frame_2 = red_read.iter().filter(|&&red| red != 2).count();
    assert_eq!(
        pixels_not_frame_2,
        0,
        "{pixels_not_frame_2} of {} pixels read back are not frame 2 (first reads {})",
        SIDE * SIDE,
        red_read[0]
    );
}

/// A picture registered with a completion timeline and no GPU pool slot
/// descriptor naming its value, as a helper's one-off acquisition is, is
/// handed off at its submit: a batch drawing it is answered while the GPU is
/// held back from drawing it. Its reader is still ordered after the write: a
/// checkout, the way such a picture is read, is refused while the GPU is held
/// once the engine's wait for the picture's submitted writes runs out, and is
/// answered once it is let go, when a CPU readback reads the new frame.
#[test]
fn a_one_off_picture_is_handed_off_at_its_submit_and_its_checkout_waits_for_its_write() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let host_device = Arc::clone(&sandbox.host_inner().device().inner);
    let (picture, completion_timeline) = picture_whose_writes_signal(&sandbox, "a-one-off-picture");
    let registry = EscalateHandleRegistry::new();
    let frames = kernels_drawing_frames(&sandbox, &registry, &[1]);

    let gate = Arc::new(
        HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a host timeline"),
    );
    sandbox
        .host_inner()
        .hold_the_next_pass_list_back_until(Arc::clone(&gate), 1);
    let mut gpu = GpuLetGoOnDrop {
        host_device: &host_device,
        timeline: &gate,
        let_go: false,
    };
    let waits_before = sandbox.host_inner().counted_host_waits_on_gpu_work_count();
    let while_held_back = draw(
        &sandbox,
        &registry,
        drawing_into("frame-1", &frames[0], "a-one-off-picture"),
    );
    let waited_while_held_back =
        sandbox.host_inner().counted_host_waits_on_gpu_work_count() - waits_before;
    sandbox
        .host_inner()
        .wait_on_a_batchs_submission_at_most(Some(A_WAIT_RUNS_OUT_WHILE_HELD_BACK_AFTER));
    let checked_out_while_held_back = sandbox
        .host_inner()
        .wait_for_every_write_submitted_to_the_surface("a-one-off-picture");
    sandbox
        .host_inner()
        .wait_on_a_batchs_submission_at_most(None);
    gpu.let_go();
    let checked_out_once_let_go = sandbox
        .host_inner()
        .wait_for_every_write_submitted_to_the_surface("a-one-off-picture");

    assert!(
        matches!(while_held_back, EscalateResponse::Ok(_)),
        "the batch drawing a one-off picture was not answered at its submit: {while_held_back:?}"
    );
    assert_eq!(
        waited_while_held_back, 0,
        "the batch drawing a one-off picture waited on the GPU"
    );
    assert!(
        checked_out_while_held_back.is_err(),
        "a checkout of the one-off picture was answered while the GPU was held back from \
         drawing it: its reader would read the picture before it is drawn"
    );
    assert!(
        checked_out_once_let_go.is_ok(),
        "{checked_out_once_let_go:?}"
    );
    assert!(
        completion_timeline.current_value().expect("its value") >= 1,
        "the checkout was answered before the picture's write completed"
    );
    let pixels_not_frame_1 = red_of_every_pixel(&sandbox, picture.texture())
        .iter()
        .filter(|&&red| red != 1)
        .count();
    assert_eq!(
        pixels_not_frame_1, 0,
        "{pixels_not_frame_1} pixels read are not frame 1"
    );
}

/// Refuse `response` unless it is the refusal of a batch whose wait on the
/// GPU ran out while the GPU was held back: a batch that handed off at its
/// submit instead answers Ok, and `what_handing_off_did` says what that broke.
pub(super) fn assert_the_batch_waited_on_the_gpu_while_held_back(
    response: EscalateResponse,
    what_handing_off_did: &str,
) {
    match response {
        EscalateResponse::Err(refusal) => assert!(
            refusal.message.contains("for GPU work it depends on"),
            "the batch held back was refused for another reason: {}",
            refusal.message
        ),
        handed_off => panic!("{what_handing_off_did}: {handed_off:?}"),
    }
}

/// A viewer importing a frame for a display reads the frame's own pool slot
/// when it is a tiled DMA-BUF image, with nothing it can wait on. A batch
/// drawing the slot is held back on the GPU and hands it off at its submit:
/// the engine's answer naming the slot is refused once its wait for the slot's
/// writes runs out while the GPU is held, and names the slot once let go.
/// Skipped only on a device with no tiled DMA-BUF render-target modifier for
/// the slot's format.
#[test]
fn a_viewer_importing_a_frame_for_a_display_is_answered_once_the_gpu_has_drawn_it() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let host_device = Arc::clone(&sandbox.host_inner().device().inner);
    let tiled_render_target_modifiers: Vec<u64> =
        crate::vulkan::rhi::device::drm_modifier_probe::fourcc::drm_fourcc_for_texture_format(
            TextureFormat::Rgba8Unorm,
        )
        .filter(|_| host_device.supports_dma_buf_export())
        .map(|fourcc| {
            const DRM_FORMAT_MOD_LINEAR: u64 = 0;
            host_device
                .drm_modifier_table()
                .rt_modifiers(fourcc)
                .iter()
                .copied()
                .filter(|&modifier| modifier != DRM_FORMAT_MOD_LINEAR)
                .collect()
        })
        .unwrap_or_default();
    if tiled_render_target_modifiers.is_empty() {
        skip_because_this_machine_lacks_naming_the_refusal(
            RigOnlyCapability::DmaBufModifiers,
            format!(
                "{} exports no DMA-BUF render target of rgba8_unorm under a tiled modifier",
                host_device.name()
            ),
        );
        return;
    }
    let slot = sandbox
        .escalate(|full| {
            full.host_inner().acquire_render_target_dma_buf_image(
                SIDE,
                SIDE,
                TextureFormat::Rgba8Unorm,
            )
        })
        .expect("a DMA-BUF render target on a device stating tiled modifiers for it");
    assert!(
        slot.vulkan_inner()
            .is_a_dma_buf_image_with_a_tiled_drm_format_modifier(),
        "the render target is not tiled, though the device states tiled modifiers \
         {tiled_render_target_modifiers:?} for it"
    );
    let completion_timeline = Arc::new(
        HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a completion timeline"),
    );
    sandbox
        .escalate(|full| {
            full.register_texture_with_completion_timeline(
                "viewed-slot",
                slot.clone(),
                Some(Arc::clone(&completion_timeline)),
            );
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
        .hold_the_next_pass_list_back_until(Arc::clone(&gate), 1);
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
    let asking_the_engine = || {
        sandbox
            .host_inner()
            .surface_share_id_a_viewer_reads_the_frame_through(
                "viewed-slot#2",
                streamlib_surface_client::ViewedFrameReadBy::DisplayImport,
                None,
            )
    };
    sandbox
        .host_inner()
        .wait_on_a_batchs_submission_at_most(Some(A_WAIT_RUNS_OUT_WHILE_HELD_BACK_AFTER));
    let while_held_back = asking_the_engine();
    sandbox
        .host_inner()
        .wait_on_a_batchs_submission_at_most(None);
    gpu.let_go();
    let once_let_go = asking_the_engine();
    gpu.drain();

    let refusal = while_held_back.expect_err(
        "the viewer was handed the slot for a display while the GPU was held back from drawing \
         it: the display would show the frame before",
    );
    assert!(
        refusal.to_string().contains("did not complete within"),
        "the viewer held back was refused for another reason: {refusal}"
    );
    assert_eq!(
        once_let_go.expect("the viewer is answered once the GPU is let go"),
        "viewed-slot",
        "a display reads a tiled DMA-BUF slot itself"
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

/// A helper drawing over a picture beside a tensor storage buffer it acquired
/// and its draw reads, which another process may import.
pub(super) struct AHelperReadingATensor {
    pub(super) registry: Arc<EscalateHandleRegistry>,
    pub(super) tensor_surface_id: String,
    kernel_id: String,
    picture_surface_id: String,
}

impl AHelperReadingATensor {
    /// A helper that acquired a one-off tensor and registered a kernel reading
    /// it, drawing over `picture_surface_id`.
    pub(super) fn drawing_over(
        sandbox: &GpuContextLimitedAccess,
        picture_surface_id: &str,
    ) -> Self {
        Self::acquiring(sandbox, picture_surface_id, None)
    }

    /// As [`Self::drawing_over`], the tensor a frame of the node output pool
    /// `pool_key` instead.
    pub(super) fn drawing_over_a_frame_of_the_pool(
        sandbox: &GpuContextLimitedAccess,
        picture_surface_id: &str,
        pool_key: &str,
    ) -> Self {
        let node_output_pool = EscalateRequestNodeOutputPool {
            pool_key: pool_key.to_string(),
            rotation_depth: 1,
        };
        Self::acquiring(sandbox, picture_surface_id, Some(node_output_pool))
    }

    fn acquiring(
        sandbox: &GpuContextLimitedAccess,
        picture_surface_id: &str,
        node_output_pool: Option<EscalateRequestNodeOutputPool>,
    ) -> Self {
        let registry = EscalateHandleRegistry::new();
        let storage = answered(
            sandbox,
            &registry,
            EscalateRequest::AcquireStorageBuffer(EscalateRequestAcquireStorageBuffer {
                request_id: "acquire-tensor".to_string(),
                dtype: "int32".to_string(),
                shape: vec![4],
                node_output_pool,
            }),
        );
        let EscalateResponse::Ok(storage) = storage else {
            panic!("acquiring a tensor storage buffer failed: {storage:?}");
        };
        let kernel_id = register_graphics_kernel_or_panic(
            sandbox,
            &registry,
            register_from_slang("reading-a-tensor", STORAGE_BUFFER_READ_FRAGMENT_SLANG),
        )
        .handle_id;
        Self {
            registry,
            tensor_surface_id: storage.handle_id,
            kernel_id,
            picture_surface_id: picture_surface_id.to_string(),
        }
    }

    /// A draw over the picture reading the tensor.
    pub(super) fn drawing(&self, request_id: &str) -> DrawRequest {
        let mut drawing = drawing_into(request_id, &self.kernel_id, &self.picture_surface_id);
        drawing.bindings = vec![DrawBindingUnderTest {
            element: 0,
            kind: EscalateGraphicsBindingKind::StorageBuffer,
            name: "scores".to_string(),
            surface_uuid: self.tensor_surface_id.clone(),
        }];
        drawing
    }
}

/// A batch whose draw only reads a tensor storage buffer another process may
/// import, its shader declaring it a `StructuredBuffer`, is held back on the
/// GPU and still answered at its submit: nothing it hands its readers is new,
/// so it waits on the GPU for nothing, and a rewrite of the tensor waits for
/// it instead.
#[test]
fn a_batch_only_reading_a_storage_buffer_another_process_reads_is_handed_off_at_its_submit() {
    let sandbox = a_gpu_sandbox();
    let host_device = Arc::clone(&sandbox.host_inner().device().inner);
    let (_picture, _) = picture_whose_writes_signal(&sandbox, "picture-beside-a-tensor");
    let helper = AHelperReadingATensor::drawing_over(&sandbox, "picture-beside-a-tensor");

    let gate = Arc::new(
        HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a host timeline"),
    );
    sandbox
        .host_inner()
        .hold_the_next_pass_list_back_until(Arc::clone(&gate), 1);
    let mut gpu = GpuLetGoOnDrop {
        host_device: &host_device,
        timeline: &gate,
        let_go: false,
    };
    sandbox
        .host_inner()
        .wait_on_a_batchs_submission_at_most(Some(A_WAIT_RUNS_OUT_WHILE_HELD_BACK_AFTER));
    let waits_before = sandbox.host_inner().counted_host_waits_on_gpu_work_count();
    let while_held_back = draw(&sandbox, &helper.registry, helper.drawing("frame-1"));
    let waited_while_held_back =
        sandbox.host_inner().counted_host_waits_on_gpu_work_count() - waits_before;
    sandbox
        .host_inner()
        .wait_on_a_batchs_submission_at_most(None);
    gpu.let_go();
    gpu.drain();

    assert!(
        matches!(while_held_back, EscalateResponse::Ok(_)),
        "the batch only reading a tensor storage buffer was not answered at its submit: \
         {while_held_back:?}"
    );
    assert_eq!(
        waited_while_held_back, 0,
        "the batch only reading a tensor storage buffer waited on the GPU"
    );
}

/// A batch copying its picture into a pixel buffer, which carries no
/// completion value a reader in another process could wait on, waits on the
/// GPU before its reply, though the picture it draws carries a completion
/// timeline.
#[test]
fn a_batch_copying_into_a_pixel_buffer_is_handed_off_only_once_drawn() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let host_device = Arc::clone(&sandbox.host_inner().device().inner);
    let (_picture, _) = picture_whose_writes_signal(&sandbox, "picture-copied-out");
    let (pixel_buffer_frame_id, _pixel_buffer) = sandbox
        .host_inner()
        .acquire_pixel_buffer(SIDE, SIDE, PixelFormat::Rgba32)
        .expect("a pixel buffer the picture is copied into");
    let registry = EscalateHandleRegistry::new();
    let frames = kernels_drawing_frames(&sandbox, &registry, &[1]);
    let drawing_and_copying = |request_id: &str| {
        let mut batch = batch_under_test_of(
            request_id,
            vec![drawing_into(request_id, &frames[0], "picture-copied-out")],
        );
        {
            batch.copies_after_the_draws.push(CopyUnderTest {
                source_surface_id: "picture-copied-out".to_string(),
                destination_surface_id: pixel_buffer_frame_id.to_string(),
            });
        }
        let request = frame_program_of(batch);
        answered(&sandbox, &registry, request)
    };

    let gate = Arc::new(
        HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a host timeline"),
    );
    sandbox
        .host_inner()
        .hold_the_next_pass_list_back_until(Arc::clone(&gate), 1);
    let mut gpu = GpuLetGoOnDrop {
        host_device: &host_device,
        timeline: &gate,
        let_go: false,
    };
    sandbox
        .host_inner()
        .wait_on_a_batchs_submission_at_most(Some(A_WAIT_RUNS_OUT_WHILE_HELD_BACK_AFTER));
    let while_held_back = drawing_and_copying("frame-1");
    sandbox
        .host_inner()
        .wait_on_a_batchs_submission_at_most(None);
    gpu.let_go();
    gpu.drain();
    let once_let_go = drawing_and_copying("frame-1-again");

    assert_the_batch_waited_on_the_gpu_while_held_back(
        while_held_back,
        "the batch handed off a pixel buffer another process reads before the GPU copied into it",
    );
    assert!(
        matches!(once_let_go, EscalateResponse::Ok(_)),
        "{once_let_go:?}"
    );
}

/// A list of a copy alone into a pixel buffer, with no draw beside it, still
/// waits on the GPU before its reply: the pixel buffer carries no completion
/// value a reader in another process could wait on.
///
/// Mental-revert: hand a list holding no draw to its readers at its submit
/// whatever it copies into, and the copy held back is answered before the GPU
/// ran it.
#[test]
fn a_list_of_a_copy_alone_into_a_pixel_buffer_is_answered_only_once_copied() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let host_device = Arc::clone(&sandbox.host_inner().device().inner);
    let (_picture, _) = picture_whose_writes_signal(&sandbox, "picture-copied-alone");
    let (pixel_buffer_frame_id, _pixel_buffer) = sandbox
        .host_inner()
        .acquire_pixel_buffer(SIDE, SIDE, PixelFormat::Rgba32)
        .expect("a pixel buffer the picture is copied into");
    let registry = EscalateHandleRegistry::new();
    let frames = kernels_drawing_frames(&sandbox, &registry, &[1]);
    let copying = |request_id: &str, draws: Vec<DrawRequest>| {
        let mut batch = batch_under_test_of(request_id, draws);
        batch.copies_after_the_draws.push(CopyUnderTest {
            source_surface_id: "picture-copied-alone".to_string(),
            destination_surface_id: pixel_buffer_frame_id.to_string(),
        });
        answered(&sandbox, &registry, frame_program_of(batch))
    };
    let drawn_first = copying(
        "drawn-first",
        vec![drawing_into(
            "drawn-first",
            &frames[0],
            "picture-copied-alone",
        )],
    );
    assert!(
        matches!(drawn_first, EscalateResponse::Ok(_)),
        "{drawn_first:?}"
    );

    let gate = Arc::new(
        HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a host timeline"),
    );
    sandbox
        .host_inner()
        .hold_the_next_pass_list_back_until(Arc::clone(&gate), 1);
    let mut gpu = GpuLetGoOnDrop {
        host_device: &host_device,
        timeline: &gate,
        let_go: false,
    };
    sandbox
        .host_inner()
        .wait_on_a_batchs_submission_at_most(Some(A_WAIT_RUNS_OUT_WHILE_HELD_BACK_AFTER));
    let while_held_back = copying("copied-alone", Vec::new());
    sandbox
        .host_inner()
        .wait_on_a_batchs_submission_at_most(None);
    gpu.let_go();
    gpu.drain();

    assert_the_batch_waited_on_the_gpu_while_held_back(
        while_held_back,
        "the copy alone handed off a pixel buffer before the GPU copied into it",
    );
}

/// A pixel buffer is written through the CPU's own mapping, which waits for no
/// read of it the GPU has yet to run, so a list copying out of one is answered
/// only once the GPU has copied: the helper may write the next frame's pixels
/// into it as soon as the list is answered.
///
/// Mental-revert: hand a copy out of a pixel buffer into a picture with a
/// completion timeline to its readers at its submit, and the copy held back is
/// answered before the GPU read the pixel buffer.
#[test]
fn a_list_of_a_copy_alone_out_of_a_pixel_buffer_is_answered_only_once_copied() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let host_device = Arc::clone(&sandbox.host_inner().device().inner);
    let (_picture, _) = picture_whose_writes_signal(&sandbox, "picture-filled-from-the-cpu");
    let (pixel_buffer_frame_id, _pixel_buffer) = sandbox
        .host_inner()
        .acquire_pixel_buffer(SIDE, SIDE, PixelFormat::Rgba32)
        .expect("a pixel buffer the picture is filled from");
    let registry = EscalateHandleRegistry::new();
    let filling = |request_id: &str| {
        let mut batch = batch_under_test_of(request_id, Vec::new());
        batch.copies_after_the_draws.push(CopyUnderTest {
            source_surface_id: pixel_buffer_frame_id.to_string(),
            destination_surface_id: "picture-filled-from-the-cpu".to_string(),
        });
        answered(&sandbox, &registry, frame_program_of(batch))
    };

    let gate = Arc::new(
        HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a host timeline"),
    );
    sandbox
        .host_inner()
        .hold_the_next_pass_list_back_until(Arc::clone(&gate), 1);
    let mut gpu = GpuLetGoOnDrop {
        host_device: &host_device,
        timeline: &gate,
        let_go: false,
    };
    sandbox
        .host_inner()
        .wait_on_a_batchs_submission_at_most(Some(A_WAIT_RUNS_OUT_WHILE_HELD_BACK_AFTER));
    let while_held_back = filling("filled-from-the-cpu");
    sandbox
        .host_inner()
        .wait_on_a_batchs_submission_at_most(None);
    gpu.let_go();
    gpu.drain();

    assert_the_batch_waited_on_the_gpu_while_held_back(
        while_held_back,
        "the copy out of a pixel buffer was answered before the GPU read it",
    );
}
