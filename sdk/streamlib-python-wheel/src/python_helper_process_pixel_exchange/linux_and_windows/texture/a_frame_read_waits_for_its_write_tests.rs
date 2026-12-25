// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;
use std::time::Duration;

use streamlib::sdk::context::{
    GpuPoolClaimTableRowLease, GpuPoolClaimTablesOfOnePool, GpuPoolSlotFrameDescriptorBody,
    SurfaceStore,
};
use streamlib::sdk::engine::host_rhi::{
    HostVulkanDevice, HostVulkanTexture, HostVulkanTimelineSemaphore,
};
use streamlib::sdk::engine::{HostSurfaceStoreExt as _, HostTextureExt as _};
use streamlib::sdk::rhi::{Texture, TextureDescriptor, TextureFormat, TextureUsages, VulkanLayout};

use crate::python_helper_process_pixel_exchange::release_once_the_interpreter_is_gone_tests::end_the_interpreter_of_this_tests_process;
use crate::python_helper_process_pixel_exchange::{
    HelperCheckedOutSurface, HelperProcessGpuExchangeClient,
};
use crate::python_surface_share_service_for_tests::SurfaceShareUnderTest;

const POOL_SLOT_KEY: &str = "frame-read-waits-slot";
/// The bound on the read's wait while the write it waits for is undone, so the
/// read is seen refused before the test does the write.
const A_READ_WAITS_AT_MOST_WHILE_UNDONE: Duration = Duration::from_millis(200);

/// A texture pool slot registered with its timelines, and a frame of it whose
/// descriptor names value 1 of `produce_done`, claimed by a helper's read.
/// Fields drop in declaration order: the helper's side first, the device last.
struct ATextureFrameAReadClaimed {
    exchange_client: Arc<HelperProcessGpuExchangeClient>,
    produce_done: HostVulkanTimelineSemaphore,
    consume_done: HostVulkanTimelineSemaphore,
    _row_lease: GpuPoolClaimTableRowLease,
    _claim_tables_of_the_pool: GpuPoolClaimTablesOfOnePool,
    _engine_surface_store: SurfaceStore,
    _share: SurfaceShareUnderTest,
    _texture: Texture,
    _host_device: Arc<HostVulkanDevice>,
}

/// The frame, its descriptor naming `image_layout`; `None`, naming the
/// capability, where the device says it exports no timeline semaphore. Any
/// other failure fails.
fn a_texture_frame_a_read_claimed(
    label: &str,
    image_layout: VulkanLayout,
) -> Option<ATextureFrameAReadClaimed> {
    let host_device = HostVulkanDevice::new().expect("a host Vulkan device");
    if !host_device.supports_semaphore_export() {
        println!(
            "hardware test skipped, needing timeline semaphore export: {} exports none",
            host_device.name()
        );
        return None;
    }
    let descriptor = TextureDescriptor::new(64, 16, TextureFormat::Rgba8Unorm)
        .with_usage(TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_SRC);
    let texture = Texture::from_vulkan(
        HostVulkanTexture::new_exported_as_an_opaque_handle(&host_device, &descriptor)
            .expect("an OPAQUE_FD texture"),
    );
    let produce_done = HostVulkanTimelineSemaphore::new_exportable(host_device.device(), 0)
        .expect("an exportable produce_done timeline");
    let consume_done = HostVulkanTimelineSemaphore::new_exportable(host_device.device(), 0)
        .expect("an exportable consume_done timeline");
    let share = SurfaceShareUnderTest::start(label);
    let engine_surface_store = SurfaceStore::new(
        share.service_path.to_string_lossy().into_owned(),
        format!("engine:{label}-under-test"),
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
    let mut claim_tables_of_the_pool = GpuPoolClaimTablesOfOnePool::named(label);
    let row_lease = claim_tables_of_the_pool
        .lease_a_row_for_a_slot(
            share.check_out_leases().gpu_pool_claim_tables(),
            POOL_SLOT_KEY,
        )
        .expect("the pool leases its slot a row");
    row_lease.row().publish_generation(1);
    share.publish_frame_generation_over_a_registered_pool_slot(POOL_SLOT_KEY, 1);
    let exchange_client = share.exchange_client_labeled_importing_on(
        &format!("{label}-under-test"),
        Ok(host_device.physical_device_uuid()),
    );
    let read_claim = exchange_client
        .note_and_claim_the_pooled_gpu_frame_a_read_carries(GpuPoolSlotFrameDescriptorBody {
            pool: row_lease.table().pool_uuid(),
            slot: row_lease.row_index(),
            generation: 1,
            timeline_value: 1,
            image_layout: image_layout.0,
        })
        .expect("the frame fetches the pool's claim table");
    assert!(read_claim.is_some(), "the read claims its frame");
    Some(ATextureFrameAReadClaimed {
        exchange_client,
        produce_done,
        consume_done,
        _row_lease: row_lease,
        _claim_tables_of_the_pool: claim_tables_of_the_pool,
        _engine_surface_store: engine_surface_store,
        _share: share,
        _texture: texture,
        _host_device: host_device,
    })
}

/// A frame of a texture pool slot whose descriptor names value 1, which no
/// write has reached: the helper's read of the frame, through its pool claim
/// table, is refused once its wait runs out while the write is undone, and
/// returns once the engine signals the value.
#[test]
fn a_frame_read_through_its_claim_table_waits_for_the_write_its_descriptor_names() {
    let Some(frame) = a_texture_frame_a_read_claimed("frame-read-waits", VulkanLayout::UNDEFINED)
    else {
        return;
    };
    let exchange_client = &frame.exchange_client;
    exchange_client
        .read_waits_for_its_producers_write_at_most(Some(A_READ_WAITS_AT_MOST_WHILE_UNDONE));
    let read_while_undone =
        Arc::clone(exchange_client).check_out_and_import(&format!("{POOL_SLOT_KEY}#1"));
    exchange_client.read_waits_for_its_producers_write_at_most(None);
    frame
        .produce_done
        .signal_host(1)
        .expect("the write is done");
    let read = Arc::clone(exchange_client).check_out_and_import(&format!("{POOL_SLOT_KEY}#1"));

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

/// A texture frame let go of once the interpreter is gone, as a DLPack
/// capsule's deleter at the process's exit does, still signals that its read is
/// done and hands the image back: a panic there would abort the process from
/// inside the deleter, and a signal left out would hold the slot.
#[test]
fn a_texture_let_go_of_once_the_interpreter_is_gone_still_signals_its_read_done() {
    let Some(frame) = a_texture_frame_a_read_claimed("texture-past-python", VulkanLayout::GENERAL)
    else {
        return;
    };
    frame
        .produce_done
        .signal_host(1)
        .expect("the write is done");
    let read = Arc::clone(&frame.exchange_client)
        .check_out_and_import(&format!("{POOL_SLOT_KEY}#1"))
        .expect("the frame reads");
    assert!(matches!(read, HelperCheckedOutSurface::Texture(_)));
    let read_done_before = frame
        .consume_done
        .current_value()
        .expect("a timeline value");
    end_the_interpreter_of_this_tests_process();

    drop(read);

    assert_eq!(
        frame
            .consume_done
            .current_value()
            .expect("a timeline value"),
        read_done_before + 1
    );
}
