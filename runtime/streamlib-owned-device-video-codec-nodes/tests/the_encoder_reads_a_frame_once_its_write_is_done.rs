// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The encoder reaches a frame's texture only once the GPU has done the write
//! the frame names, and the value an Image frame names reaches the frame it is
//! sent.

#![cfg(target_os = "linux")]

#[path = "../../streamlib-engine/tests/support/rig_only_capability_skip.rs"]
mod rig_only_capability_skip;

use std::os::fd::{FromRawFd as _, OwnedFd};
use std::sync::Arc;
use std::time::{Duration, Instant};

use streamlib::sdk::engine::host_rhi::{
    HostVulkanDevice, HostVulkanTexture, HostVulkanTimelineSemaphore,
};
use streamlib::sdk::rhi::{TextureDescriptor, TextureUsages};
use streamlib_consumer_rhi::{
    ConsumerVulkanDevice, ConsumerVulkanTexture, ConsumerVulkanTimelineSemaphore, TextureFormat,
    VulkanTextureLike as _,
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
use streamlib_owned_device_video_codec_nodes::texture_imported_onto_the_encode_device::{
    TextureImportedOntoTheEncodeDevice, TexturesImportedOntoTheEncodeDevice,
    wait_for_the_write_a_frame_names,
};
use streamlib_owned_device_video_codec_nodes::video_encode_on_a_device::VideoFrameToEncode;

const SIDE: u32 = 64;
const SURFACE_ID: &str = "pool:0#1";
/// How long the test watches the encoder's read while the write it waits for
/// is still undone.
const UNDONE_FOR: Duration = Duration::from_millis(100);

fn a_frame_naming(produce_done_value: u64) -> VideoFrameToEncode {
    VideoFrameToEncode {
        surface_id: SURFACE_ID.to_string(),
        width: SIDE,
        height: SIDE,
        timestamp_ns: 0,
        color_vui: Default::default(),
        produce_done_value,
    }
}

/// An engine texture and its `produce_done` timeline, both imported onto a
/// device of the encoder's own as the encoder imports them from a checkout.
/// Its fields drop in order, every import before what the engine made it of.
struct AnEngineTextureImportedOntoTheEncodeDevice {
    textures: TexturesImportedOntoTheEncodeDevice,
    produce_done: HostVulkanTimelineSemaphore,
    _exported: HostVulkanTexture,
    _host_device: Arc<HostVulkanDevice>,
}

/// `None`, with the skip line printed, where the engine's device says it
/// exports no timeline semaphore.
fn an_engine_texture_imported_onto_the_encode_device()
-> Option<AnEngineTextureImportedOntoTheEncodeDevice> {
    let host_device = HostVulkanDevice::new().expect("a host Vulkan device");
    if skip_unless_this_machine_has(
        RigOnlyCapability::TimelineSemaphoreExport,
        host_device.supports_semaphore_export(),
    ) {
        return None;
    }
    let consumer_device = Arc::new(
        ConsumerVulkanDevice::new_on_the_device_the_runtime_named(
            host_device.physical_device_uuid(),
        )
        .expect("a consumer device on the host's GPU"),
    );
    let exported = HostVulkanTexture::new_opaque_fd_export(
        &host_device,
        &TextureDescriptor::new(SIDE, SIDE, TextureFormat::Rgba8Unorm)
            .with_usage(TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_SRC),
    )
    .expect("an OPAQUE_FD texture");
    let texture = ConsumerVulkanTexture::from_opaque_fd(
        &consumer_device,
        exported
            .export_opaque_fd_memory()
            .expect("the texture's OPAQUE_FD"),
        SIDE,
        SIDE,
        TextureFormat::Rgba8Unorm,
        exported.vk_image_usage_flags().bits(),
        exported.vma_allocation_size(),
        exported
            .vma_allocation_memory_type_index()
            .expect("the texture states its memory type index"),
    )
    .expect("the texture imports onto the encoder's device");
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
        ConsumerVulkanTimelineSemaphore::from_imported_owned_fd(&consumer_device, produce_done_fd)
            .expect("the timeline imports onto the encoder's device");
    let mut textures = TexturesImportedOntoTheEncodeDevice::default();
    textures.keep(
        SURFACE_ID,
        TextureImportedOntoTheEncodeDevice {
            texture,
            produce_done: Some(imported_produce_done),
        },
    );
    Some(AnEngineTextureImportedOntoTheEncodeDevice {
        textures,
        produce_done,
        _exported: exported,
        _host_device: host_device,
    })
}

/// A frame naming a produce_done value the engine has not reached yet is
/// handed to the encoder's read, the acquire and the encode after it, only
/// once it has: the read is still waiting while the write is undone, and
/// answers the frame's texture once the engine signals the value.
#[test]
fn the_encoder_reaches_a_frames_texture_only_once_the_write_it_names_is_done() {
    let Some(imported) = an_engine_texture_imported_onto_the_encode_device() else {
        return;
    };
    let frame = a_frame_naming(1);
    let (reached_while_undone, reached) = std::thread::scope(|scope| {
        let reading = scope.spawn(|| {
            imported
                .textures
                .texture_once_its_write_is_done("Encoder", &frame)
                .map(|texture| texture.image())
        });
        let undone_since = Instant::now();
        while !reading.is_finished() && undone_since.elapsed() < UNDONE_FOR {
            std::thread::sleep(Duration::from_millis(5));
        }
        let reached_while_undone = reading.is_finished();
        imported
            .produce_done
            .signal_host(1)
            .expect("the write is done");
        (
            reached_while_undone,
            reading.join().expect("the read's thread"),
        )
    });

    assert!(
        !reached_while_undone,
        "the encoder reached a frame's texture before the write the frame names was done"
    );
    reached.expect("the read answers the texture once the write is done");
}

/// A frame naming no value waits on nothing, and one naming a value for a
/// surface checked out with no produce_done timeline is refused by name.
#[test]
fn a_frame_naming_a_value_with_no_timeline_to_wait_on_is_refused() {
    wait_for_the_write_a_frame_names(None, "Encoder", &a_frame_naming(0))
        .expect("a frame naming no value waits on nothing");
    let refusal = wait_for_the_write_a_frame_names(None, "Encoder", &a_frame_naming(3))
        .expect_err("a value with no timeline to wait on is refused");
    assert!(refusal.contains("no produce_done timeline"), "{refusal}");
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
