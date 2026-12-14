// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;
use std::time::Duration;

use streamlib::sdk::context::{
    GpuPoolClaimTablesOfOnePool, GpuPoolSlotFrameDescriptorBody, SurfaceStore,
};
use streamlib::sdk::engine::host_rhi::{
    HostVulkanDevice, HostVulkanTexture, HostVulkanTimelineSemaphore,
};
use streamlib::sdk::engine::{HostSurfaceStoreExt as _, HostTextureExt as _};
use streamlib::sdk::rhi::{Texture, TextureDescriptor, TextureFormat, TextureUsages, VulkanLayout};

use crate::python_helper_process_pixel_exchange::HelperCheckedOutSurface;
use crate::python_surface_share_service_for_tests::SurfaceShareUnderTest;

const POOL_SLOT_KEY: &str = "frame-read-waits-slot";
/// The bound on the read's wait while the write it waits for is undone, so the
/// read is seen refused before the test does the write.
const A_READ_WAITS_AT_MOST_WHILE_UNDONE: Duration = Duration::from_millis(200);

/// A texture pool slot registered with its `produce_done` timeline, and a
/// frame of it whose descriptor names value 1, which no write has reached:
/// the helper's read of the frame, through its pool claim table, is refused
/// once its wait runs out while the write is undone, and returns once the
/// engine signals the value. Skipped, naming the capability, where the device says it exports
/// no timeline semaphore; any other failure fails.
#[test]
fn a_frame_read_through_its_claim_table_waits_for_the_write_its_descriptor_names() {
    let host_device = HostVulkanDevice::new().expect("a host Vulkan device");
    if !host_device.supports_semaphore_export() {
        println!(
            "hardware test skipped, needing timeline semaphore export: {} exports none",
            host_device.name()
        );
        return;
    }
    let descriptor = TextureDescriptor::new(64, 16, TextureFormat::Rgba8Unorm)
        .with_usage(TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_SRC);
    let texture = Texture::from_vulkan(
        HostVulkanTexture::new_opaque_fd_export(&host_device, &descriptor)
            .expect("an OPAQUE_FD texture"),
    );
    let produce_done = HostVulkanTimelineSemaphore::new_exportable(host_device.device(), 0)
        .expect("an exportable produce_done timeline");
    let consume_done = HostVulkanTimelineSemaphore::new_exportable(host_device.device(), 0)
        .expect("an exportable consume_done timeline");
    let share = SurfaceShareUnderTest::start("frame-read-waits");
    let engine_surface_store = SurfaceStore::new(
        share.socket_path.to_string_lossy().into_owned(),
        "engine:frame-read-waits-under-test".to_string(),
    );
    engine_surface_store
        .connect()
        .expect("the engine's store connects");
    engine_surface_store
        .register_texture(
            POOL_SLOT_KEY,
            &texture,
            Some(&produce_done),
            Some(&consume_done),
            VulkanLayout::UNDEFINED,
        )
        .expect("the engine registers the texture pool slot");
    let mut claim_tables_of_the_pool = GpuPoolClaimTablesOfOnePool::named("frame-read-waits");
    let row_lease = claim_tables_of_the_pool
        .lease_a_row_for_a_slot(
            share.check_out_leases().gpu_pool_claim_tables(),
            POOL_SLOT_KEY,
        )
        .expect("the pool leases its slot a row");
    row_lease.row().publish_generation(1);
    share.publish_frame_generation_over_a_registered_pool_slot(POOL_SLOT_KEY, 1);
    let exchange_client = share.exchange_client_labeled_importing_on(
        "frame-read-waits-under-test",
        Ok(host_device.physical_device_uuid()),
    );
    let read_claim = exchange_client
        .note_and_claim_the_pooled_gpu_frame_a_read_carries(GpuPoolSlotFrameDescriptorBody {
            pool: row_lease.table().pool_uuid(),
            slot: row_lease.row_index(),
            generation: 1,
            timeline_value: 1,
            image_layout: 0,
        })
        .expect("the frame fetches the pool's claim table");
    assert!(read_claim.is_some(), "the read claims its frame");

    exchange_client
        .read_waits_for_its_producers_write_at_most(Some(A_READ_WAITS_AT_MOST_WHILE_UNDONE));
    let read_while_undone =
        Arc::clone(&exchange_client).check_out_and_import(&format!("{POOL_SLOT_KEY}#1"));
    exchange_client.read_waits_for_its_producers_write_at_most(None);
    produce_done.signal_host(1).expect("the write is done");
    let read = Arc::clone(&exchange_client).check_out_and_import(&format!("{POOL_SLOT_KEY}#1"));

    let refusal = match read_while_undone {
        Ok(_) => panic!(
            "the helper read a frame whose write its descriptor names before the GPU had done it"
        ),
        Err(refusal) => refusal.to_string(),
    };
    assert!(
        refusal.contains("did not reach 1"),
        "the read while the write is undone was refused for another reason: {refusal}"
    );
    let read = read.expect("the read returns once the write is done");
    assert!(
        matches!(read, HelperCheckedOutSurface::Texture(_)),
        "a texture registration reads as a texture"
    );
}
