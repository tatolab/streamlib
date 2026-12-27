// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A viewer of an `rgba16_float` port, on the real-stream viewer harness with the engine's own GPU
//! context serving its frames: the frame reaches it both ways a viewer reads one, as rows the CPU
//! reads and as the memory a display imports (DMA-BUF planes, or a Direct3D 11 texture on Windows), holding the half floats the node wrote.

use std::sync::Arc;

use serial_test::serial;
use streamlib_consumer_rhi::{ConsumerVulkanDevice, PixelFormat, TextureFormat};
#[cfg(target_os = "linux")]
use streamlib_consumer_rhi::{VulkanImageUsage, VulkanLayout};
use streamlib_gpu_frame_import_client::{GpuPoolFrameImporterOfAViewer, GpuPoolSlotOfAViewer};
use streamlib_ipc_types::{
    DataChannelPayloadDescriptor, GpuPoolSlotFrameDescriptorBody, ImageFrameDescriptorBody,
    ImageFrameH273Color, OutputPortViewerReader,
};
use streamlib_surface_client::ViewedFrameReadBy;

use super::tests::{ARunningCameraWithNoLinks, the_next_message_read};
use crate::core::context::TextureAccessLeft;
use crate::core::context::{GpuContext, GpuPoolClaimTablesOfOnePool};
use crate::core::rhi::{Texture, TextureDescriptor, TextureUsages};
#[cfg(target_os = "linux")]
use crate::core::test_support::rig_only_capability_skip::{
    RigOnlyCapability, skip_unless_this_machine_has,
};
#[cfg(target_os = "linux")]
use crate::host_rhi::HostTextureExt as _;
#[cfg(target_os = "linux")]
use crate::host_rhi::{VulkanAccess, VulkanStage};
use crate::iceoryx2::MessageGroupBoundary;
#[cfg(target_os = "linux")]
use crate::vulkan::rhi::{HostVulkanTexture, ImageCopyRegion};

const WIDTH: u32 = 32;
const HEIGHT: u32 = 8;
const BYTES_PER_PIXEL: usize = 8;
const FRAME_BYTES: usize = WIDTH as usize * HEIGHT as usize * BYTES_PER_PIXEL;
const POOL_SLOT_KEY: &str = "a-viewed-rgba16-float-pool-slot";

/// The usage a display's staging image is allocated with, as `VkImageUsageFlags`: transfer source
/// and destination, sampled and color attachment.
#[cfg(target_os = "linux")]
const A_DISPLAY_STAGINGS_IMAGE_USAGE: VulkanImageUsage =
    VulkanImageUsage(0x01 | 0x02 | 0x04 | 0x10);

/// One pixel's half floats, red to alpha: 0.25, 0.5, 2.0 (above display white, which a float
/// picture in a scene-linear space holds) and 1.0.
const HALF_FLOAT_PIXEL: [u16; 4] = [0x3400, 0x3800, 0x4000, 0x3C00];

fn half_float_pixel_bytes() -> [u8; BYTES_PER_PIXEL] {
    let mut bytes = [0u8; BYTES_PER_PIXEL];
    for (channel, half) in HALF_FLOAT_PIXEL.iter().enumerate() {
        bytes[channel * 2..channel * 2 + 2].copy_from_slice(&half.to_le_bytes());
    }
    bytes
}

fn assert_every_pixel_holds_the_half_floats(bytes: &[u8], read_by: &str) {
    assert_eq!(
        bytes.len(),
        FRAME_BYTES,
        "{read_by}: the frame's rows are tightly packed"
    );
    let expected = half_float_pixel_bytes();
    let (pixels, _) = bytes.as_chunks::<BYTES_PER_PIXEL>();
    for (pixel_index, pixel) in pixels.iter().enumerate() {
        assert_eq!(
            *pixel, expected,
            "{read_by}: pixel {pixel_index} holds other half floats"
        );
    }
}

/// An `rgba16_float` render target as a node's output pool slot is, registered under
/// [`POOL_SLOT_KEY`] and holding [`HALF_FLOAT_PIXEL`] in every pixel.
fn an_rgba16_float_output_frame(gpu: &GpuContext) -> Texture {
    let texture = gpu
        .device()
        .create_texture_exported_as_an_opaque_handle(
            &TextureDescriptor::new(WIDTH, HEIGHT, TextureFormat::Rgba16Float).with_usage(
                TextureUsages::RENDER_ATTACHMENT
                    | TextureUsages::TEXTURE_BINDING
                    | TextureUsages::COPY_SRC
                    | TextureUsages::COPY_DST,
            ),
        )
        .expect("the node's rgba16_float output texture");
    gpu.register_texture_left_as(
        POOL_SLOT_KEY,
        texture.clone(),
        TextureAccessLeft::never_written(),
    );
    let (_, upload_source) = gpu
        .acquire_pixel_buffer(WIDTH, HEIGHT, PixelFormat::Rgba16Float)
        .expect("the frame's upload source");
    let pixel = half_float_pixel_bytes();
    let upload_bytes = pixel.repeat(WIDTH as usize * HEIGHT as usize);
    let base_address = upload_source.plane_base_address(0);
    assert!(!base_address.is_null(), "the upload source is host-mapped");
    assert!(upload_source.plane_size(0) as usize >= upload_bytes.len());
    // SAFETY: the upload source is a live host mapping at least `upload_bytes.len()` long.
    unsafe {
        std::ptr::copy_nonoverlapping(upload_bytes.as_ptr(), base_address, upload_bytes.len())
    };
    gpu.copy_pixel_buffer_to_texture(&upload_source, &texture, POOL_SLOT_KEY, WIDTH, HEIGHT)
        .expect("the node writes its frame");
    texture
}

/// The texture a display makes of the DMA-BUF planes the viewer was handed, imported here on the
/// engine's device in the display's place, read back as tightly packed rows.
#[cfg(target_os = "linux")]
fn the_rows_a_display_imports_from(gpu: &GpuContext, pool_slot: &GpuPoolSlotOfAViewer) -> Vec<u8> {
    let planes = pool_slot
        .dma_buf_planes()
        .expect("a display's frame crosses as DMA-BUF planes");
    assert_eq!(planes.len(), 1, "an rgba16_float frame is one plane");
    let modifier = pool_slot
        .dma_buf_drm_format_modifier()
        .expect("DMA-BUF planes state their modifier");
    assert_ne!(
        modifier, 0,
        "a display's frame carries a tiled modifier, never LINEAR"
    );
    let plane = &planes[0];
    let imported = HostVulkanTexture::import_dma_buf_with_drm_format_modifier(
        &gpu.device().inner,
        vec![
            plane
                .fd
                .try_clone_to_owned()
                .expect("duplicate the plane fd"),
        ],
        &[plane.offset],
        &[plane.stride],
        modifier,
        WIDTH,
        HEIGHT,
        TextureFormat::Rgba16Float,
        plane.offset + plane.size,
        A_DISPLAY_STAGINGS_IMAGE_USAGE,
    )
    .expect("a display imports the frame's planes");
    let imported = Texture::from_vulkan(imported);
    let byte_size = FRAME_BYTES as u64;
    let host_readback = gpu
        .acquire_storage_buffer(
            &crate::core::rhi::TensorStorageBufferLayout::of_bytes(byte_size)
                .expect("a non-zero frame"),
        )
        .expect("a host-visible readback");
    let mut recorder = gpu
        .create_command_recorder("rgba16_float_viewer_test_display_readback")
        .expect("a readback recorder");
    recorder.begin().expect("begin the readback");
    recorder
        .record_image_read_as_transfer_source(&imported, VulkanLayout::UNDEFINED, |recorder| {
            recorder.record_copy_image_to_buffer(
                &imported,
                VulkanLayout::TRANSFER_SRC_OPTIMAL,
                &host_readback,
                ImageCopyRegion::tightly_packed(WIDTH, HEIGHT),
            )
        })
        .expect("copy the imported frame into the readback");
    recorder
        .record_buffer_barrier(
            &host_readback,
            VulkanStage::ALL_TRANSFER,
            VulkanStage::HOST,
            VulkanAccess::TRANSFER_WRITE,
            VulkanAccess::HOST_READ,
        )
        .expect("the readback's host-read barrier");
    recorder.submit_and_wait().expect("submit the readback");
    let mapped = host_readback.mapped_ptr();
    assert!(!mapped.is_null(), "the readback is host-mapped");
    // SAFETY: the readback is a live host mapping of `byte_size` bytes the copy just retired into.
    unsafe { std::slice::from_raw_parts(mapped, byte_size as usize) }.to_vec()
}

/// The rows a window reads of the shared Direct3D 11 texture the viewer was handed.
#[cfg(target_os = "windows")]
fn the_rows_a_display_imports_from(gpu: &GpuContext, pool_slot: &GpuPoolSlotOfAViewer) -> Vec<u8> {
    use std::os::windows::io::AsRawHandle as _;

    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R16G16B16A16_FLOAT;

    use crate::core::test_support::a_program_that_opens_shared_d3d11_textures::AProgramThatOpensSharedTextures;

    let (texture_handle, exporting_device_uuid) = pool_slot
        .d3d11_texture_and_its_device_uuid()
        .expect("a display's frame crosses as a Direct3D 11 texture");
    assert_eq!(
        exporting_device_uuid,
        gpu.device().inner.physical_device_uuid(),
        "the texture names the graphics card a window must run on"
    );
    let (format, rows) =
        AProgramThatOpensSharedTextures::start_on_the_graphics_card_of(&gpu.device().inner)
            .read(HANDLE(texture_handle.as_raw_handle()), BYTES_PER_PIXEL);
    assert_eq!(format, DXGI_FORMAT_R16G16B16A16_FLOAT);
    rows
}

/// A viewer opened on an `rgba16_float` output reads its frame by CPU, as Studio does under X11,
/// and by display import, as Studio's shared texture does under Wayland and on Windows, each holding
/// the half floats the node wrote. On Linux it needs a Vulkan device that exports DMA-BUF images
/// with a tiled modifier; it skips where none comes up.
#[test]
#[serial]
fn a_viewer_of_an_rgba16_float_output_reads_its_frames_by_cpu_and_by_display_import() {
    let camera = ARunningCameraWithNoLinks::load();
    let engine_resources = Arc::clone(camera.project.engine_resources_shared_by_every_project());
    let gpu = match engine_resources.gpu_context_view_for_a_starting_project(|gpu| Ok(gpu.clone()))
    {
        Ok(gpu) => gpu,
        Err(unavailable) => {
            println!("skipping: no engine GPU context ({unavailable})");
            return;
        }
    };
    if crate::core::test_support::skipped_for_want_of_memory_export(&gpu) {
        return;
    }
    #[cfg(target_os = "linux")]
    if skip_unless_this_machine_has(
        RigOnlyCapability::DmaBufModifiers,
        gpu.device().inner.supports_dma_buf_export(),
    ) {
        return;
    }
    let _output_frame = an_rgba16_float_output_frame(&gpu);
    let mut claim_tables_of_the_pool = GpuPoolClaimTablesOfOnePool::named("a-viewed-float-pool");
    let row_lease = claim_tables_of_the_pool
        .lease_a_row_for_a_slot(
            engine_resources
                .surface_check_out_leases
                .gpu_pool_claim_tables(),
            POOL_SLOT_KEY,
        )
        .expect("the pool leases its slot a row");
    row_lease.row().publish_generation(1);
    engine_resources
        .surface_check_out_leases
        .publish_frame_generation(POOL_SLOT_KEY, 1)
        .expect("the lease table takes the frame");

    let viewer = camera.open_a_viewer("out1").unwrap();
    let hand_off = viewer.hand_off().clone();
    let surface_share_address = hand_off
        .surface_share_address
        .clone()
        .expect("every viewer is handed the surface-sharing service's address");
    let mut reader = OutputPortViewerReader::subscribe(
        &hand_off.iceoryx2_domain_root,
        &hand_off.channel_service_name,
        &hand_off.wake_service_name,
        "an-rgba16-float-viewer",
        hand_off.viewer_reads,
    )
    .unwrap();
    camera
        .camera_output
        .write_bytes_described_by(
            "out1",
            &[],
            1,
            MessageGroupBoundary::StartsGroup,
            DataChannelPayloadDescriptor::image_frame(ImageFrameDescriptorBody {
                slot: GpuPoolSlotFrameDescriptorBody {
                    pool: row_lease.table().pool_uuid(),
                    slot: row_lease.row_index(),
                    generation: 1,
                    timeline_value: 0,
                    image_layout: 0,
                },
                width: WIDTH,
                height: HEIGHT,
                format: TextureFormat::Rgba16Float as u32,
                color: ImageFrameH273Color::UNSPECIFIED,
                color_space: 0,
            }),
        )
        .expect("the node writes the frame");
    let message = the_next_message_read(&mut reader);
    let frame = ImageFrameDescriptorBody::from_descriptor_body(&message.payload_descriptor.body);

    let cpu_reader = GpuPoolFrameImporterOfAViewer::new(
        surface_share_address.clone(),
        ViewedFrameReadBy::CpuRead,
    );
    let held_for_the_cpu = cpu_reader
        .hold_the_frame(frame.slot)
        .expect("a CPU-reading viewer holds the rgba16_float frame");
    let cpu_pool_slot = held_for_the_cpu.pool_slot();
    assert_eq!(cpu_pool_slot.format_wire_name(), "rgba16_float");
    assert_eq!(
        cpu_pool_slot.bytes_per_row(),
        u64::from(WIDTH) * BYTES_PER_PIXEL as u64
    );
    let viewer_device = Arc::new(
        ConsumerVulkanDevice::new_on_the_device_the_runtime_named(
            cpu_pool_slot
                .opaque_handle_exporting_device_uuid()
                .expect("a CPU read's memory names its exporting device"),
        )
        .expect("the viewer opens the exporting device"),
    );
    assert_every_pixel_holds_the_half_floats(
        cpu_pool_slot
            .bytes_for_a_cpu_read(&viewer_device)
            .expect("the viewer reads the frame's rows"),
        "the CPU read",
    );

    let display_reader =
        GpuPoolFrameImporterOfAViewer::new(surface_share_address, ViewedFrameReadBy::DisplayImport);
    let held_for_the_display = display_reader
        .hold_the_frame(frame.slot)
        .expect("a display-importing viewer holds the rgba16_float frame");
    let display_pool_slot = held_for_the_display.pool_slot();
    assert_eq!(display_pool_slot.format_wire_name(), "rgba16_float");
    assert_every_pixel_holds_the_half_floats(
        &the_rows_a_display_imports_from(&gpu, display_pool_slot),
        "the display import",
    );

    drop(held_for_the_cpu);
    drop(held_for_the_display);
    assert!(!row_lease.row().is_claimed());
}
