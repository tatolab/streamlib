// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A frame larger than the GPU's H.264 encode takes is refused naming the
//! codec and both sizes, as is each of its size after it, and the frames of a
//! size the GPU does encode are encoded in one session around them.

#![cfg(any(target_os = "linux", target_os = "windows"))]

#[path = "support/pixel_buffer_published_by_its_producer.rs"]
mod pixel_buffer_published_by_its_producer;
#[path = "../../streamlib-engine/tests/support/rig_only_capability_skip.rs"]
mod rig_only_capability_skip;
#[path = "support/surface_share_service_path.rs"]
mod surface_share_service_path;

use std::sync::Arc;

use streamlib::sdk::context::SurfaceStore;
use streamlib::sdk::engine::host_rhi::HostVulkanDevice;
use streamlib::sdk::engine::linux_and_windows_surface_share::{
    SurfaceShareService, SurfaceShareState,
};
use streamlib_consumer_rhi::{
    H273ColorVui, OwnedVulkanVideoCodecDevice, VulkanVideoCodecDirection,
};

use pixel_buffer_published_by_its_producer::publish_an_rgba_pixel_buffer;
use rig_only_capability_skip::{RigOnlyCapability, skip_unless_this_machine_has};
use streamlib_owned_device_video_codec_nodes::VideoCodecNodeIdentity;
use streamlib_owned_device_video_codec_nodes::encoded_video_publication::EncodedFramesCollected;
use streamlib_owned_device_video_codec_nodes::video_encode_on_a_device::{
    VideoEncodeOnADevice, VideoFrameEncodeOutcome, VideoFrameToEncode,
};
use streamlib_owned_device_video_codec_nodes::video_encoder_settings::VideoEncoderSettings;
use surface_share_service_path::a_surface_share_service_path;

/// Wider than the widest picture H.264 has a level for.
const WIDER_THAN_ANY_GPU_ENCODES_H264: u32 = 16_896;
const HEIGHT: u32 = 256;
const WIDTH_EVERY_GPU_ENCODES: u32 = 256;

fn frame_over(slot: &str, width: u32) -> VideoFrameToEncode {
    VideoFrameToEncode {
        surface_id: slot.to_owned(),
        width,
        height: HEIGHT,
        timestamp_ns: 1_000_000_007,
        color_vui: H273ColorVui::default(),
        produce_done_value: 0,
    }
}

#[test]
fn an_encoder_goes_on_after_a_frame_larger_than_the_gpu_encodes() {
    let host_device = HostVulkanDevice::new().expect("a host Vulkan device");
    let encode_device = OwnedVulkanVideoCodecDevice::new_on_the_device_the_runtime_named(
        host_device.physical_device_uuid(),
        VulkanVideoCodecDirection::Encode,
    );
    if skip_unless_this_machine_has(RigOnlyCapability::VulkanVideo, encode_device.is_ok()) {
        return;
    }
    let encode_device = Arc::new(encode_device.expect("checked above"));

    let service_folder = tempfile::tempdir().expect("a directory for the service");
    let service_path = a_surface_share_service_path(&service_folder);
    let mut service = SurfaceShareService::new(SurfaceShareState::new(), service_path.clone());
    service.start().expect("the surface-share service starts");
    let producer = SurfaceStore::new(
        service_path.to_string_lossy().into_owned(),
        "a-too-wide-frames-producer".to_string(),
    );
    producer.connect().expect("the producer connects");
    for (slot, width) in [
        ("too-wide", WIDER_THAN_ANY_GPU_ENCODES_H264),
        ("encoded", WIDTH_EVERY_GPU_ENCODES),
    ] {
        publish_an_rgba_pixel_buffer(&producer, &host_device, slot, width, HEIGHT);
    }

    let mut session = VideoEncodeOnADevice::open(
        VideoCodecNodeIdentity::H264_ENCODER,
        VideoEncoderSettings::default(),
        encode_device,
        &service_path,
    )
    .expect("a session on the encode device");

    let too_wide = frame_over("too-wide", WIDER_THAN_ANY_GPU_ENCODES_H264);
    let refusal = session
        .encode(&too_wide, false)
        .the_frame_sent
        .expect("the frame has an outcome")
        .expect_err("the frame is too wide to encode");
    for named in [
        "a picture coded at 16896x256",
        "H.264 encode up to",
        "every 16896x256 frame is discarded",
    ] {
        assert!(refusal.contains(named), "{named:?} is not in {refusal:?}");
    }
    let refused_again = Some(Err(refusal));
    assert_eq!(
        session.encode(&too_wide, false).the_frame_sent,
        refused_again,
        "a later frame of that size gets the same refusal"
    );

    let encoded = frame_over("encoded", WIDTH_EVERY_GPU_ENCODES);
    let first_encoded = session.encode(&encoded, false);
    // Each answer carries the frames finished by then, this refusal's too.
    let refused_between = session.encode(&too_wide, false);
    let second_encoded = session.encode(&encoded, false);
    let collected = session.collect(EncodedFramesCollected::EveryFrameInFlight);

    assert_eq!(
        refused_between.the_frame_sent, refused_again,
        "the size stays refused once another is encoded"
    );
    assert_eq!(
        [
            &first_encoded.the_frame_sent,
            &second_encoded.the_frame_sent
        ],
        [&Some(Ok(VideoFrameEncodeOutcome::Submitted)); 2],
        "both frames of a size the GPU encodes are encoded"
    );
    let sessions_minted: Vec<bool> = [
        &first_encoded,
        &refused_between,
        &second_encoded,
        &collected,
    ]
    .into_iter()
    .flat_map(|answer| &answer.frames_encoded)
    .map(|frame| frame.minted_a_session)
    .collect();
    assert_eq!(
        sessions_minted,
        [true, false],
        "the refused frame between them leaves their session as it was"
    );
}
