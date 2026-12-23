// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The encoder hands a frame to the GPU before the write the frame names is
//! done, the GPU waits for that write, and the frame's encode is read back
//! once it has; what its caller lets go of right after handing it over lives
//! until the GPU is done with it; the value an Image frame names reaches the
//! frame it is sent.

#![cfg(target_os = "linux")]

#[path = "../../streamlib-engine/tests/support/rig_only_capability_skip.rs"]
mod rig_only_capability_skip;

use std::mem::ManuallyDrop;
use std::os::fd::{FromRawFd as _, OwnedFd};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use streamlib::sdk::engine::host_rhi::{
    HostVulkanBuffer, HostVulkanDevice, HostVulkanTexture, HostVulkanTimelineSemaphore,
};
use streamlib::sdk::rhi::{TextureDescriptor, TextureUsages};
use streamlib_consumer_rhi::{
    ConsumerVulkanBuffer, ConsumerVulkanDevice, ConsumerVulkanTexture,
    ConsumerVulkanTimelineSemaphore, OwnedVulkanVideoCodecDevice, TextureFormat, VulkanLayout,
    VulkanTextureLike as _, VulkanVideoCodecDirection,
};
use streamlib_vulkan_video::{
    Codec, KeptUntilTheGpuIsDoneWithIt, Preset, RgbaPixelBufferProducedInAnotherProcess,
    RgbaPixelBufferVideoEncoder, RgbaTextureProducedInAnotherProcess, SimpleEncoder,
    SimpleEncoderConfig, VideoError, VulkanVideoCodecDevice,
};
use tatolab_module_sdk::module_host_payload_descriptor::IMAGE_FRAME_GPU_POOL_SLOT_TIMELINE_VALUE_OFFSET;
use tatolab_module_sdk::module_host_table_abi::{
    MODULE_HOST_TABLE_PAYLOAD_DESCRIPTOR_BODY_BYTES,
    MODULE_HOST_TABLE_PAYLOAD_KIND_GPU_POOL_SLOT_FRAME,
};
use tatolab_module_sdk::{
    ModuleHostImageFrame, ModuleHostImageFrameH273Color, ModuleHostTablePayloadDescriptor,
};

use rig_only_capability_skip::{RigOnlyCapability, skip_unless_this_machine_has};
use streamlib_owned_device_video_codec_nodes::image_frame_on_the_video_port::ImageFrameStatedByItsMessage;
use streamlib_owned_device_video_codec_nodes::video_encode_on_a_device::VideoFrameToEncode;

const SIDE: u32 = 256;
const SURFACE_ID: &str = "pool:0#1";
/// How long the engine's write is held undone after the frame is handed over.
const UNDONE_FOR: Duration = Duration::from_millis(1500);
/// Longer than handing a frame over takes, far shorter than [`UNDONE_FOR`].
const HANDED_OVER_WITHIN: Duration = Duration::from_millis(500);
/// The longest a test polls for the GPU to let go of what it held.
const LONGEST_THE_GPU_TAKES_TO_LET_GO: Duration = Duration::from_secs(10);
const TIMESTAMP_NS: i64 = 1_000_000_007;
/// The layout the engine publishes a texture it wrote for sampling in.
const THE_LAYOUT_THE_ENGINE_PUBLISHED: VulkanLayout = VulkanLayout::SHADER_READ_ONLY_OPTIMAL;

/// An engine texture and its `produce_done` timeline, both imported onto
/// the owned encode device as the encoder imports them from a check-out, and
/// an encoder on that device. Its fields drop in order: the encoder and every
/// import before what the engine made them of.
struct AnEngineTextureOnTheEncodeDevice {
    encoder: SimpleEncoder,
    imports: Option<ImportsOfTheEngineTexture>,
    encode_device: Arc<OwnedVulkanVideoCodecDevice>,
    produce_done: HostVulkanTimelineSemaphore,
    exported: HostVulkanTexture,
    host_device: Arc<HostVulkanDevice>,
}

/// The test's own references to the imports, which it may let go of.
struct ImportsOfTheEngineTexture {
    texture: Arc<ConsumerVulkanTexture>,
    produce_done: Arc<ConsumerVulkanTimelineSemaphore>,
}

impl AnEngineTextureOnTheEncodeDevice {
    /// The frame over the texture that names `produce_done_value`.
    fn frame_naming(&self, produce_done_value: u64) -> RgbaTextureProducedInAnotherProcess {
        let imports = self.imports.as_ref().expect("the imports are held");
        RgbaTextureProducedInAnotherProcess {
            texture: Arc::clone(&imports.texture),
            published_layout: THE_LAYOUT_THE_ENGINE_PUBLISHED,
            produce_done: Some(Arc::clone(&imports.produce_done)),
            produce_done_value,
            check_out: None,
        }
    }
}

/// Stands in for what holds a frame's surface checked out, holding what the
/// GPU reads once the engine's first write is done. Let go of before that, it
/// says so and leaks what it holds, so a test sees an early release without
/// the GPU reading what was destroyed; let go of after, it drops what it holds
/// once the encode device is idle.
struct CheckOutLeakedIfLetGoOfEarly {
    held: ManuallyDrop<Vec<KeptUntilTheGpuIsDoneWithIt>>,
    the_write: ManuallyDrop<Arc<ConsumerVulkanTimelineSemaphore>>,
    encode_device: Arc<OwnedVulkanVideoCodecDevice>,
    was_let_go_of_early: Arc<AtomicBool>,
}

impl CheckOutLeakedIfLetGoOfEarly {
    /// The check-out, and whether it was let go of early.
    fn holding(
        held: Vec<KeptUntilTheGpuIsDoneWithIt>,
        on_the_device: &AnEngineTextureOnTheEncodeDevice,
    ) -> (Arc<Self>, Arc<AtomicBool>) {
        let imports = on_the_device
            .imports
            .as_ref()
            .expect("the imports are held");
        let was_let_go_of_early = Arc::new(AtomicBool::new(false));
        let check_out = Arc::new(Self {
            held: ManuallyDrop::new(held),
            the_write: ManuallyDrop::new(Arc::clone(&imports.produce_done)),
            encode_device: Arc::clone(&on_the_device.encode_device),
            was_let_go_of_early: Arc::clone(&was_let_go_of_early),
        });
        (check_out, was_let_go_of_early)
    }
}

impl Drop for CheckOutLeakedIfLetGoOfEarly {
    fn drop(&mut self) {
        if !self.the_write.current_value().is_ok_and(|value| value >= 1) {
            self.was_let_go_of_early.store(true, Ordering::SeqCst);
            return;
        }
        if VulkanVideoCodecDevice::wait_idle(&*self.encode_device).is_ok() {
            // SAFETY: each is dropped here only, and never used after.
            unsafe {
                ManuallyDrop::drop(&mut self.held);
                ManuallyDrop::drop(&mut self.the_write);
            }
        }
    }
}

/// An H.264 encoder of `side` x `side` pictures on `encode_device`.
fn h264_encoder_on(encode_device: &Arc<OwnedVulkanVideoCodecDevice>, side: u32) -> SimpleEncoder {
    let codec_device: Arc<dyn VulkanVideoCodecDevice> = encode_device.clone();
    SimpleEncoder::new(
        codec_device,
        SimpleEncoderConfig {
            width: side,
            height: side,
            fps: 30,
            codec: Codec::H264,
            preset: Preset::Medium,
            streaming: true,
            idr_interval_secs: 1,
            prepend_header_to_idr: Some(true),
            ..SimpleEncoderConfig::default()
        },
    )
    .expect("an encode session on the owned device")
}

/// `exported` imported onto `consumer_device`.
fn the_texture_imported_onto(
    consumer_device: &Arc<ConsumerVulkanDevice>,
    exported: &HostVulkanTexture,
) -> ConsumerVulkanTexture {
    ConsumerVulkanTexture::from_opaque_fd(
        consumer_device,
        exported
            .export_opaque_fd_memory()
            .expect("the texture's OPAQUE_FD"),
        SIDE,
        SIDE,
        exported.format(),
        exported.vk_image_usage_flags().bits(),
        exported.vma_allocation_size(),
        exported
            .vma_allocation_memory_type_index()
            .expect("the texture states its memory type index"),
    )
    .expect("the texture imports onto the device")
}

/// An engine buffer holding one `SIDE` x `SIDE` RGBA8 frame, and its import
/// onto the encode device.
fn an_engine_pixel_buffer_on_the_encode_device(
    on_the_device: &AnEngineTextureOnTheEncodeDevice,
) -> (HostVulkanBuffer, Arc<ConsumerVulkanBuffer>) {
    let byte_size = u64::from(SIDE) * u64::from(SIDE) * 4;
    let exported = HostVulkanBuffer::new_opaque_fd_export(&on_the_device.host_device, byte_size)
        .expect("an OPAQUE_FD buffer");
    // SAFETY: the export hands this test a fresh fd it alone owns.
    let exported_fd = unsafe {
        OwnedFd::from_raw_fd(
            exported
                .export_opaque_fd_memory()
                .expect("the buffer's OPAQUE_FD"),
        )
    };
    let pixel_buffer = ConsumerVulkanBuffer::from_opaque_fd(
        on_the_device.encode_device.consumer_vulkan_device(),
        exported_fd,
        byte_size,
    )
    .expect("the buffer imports onto the encode device");
    (exported, Arc::new(pixel_buffer))
}

/// Another owned encode device on the GPU of `on_the_device`, and an encoder
/// there of pictures larger than any source these tests make: a source of the
/// first device it did not see as such it refuses as too small, before the GPU
/// has any work.
fn an_encoder_on_another_device(
    on_the_device: &AnEngineTextureOnTheEncodeDevice,
) -> (Arc<OwnedVulkanVideoCodecDevice>, SimpleEncoder) {
    let another_device = Arc::new(
        OwnedVulkanVideoCodecDevice::new_on_the_device_the_runtime_named(
            on_the_device.host_device.physical_device_uuid(),
            VulkanVideoCodecDirection::Encode,
        )
        .expect("another owned encode device"),
    );
    let encoder = h264_encoder_on(&another_device, SIDE * 2);
    (another_device, encoder)
}

/// Move `exported`, just made, into the layout its frames say it was published
/// in, and release it to the encode device.
fn leave_the_texture_in_the_layout_it_is_published_in(
    host_device: &Arc<HostVulkanDevice>,
    exported: &HostVulkanTexture,
) {
    let image = exported.image().expect("the texture's image");
    HostVulkanTexture::transition_to_general(host_device, image)
        .expect("the texture leaves UNDEFINED");
    host_device
        .release_to_foreign(
            image,
            VulkanLayout::GENERAL.as_vk(),
            THE_LAYOUT_THE_ENGINE_PUBLISHED.as_vk(),
        )
        .expect("the texture is released in the layout it is published in");
}

/// `None`, with the skip line printed, where the engine's device exports no
/// timeline semaphore or its GPU has no Vulkan Video encode.
fn an_engine_texture_on_the_encode_device() -> Option<AnEngineTextureOnTheEncodeDevice> {
    let host_device = HostVulkanDevice::new().expect("a host Vulkan device");
    if skip_unless_this_machine_has(
        RigOnlyCapability::TimelineSemaphoreExport,
        host_device.supports_semaphore_export(),
    ) {
        return None;
    }
    let encode_device = OwnedVulkanVideoCodecDevice::new_on_the_device_the_runtime_named(
        host_device.physical_device_uuid(),
        VulkanVideoCodecDirection::Encode,
    );
    if skip_unless_this_machine_has(RigOnlyCapability::VulkanVideo, encode_device.is_ok()) {
        return None;
    }
    let encode_device = Arc::new(encode_device.expect("checked above"));
    let consumer_device = encode_device.consumer_vulkan_device();
    let exported = HostVulkanTexture::new_opaque_fd_export(
        &host_device,
        &TextureDescriptor::new(SIDE, SIDE, TextureFormat::Rgba8Unorm)
            .with_usage(TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_SRC),
    )
    .expect("an OPAQUE_FD texture");
    leave_the_texture_in_the_layout_it_is_published_in(&host_device, &exported);
    let texture = the_texture_imported_onto(consumer_device, &exported);
    let produce_done = HostVulkanTimelineSemaphore::new_exportable(host_device.device(), 0)
        .expect("an exportable produce_done timeline");
    // SAFETY: the export hands this test a fresh fd it alone owns.
    let produce_done_fd = unsafe {
        OwnedFd::from_raw_fd(
            produce_done
                .export_opaque_fd()
                .expect("the produce_done timeline's fd"),
        )
    };
    let imported_produce_done =
        ConsumerVulkanTimelineSemaphore::from_imported_owned_fd(consumer_device, produce_done_fd)
            .expect("the timeline imports onto the encode device");
    Some(AnEngineTextureOnTheEncodeDevice {
        encoder: h264_encoder_on(&encode_device, SIDE),
        imports: Some(ImportsOfTheEngineTexture {
            texture: Arc::new(texture),
            produce_done: Arc::new(imported_produce_done),
        }),
        encode_device,
        produce_done,
        exported,
        host_device,
    })
}

/// Fails the test once nothing the GPU may still read is destroyed: the
/// engine's write is signaled, the encoder drains, and a fixture the GPU still
/// holds after the encoder's bounded wait is left alive rather than dropped.
fn fail_once_the_gpu_lets_the_fixture_go(
    mut on_the_device: AnEngineTextureOnTheEncodeDevice,
    why: String,
) -> ! {
    let signaled = on_the_device.produce_done.signal_host(1);
    let _ = on_the_device.encoder.wait_for_every_encode_in_flight();
    if signaled.is_err()
        || !on_the_device
            .encoder
            .the_gpu_is_done_with_every_submission()
    {
        std::mem::forget(on_the_device);
        panic!(
            "{why} (the GPU still held the fixture, so it was left alive; signaling the write: {signaled:?})"
        );
    }
    panic!("{why}");
}

/// A frame naming a produce_done value the engine has not reached yet is
/// handed to the GPU without the encoder's thread waiting for it: the hand-over
/// returns while the write is undone, nothing is read back while it stays
/// undone, and the frame's keyframe, with its timestamp, is read back once
/// the engine signals the value.
#[test]
fn the_encoder_hands_a_frame_over_before_the_write_it_names_is_done_and_reads_it_back_after() {
    let Some(mut on_the_device) = an_engine_texture_on_the_encode_device() else {
        return;
    };
    let handing_over = Instant::now();
    let frame = on_the_device.frame_naming(1);
    let handed = on_the_device
        .encoder
        .submit_rgba_texture_produced_in_another_process(frame, Some(TIMESTAMP_NS));
    let (submission, layout_left_in) = match handed {
        Ok(handed) => handed,
        Err(refused) => fail_once_the_gpu_lets_the_fixture_go(
            on_the_device,
            format!("the frame is handed to the GPU: {refused:?}"),
        ),
    };
    let handed_over_in = handing_over.elapsed();
    std::thread::sleep(UNDONE_FOR.saturating_sub(handed_over_in));
    let read_back_while_undone = on_the_device.encoder.take_the_finished_encodes();
    if let Err(not_signaled) = on_the_device.produce_done.signal_host(1) {
        fail_once_the_gpu_lets_the_fixture_go(
            on_the_device,
            format!("the write is done: {not_signaled:?}"),
        );
    }
    let finished = on_the_device.encoder.wait_for_every_encode_in_flight();
    if on_the_device.encoder.frames_in_flight() != 0 {
        fail_once_the_gpu_lets_the_fixture_go(
            on_the_device,
            format!("the GPU let the frame go once its write was done: {finished:?}"),
        );
    }

    assert!(
        handed_over_in < HANDED_OVER_WITHIN,
        "handing the frame over took {handed_over_in:?} — the encoder's thread waited for a \
         write the GPU should wait for"
    );
    assert!(
        read_back_while_undone.is_empty(),
        "a frame was read back before the write it reads was done"
    );
    assert_eq!(
        layout_left_in, THE_LAYOUT_THE_ENGINE_PUBLISHED,
        "the encode leaves a texture published in the layout it samples in as it was"
    );
    assert_eq!(finished.len(), 1);
    assert_eq!(finished[0].submission, submission);
    let packet = finished[0]
        .outcome
        .as_ref()
        .expect("the frame encodes once its write is done");
    assert!(packet.is_keyframe, "a session's first frame is a keyframe");
    assert_eq!(packet.timestamp_ns, Some(TIMESTAMP_NS));
}

/// A frame naming a value for a texture imported with no produce_done
/// timeline is refused by name, before anything reaches the GPU.
#[test]
fn a_frame_naming_a_value_with_no_timeline_to_wait_on_is_refused() {
    let Some(mut on_the_device) = an_engine_texture_on_the_encode_device() else {
        return;
    };
    let frame = RgbaTextureProducedInAnotherProcess {
        produce_done: None,
        ..on_the_device.frame_naming(3)
    };
    let refusal = on_the_device
        .encoder
        .submit_rgba_texture_produced_in_another_process(frame, Some(TIMESTAMP_NS))
        .expect_err("a value with no timeline to wait on is refused");
    assert!(
        matches!(
            &refusal.why,
            VideoError::Configuration(why) if why.contains("no produce_done timeline")
        ) && refusal.still_read_by_the_gpu.is_none(),
        "{refusal}"
    );
    assert_eq!(on_the_device.encoder.frames_in_flight(), 0);
}

/// A texture, its produce_done timeline and what holds its surface checked
/// out, only the encoder keeping them after the submit, live until the GPU is
/// done with the frame, and no longer.
#[test]
fn what_a_texture_frame_reads_lives_until_the_gpu_is_done_with_it() {
    let Some(mut on_the_device) = an_engine_texture_on_the_encode_device() else {
        return;
    };
    let mut frame = on_the_device.frame_naming(1);
    let produce_done = Arc::clone(frame.produce_done.as_ref().expect("the frame's timeline"));
    let (check_out, was_let_go_of_early) = CheckOutLeakedIfLetGoOfEarly::holding(
        vec![frame.texture.clone(), produce_done.clone()],
        &on_the_device,
    );
    let (texture_left, produce_done_left) = (
        Arc::downgrade(&frame.texture),
        Arc::downgrade(&produce_done),
    );
    drop(produce_done);
    frame.check_out = Some(check_out);
    on_the_device.imports = None;
    let handed = on_the_device
        .encoder
        .submit_rgba_texture_produced_in_another_process(frame, Some(TIMESTAMP_NS));
    if handed.is_err() || on_the_device.produce_done.signal_host(1).is_err() {
        fail_once_the_gpu_lets_the_fixture_go(
            on_the_device,
            format!("the frame is handed to the GPU and its write done: {handed:?}"),
        );
    }
    let finished = on_the_device.encoder.wait_for_every_encode_in_flight();

    assert!(
        !was_let_go_of_early.load(Ordering::SeqCst),
        "what the frame reads was let go of before the GPU read it"
    );
    assert_eq!(finished.len(), 1);
    assert!(finished[0].outcome.is_ok(), "{:?}", finished[0].outcome);
    assert_eq!(
        [
            texture_left.strong_count(),
            produce_done_left.strong_count()
        ],
        [0, 0],
        "the texture and its timeline are destroyed once the frame is done"
    );
}

/// A pixel buffer whose copy stalls, and what holds its surface checked out,
/// only the encoder keeping them, live until the copy lands, and no longer.
#[test]
fn what_a_stalled_pixel_buffer_copy_reads_lives_until_the_copy_lands() {
    let Some(mut on_the_device) = an_engine_texture_on_the_encode_device() else {
        return;
    };
    let (_exported, pixel_buffer) = an_engine_pixel_buffer_on_the_encode_device(&on_the_device);
    let mut pixel_buffer_encoder =
        RgbaPixelBufferVideoEncoder::new(h264_encoder_on(&on_the_device.encode_device, SIDE));
    // The texture's conversion waits on the shared compute queue for a write
    // not yet done, and the copy waits behind it.
    let frame = on_the_device.frame_naming(1);
    let holding_the_queue = on_the_device
        .encoder
        .submit_rgba_texture_produced_in_another_process(frame, Some(TIMESTAMP_NS));
    let (check_out, was_let_go_of_early) =
        CheckOutLeakedIfLetGoOfEarly::holding(vec![pixel_buffer.clone()], &on_the_device);
    let pixel_buffer_left = Arc::downgrade(&pixel_buffer);
    let submitted = pixel_buffer_encoder.submit_rgba_pixel_buffer(
        RgbaPixelBufferProducedInAnotherProcess {
            pixel_buffer,
            bytes_per_row: u64::from(SIDE) * 4,
            width: SIDE,
            height: SIDE,
            check_out: Some(check_out),
        },
        TIMESTAMP_NS,
    );
    if holding_the_queue.is_err() || on_the_device.produce_done.signal_host(1).is_err() {
        fail_once_the_gpu_lets_the_fixture_go(
            on_the_device,
            format!("the frame holding the queue is handed over: {holding_the_queue:?}"),
        );
    }
    let polling_since = Instant::now();
    while pixel_buffer_encoder.the_last_pixel_buffer_copy_is_still_on_the_gpu()
        && polling_since.elapsed() < LONGEST_THE_GPU_TAKES_TO_LET_GO
    {
        std::thread::sleep(Duration::from_millis(5));
    }
    pixel_buffer_encoder.let_go_of_the_pixel_buffer_once_its_copy_landed();
    let _ = on_the_device.encoder.wait_for_every_encode_in_flight();

    assert!(
        matches!(submitted, Err(VideoError::PixelBufferCopyStalled { .. })),
        "the copy is reported stalled: {submitted:?}"
    );
    assert!(
        !was_let_go_of_early.load(Ordering::SeqCst),
        "what the copy reads was let go of before the GPU read it"
    );
    assert_eq!(
        pixel_buffer_left.strong_count(),
        0,
        "the pixel buffer is destroyed once the copy landed"
    );
}

/// An engine texture of `format` made for `usage`, imported onto the encode
/// device.
fn an_engine_texture_made_for(
    on_the_device: &AnEngineTextureOnTheEncodeDevice,
    format: TextureFormat,
    usage: TextureUsages,
) -> (HostVulkanTexture, Arc<ConsumerVulkanTexture>) {
    let exported = HostVulkanTexture::new_opaque_fd_export(
        &on_the_device.host_device,
        &TextureDescriptor::new(SIDE, SIDE, format).with_usage(usage),
    )
    .expect("an OPAQUE_FD texture");
    let imported = the_texture_imported_onto(
        on_the_device.encode_device.consumer_vulkan_device(),
        &exported,
    );
    (exported, Arc::new(imported))
}

/// Hand `frame` to an encoder on its device whose pictures are larger than the
/// frame's texture, so one it did not refuse for `named` it refuses as too
/// small, before the GPU has any work.
fn assert_the_frame_is_refused_naming(
    on_the_device: &AnEngineTextureOnTheEncodeDevice,
    frame: RgbaTextureProducedInAnotherProcess,
    named: &str,
) {
    let mut encoder = h264_encoder_on(&on_the_device.encode_device, SIDE * 2);
    let refusal = encoder
        .submit_rgba_texture_produced_in_another_process(frame, Some(TIMESTAMP_NS))
        .expect_err("the conversion cannot read the texture");
    assert!(
        matches!(&refusal.why, VideoError::Configuration(why) if why.contains(named))
            && refusal.still_read_by_the_gpu.is_none(),
        "{named}: {refusal:?}"
    );
    assert_eq!(encoder.frames_in_flight(), 0);
}

#[test]
fn a_texture_of_a_format_the_conversion_does_not_read_is_refused() {
    let Some(on_the_device) = an_engine_texture_on_the_encode_device() else {
        return;
    };
    let (_exported, texture) = an_engine_texture_made_for(
        &on_the_device,
        TextureFormat::Rgba16Float,
        TextureUsages::TEXTURE_BINDING,
    );
    let frame = RgbaTextureProducedInAnotherProcess {
        texture,
        ..on_the_device.frame_naming(0)
    };
    assert_the_frame_is_refused_naming(&on_the_device, frame, "rgba16_float");
}

#[test]
fn a_texture_made_without_sampled_usage_is_refused() {
    let Some(on_the_device) = an_engine_texture_on_the_encode_device() else {
        return;
    };
    let (_exported, texture) = an_engine_texture_made_for(
        &on_the_device,
        TextureFormat::Bgra8Unorm,
        TextureUsages::COPY_SRC,
    );
    let frame = RgbaTextureProducedInAnotherProcess {
        texture,
        ..on_the_device.frame_naming(0)
    };
    assert_the_frame_is_refused_naming(&on_the_device, frame, "without SAMPLED usage");
}

#[test]
fn a_texture_published_in_a_layout_no_producer_leaves_it_in_is_refused() {
    let Some(on_the_device) = an_engine_texture_on_the_encode_device() else {
        return;
    };
    for (published_layout, named) in [
        (VulkanLayout(12345), "published in layout 12345"),
        (VulkanLayout::UNDEFINED, "UNDEFINED"),
    ] {
        let frame = RgbaTextureProducedInAnotherProcess {
            published_layout,
            ..on_the_device.frame_naming(0)
        };
        assert_the_frame_is_refused_naming(&on_the_device, frame, named);
    }
}

#[test]
fn a_texture_of_another_device_is_refused() {
    let Some(on_the_device) = an_engine_texture_on_the_encode_device() else {
        return;
    };
    let (_another_device, mut encoder) = an_encoder_on_another_device(&on_the_device);
    let refusal = encoder
        .submit_rgba_texture_produced_in_another_process(
            on_the_device.frame_naming(0),
            Some(TIMESTAMP_NS),
        )
        .expect_err("a texture of another device means nothing to the encoder");
    assert!(
        matches!(
            &refusal.why,
            VideoError::Configuration(why) if why.contains("the texture is on another Vulkan device")
        ),
        "{refusal:?}"
    );
    assert!(refusal.still_read_by_the_gpu.is_none(), "{refusal:?}");
}

#[test]
fn a_timeline_of_another_device_is_refused() {
    let Some(on_the_device) = an_engine_texture_on_the_encode_device() else {
        return;
    };
    let (another_device, mut encoder) = an_encoder_on_another_device(&on_the_device);
    let frame = RgbaTextureProducedInAnotherProcess {
        texture: Arc::new(the_texture_imported_onto(
            another_device.consumer_vulkan_device(),
            &on_the_device.exported,
        )),
        ..on_the_device.frame_naming(1)
    };
    let refusal = encoder
        .submit_rgba_texture_produced_in_another_process(frame, Some(TIMESTAMP_NS))
        .expect_err("a timeline of another device means nothing to the encoder");
    assert!(
        matches!(
            &refusal.why,
            VideoError::Configuration(why)
                if why.contains("the produce_done timeline is on another Vulkan device")
        ),
        "{refusal:?}"
    );
    assert!(refusal.still_read_by_the_gpu.is_none(), "{refusal:?}");
}

#[test]
fn a_pixel_buffer_of_another_device_is_refused() {
    let Some(on_the_device) = an_engine_texture_on_the_encode_device() else {
        return;
    };
    let (_exported, pixel_buffer) = an_engine_pixel_buffer_on_the_encode_device(&on_the_device);
    let (_another_device, encoder) = an_encoder_on_another_device(&on_the_device);
    let refusal = RgbaPixelBufferVideoEncoder::new(encoder)
        .submit_rgba_pixel_buffer(
            RgbaPixelBufferProducedInAnotherProcess {
                pixel_buffer,
                bytes_per_row: u64::from(SIDE) * 4,
                width: SIDE,
                height: SIDE,
                check_out: None,
            },
            TIMESTAMP_NS,
        )
        .expect_err("a pixel buffer of another device means nothing to the encoder");
    assert!(
        matches!(
            &refusal,
            VideoError::Configuration(why)
                if why.contains("the pixel buffer is on another Vulkan device")
        ),
        "{refusal:?}"
    );
}

/// The value an Image frame's descriptor names for its write reaches the frame
/// the encoder is sent.
#[test]
fn the_completion_value_an_image_frame_names_reaches_the_frame_to_encode() {
    let mut slot_body = [0u8; MODULE_HOST_TABLE_PAYLOAD_DESCRIPTOR_BODY_BYTES];
    slot_body[IMAGE_FRAME_GPU_POOL_SLOT_TIMELINE_VALUE_OFFSET..][..8]
        .copy_from_slice(&41u64.to_le_bytes());
    let payload_descriptor = ModuleHostImageFrame {
        width: SIDE,
        height: SIDE,
        texture_format: ModuleHostImageFrame::texture_format_of_the_wire_name("rgba8_unorm")
            .expect("rgba8_unorm"),
        color: ModuleHostImageFrameH273Color {
            primaries: 1,
            transfer: 1,
            matrix: 1,
            range: 1,
        },
        color_space: tatolab_module_sdk::color_space_names::color_space_of_name("sRGB - Display")
            .expect("sRGB is named")
            .id,
    }
    .payload_descriptor_in_the_slot(&ModuleHostTablePayloadDescriptor {
        kind: MODULE_HOST_TABLE_PAYLOAD_KIND_GPU_POOL_SLOT_FRAME,
        body: slot_body,
    })
    .expect("an Image frame in the slot");

    let stated = ImageFrameStatedByItsMessage::of_the_payload_descriptor(&payload_descriptor, 7)
        .expect("an Image frame the encoder reads");
    let to_encode = VideoFrameToEncode::of_the_frame_stated(SURFACE_ID, &stated);

    assert_eq!(
        (to_encode.produce_done_value, to_encode.timestamp_ns),
        (41, 7)
    );
}
