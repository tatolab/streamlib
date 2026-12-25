// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! An encode session torn down while the GPU still holds its frames: their
//! producers' slots stay checked out for as long as the GPU may read them, and
//! come back once it is done, each texture's layout published first.

#![cfg(any(target_os = "linux", target_os = "windows"))]

#[path = "support/engine_texture_published_in_a_layout.rs"]
mod engine_texture_published_in_a_layout;
#[path = "../../streamlib-engine/tests/support/rig_only_capability_skip.rs"]
mod rig_only_capability_skip;

use std::sync::Arc;
use std::time::{Duration, Instant};

use streamlib::sdk::context::SurfaceStore;
use streamlib::sdk::engine::host_rhi::{
    HostVulkanBuffer, HostVulkanDevice, HostVulkanTexture, HostVulkanTimelineSemaphore,
};
use streamlib::sdk::engine::linux_and_windows_surface_share::{
    SurfaceShareService, SurfaceShareState,
};
use streamlib::sdk::engine::{HostSurfaceStoreExt as _, HostTextureExt as _};
use streamlib::sdk::rhi::{PixelBuffer, PixelFormat, Texture, TextureDescriptor, TextureUsages};
use streamlib_consumer_rhi::{
    H273ColorVui, OwnedVulkanVideoCodecDevice, TextureFormat, VulkanLayout,
    VulkanVideoCodecDirection,
};

use engine_texture_published_in_a_layout::leave_the_texture_in_the_layout_it_is_published_in;
use rig_only_capability_skip::{RigOnlyCapability, skip_unless_this_machine_has};
use streamlib_owned_device_video_codec_nodes::VideoCodecNodeIdentity;
use streamlib_owned_device_video_codec_nodes::video_encode_on_a_device::{
    VideoEncodeOnADevice, VideoFrameEncodeOutcome, VideoFrameToEncode,
};
use streamlib_owned_device_video_codec_nodes::video_encoder_settings::VideoEncoderSettings;

const SIDE: u32 = 256;
const TEXTURE_SLOT: &str = "a-stalled-texture";
const PIXEL_BUFFER_SLOT: &str = "a-stalled-pixel-buffer";
/// A layout the encoder does not sample in, so it leaves the texture in
/// another, which is still to be published when its frame completes.
const THE_LAYOUT_THE_ENGINE_PUBLISHED: VulkanLayout = VulkanLayout::TRANSFER_SRC_OPTIMAL;
/// Many times as long as the reaper takes to read every teardown it holds.
const LONG_ENOUGH_FOR_THE_REAPER_TO_READ_IT: Duration = Duration::from_millis(500);
/// The longest the test waits for the slots once the GPU can finish.
const LONGEST_THE_SLOTS_TAKE_TO_COME_BACK: Duration = Duration::from_secs(10);

fn frame_over(surface_id: &str, produce_done_value: u64) -> VideoFrameToEncode {
    VideoFrameToEncode {
        surface_id: surface_id.to_owned(),
        width: SIDE,
        height: SIDE,
        timestamp_ns: 1_000_000_007,
        color_vui: H273ColorVui::default(),
        produce_done_value,
    }
}

/// The texture's frame waits on the GPU for a write not yet done, and the copy
/// of the pixel buffer's frame waits behind it on the same queue, so the
/// session tears down with both slots checked out for the GPU.
#[test]
fn a_stalled_teardown_gives_its_producers_their_slots_back_once_the_gpu_is_done() {
    let host_device = HostVulkanDevice::new().expect("a host Vulkan device");
    if skip_unless_this_machine_has(
        RigOnlyCapability::TimelineSemaphoreExport,
        host_device.supports_semaphore_export(),
    ) {
        return;
    }
    let encode_device = OwnedVulkanVideoCodecDevice::new_on_the_device_the_runtime_named(
        host_device.physical_device_uuid(),
        VulkanVideoCodecDirection::Encode,
    );
    if skip_unless_this_machine_has(RigOnlyCapability::VulkanVideo, encode_device.is_ok()) {
        return;
    }
    let encode_device = Arc::new(encode_device.expect("checked above"));

    let socket_directory = tempfile::tempdir().expect("a directory for the socket");
    let socket_path = socket_directory.path().join("s.sock");
    let surface_share = SurfaceShareState::new();
    let check_out_leases = Arc::clone(surface_share.check_out_leases());
    let mut service = SurfaceShareService::new(surface_share, socket_path.clone());
    service.start().expect("the surface-share service starts");
    let producer = SurfaceStore::new(
        socket_path.to_string_lossy().into_owned(),
        "a-stalled-teardowns-producer".to_string(),
    );
    producer.connect().expect("the producer connects");

    let produce_done = HostVulkanTimelineSemaphore::new_exportable(host_device.device(), 0)
        .expect("an exportable produce_done timeline");
    let texture = HostVulkanTexture::new_exported_as_an_opaque_handle(
        &host_device,
        &TextureDescriptor::new(SIDE, SIDE, TextureFormat::Rgba8Unorm)
            .with_usage(TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_SRC),
    )
    .expect("an OPAQUE_FD texture");
    leave_the_texture_in_the_layout_it_is_published_in(
        &host_device,
        &texture,
        THE_LAYOUT_THE_ENGINE_PUBLISHED,
    );
    let texture = Texture::from_vulkan(texture);
    producer
        .register_texture(
            TEXTURE_SLOT,
            &texture,
            Some(&produce_done),
            None,
            THE_LAYOUT_THE_ENGINE_PUBLISHED,
        )
        .expect("the texture is published");
    let pixel_buffer = PixelBuffer::from_host_vulkan_buffer(
        Arc::new(
            HostVulkanBuffer::new_exported_as_an_opaque_handle(
                &host_device,
                u64::from(SIDE) * u64::from(SIDE) * 4,
            )
            .expect("an OPAQUE_FD buffer"),
        ),
        SIDE,
        SIDE,
        4,
        PixelFormat::Rgba32,
    );
    producer
        .register_pixel_buffer_with_timeline(PIXEL_BUFFER_SLOT, &pixel_buffer, None, None)
        .expect("the pixel buffer is published");

    let mut session = VideoEncodeOnADevice::open(
        VideoCodecNodeIdentity::H264_ENCODER,
        VideoEncoderSettings::default(),
        Arc::clone(&encode_device),
        &socket_path,
    )
    .expect("a session on the encode device");
    let texture_frame = session.encode(&frame_over(TEXTURE_SLOT, 1), false);
    let pixel_buffer_frame = session.encode(&frame_over(PIXEL_BUFFER_SLOT, 0), false);
    drop(session);

    std::thread::sleep(LONG_ENOUGH_FOR_THE_REAPER_TO_READ_IT);
    let check_outs = |slot: &str| check_out_leases.outstanding_check_out_count(slot);
    let while_the_gpu_holds_them = (check_outs(TEXTURE_SLOT), check_outs(PIXEL_BUFFER_SLOT));
    let layout_while_the_gpu_holds_it =
        check_out_leases.take_image_layout_a_check_out_holder_released_in(TEXTURE_SLOT);
    // Let the GPU finish before anything can fail the test.
    produce_done.signal_host(1).expect("the write is done");
    let the_slots_came_back = check_out_leases.wait_until_no_check_out_lease_names_any_of(
        &[TEXTURE_SLOT.to_owned(), PIXEL_BUFFER_SLOT.to_owned()],
        LONGEST_THE_SLOTS_TAKE_TO_COME_BACK,
    );
    // The imports and the encoder go too, and the reaper is done with them
    // before the test ends.
    let waiting_since = Instant::now();
    while Arc::strong_count(&encode_device) > 1
        && waiting_since.elapsed() < LONGEST_THE_SLOTS_TAKE_TO_COME_BACK
    {
        std::thread::sleep(Duration::from_millis(5));
    }

    assert_eq!(
        texture_frame.the_frame_sent,
        Some(Ok(VideoFrameEncodeOutcome::Submitted)),
        "the texture's frame is on the GPU, waiting for its write"
    );
    assert!(
        matches!(&pixel_buffer_frame.the_frame_sent, Some(Err(_)))
            && pixel_buffer_frame.frames_in_flight == 2,
        "the pixel buffer's copy stalled behind it: {pixel_buffer_frame:?}"
    );
    assert_eq!(
        (
            while_the_gpu_holds_them.0.expect("the leases read"),
            while_the_gpu_holds_them.1.expect("the leases read"),
        ),
        (1, 1),
        "both slots stay checked out while the GPU may read them"
    );
    assert_eq!(
        layout_while_the_gpu_holds_it.expect("the layout reads"),
        None,
        "no layout is published before the GPU left the texture in it"
    );
    assert!(
        the_slots_came_back.expect("the leases read"),
        "both producers get their slots back once the GPU is done"
    );
    assert_eq!(
        check_out_leases
            .take_image_layout_a_check_out_holder_released_in(TEXTURE_SLOT)
            .expect("the layout reads"),
        Some(VulkanLayout::SHADER_READ_ONLY_OPTIMAL.0),
        "the layout the encode left the texture in is published before its check-out ends"
    );
    assert_eq!(
        Arc::strong_count(&encode_device),
        1,
        "the encoder and every import are destroyed"
    );
}
