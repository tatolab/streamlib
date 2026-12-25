// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Exporting buffers as opaque handles, and importing a host-cached export at its stated memory type.

use super::*;

use std::sync::Arc;

/// A host-cached export lands on a HOST_CACHED memory type, or the
/// device has no cached exportable type and the pool is absent —
/// there is no third outcome, and in particular no refusal.
///
/// Mental-revert: point `new_exported_as_an_opaque_handle_host_cached` at
/// `opaque_handle_buffer_pool()` and the flags assertion fails on a rig
/// whose cached type differs from its write-combined one. Verified.
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_host_cached_export_is_cached_or_the_device_has_no_cached_exportable_type() {
    let device = match HostVulkanDevice::new() {
        Ok(d) => d,
        Err(_) => {
            println!("Skipping - no Vulkan device available");
            return;
        }
    };
    if device.opaque_handle_buffer_pool().is_none() {
        println!("Skipping - OPAQUE_FD buffer pool unavailable on this driver");
        return;
    }

    const SIZE: u64 = 128 * 128 * 4;
    let buffer = HostVulkanBuffer::new_exported_as_an_opaque_handle_host_cached(&device, SIZE)
        .expect("a host-cached export must degrade, never refuse");
    assert_eq!(buffer.size(), SIZE as vk::DeviceSize);
    assert!(
        !buffer.mapped_ptr().is_null(),
        "a host-visible readback staging must be persistently mapped"
    );

    let memory_type_index = buffer
        .vma_allocation_memory_type_index()
        .expect("a VMA-allocated buffer states its memory type index");
    let flags = device.allocator().get_memory_properties().memory_types[memory_type_index as usize]
        .property_flags;
    assert!(
        flags.contains(
            vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT
        ),
        "the child-side OPAQUE_FD import requires HOST_VISIBLE | HOST_COHERENT and \
         nothing on this path flushes or invalidates"
    );
    if device.opaque_handle_buffer_pool_host_cached().is_some() {
        assert!(
            flags.contains(vk::MemoryPropertyFlags::HOST_CACHED),
            "a device with a cached exportable pool must allocate the readback \
             staging from it, not from the write-combined pool"
        );
    } else {
        println!(
            "Device has no cached exportable memory type — the readback staging \
             degrades to the write-combined pool, which is the stated fallback"
        );
    }

    buffer
        .export_opaque_handle_to_memory()
        .expect("a host-cached export is still an OPAQUE_FD export");
}

/// The consumer binds the memory type index the exporter states,
/// which is the whole point of putting it on the surface-share wire:
/// OPAQUE_FD has no fd-properties query, so an importer left to
/// search agrees with a host-cached exporter only by coincidence.
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_consumer_import_binds_the_stated_memory_type_index_of_a_host_cached_export() {
    use streamlib_consumer_rhi::{ConsumerVulkanBuffer, ConsumerVulkanDevice};

    let device = match HostVulkanDevice::new() {
        Ok(d) => d,
        Err(_) => {
            println!("Skipping - no Vulkan device available");
            return;
        }
    };
    if device.opaque_handle_buffer_pool().is_none() {
        println!("Skipping - OPAQUE_FD buffer pool unavailable on this driver");
        return;
    }
    let consumer_device = match ConsumerVulkanDevice::new_on_the_device_the_runtime_named(
        device.physical_device_uuid(),
    ) {
        Ok(d) => Arc::new(d),
        Err(e) => {
            println!("Skipping - ConsumerVulkanDevice unavailable: {e}");
            return;
        }
    };

    const SIZE: u64 = 128 * 128 * 4;
    const HOST_STAMP: u8 = 0xA7;
    let exported = HostVulkanBuffer::new_exported_as_an_opaque_handle_host_cached(&device, SIZE)
        .expect("host-cached export");
    unsafe { std::ptr::write_bytes(exported.mapped_ptr(), HOST_STAMP, SIZE as usize) };
    let stated_memory_type_index = exported
        .vma_allocation_memory_type_index()
        .expect("the exporter states its memory type index");
    let fd = exported
        .export_opaque_handle_to_memory()
        .expect("export the fd");

    let imported = ConsumerVulkanBuffer::from_opaque_handle_at_stated_memory_type_index(
        &consumer_device,
        fd,
        SIZE as vk::DeviceSize,
        stated_memory_type_index,
    )
    .unwrap_or_else(|failure| panic!("a conforming stated-index import must bind: {failure}"));

    let seen = unsafe { std::slice::from_raw_parts(imported.mapped_ptr(), SIZE as usize) };
    assert!(
        seen.iter().all(|byte| *byte == HOST_STAMP),
        "the importer must map the exporter's own memory, not a fresh allocation"
    );
}

/// `new_exported_as_an_opaque_handle` allocates from the OPAQUE_FD pool;
/// `export_opaque_handle_to_memory` returns a valid kernel fd; cross-flavor
/// export is rejected (calling `export_opaque_handle_to_memory` on a DMA-BUF
/// buffer produces an error).
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn opaque_handle_export_round_trip_and_cross_flavor_rejection() {
    let device = match HostVulkanDevice::new() {
        Ok(d) => d,
        Err(_) => {
            println!("Skipping - no Vulkan device available");
            return;
        }
    };
    if device.opaque_handle_buffer_pool().is_none() {
        println!("Skipping - OPAQUE_FD buffer pool unavailable on this driver");
        return;
    }

    // Positive: OPAQUE_FD-allocated buffer exports an OPAQUE_FD fd.
    let buf =
        HostVulkanBuffer::new_exported_as_an_opaque_handle(&device, 128_u64 * 128_u64 * 4_u64)
            .expect("new_exported_as_an_opaque_handle failed");
    assert!(
        !buf.mapped_ptr().is_null(),
        "mapped pointer should be non-null"
    );
    assert_eq!(buf.size(), (128 * 128 * 4) as vk::DeviceSize);
    buf.export_opaque_handle_to_memory()
        .expect("export_opaque_handle_to_memory failed");

    // Negative: DMA-BUF-allocated buffer rejects OPAQUE_FD export.
    let dma_buf =
        HostVulkanBuffer::new(&device, 64_u64 * 64_u64 * 4_u64).expect("dma-buf buffer failed");
    match dma_buf.export_opaque_handle_to_memory() {
        Err(crate::core::Error::GpuError(msg)) => {
            assert!(
                msg.contains("not created with `new_exported_as_an_opaque_handle`"),
                "error must call out the cross-flavor mismatch, got: {msg}"
            );
        }
        other => panic!("expected cross-flavor rejection on DMA-BUF buffer, got {other:?}"),
    }
}

/// `new_exported_as_an_opaque_handle_device_local` allocates from the dedicated
/// DEVICE_LOCAL pool, returns a non-mappable buffer (mapped_ptr null
/// by construction), and exports an OPAQUE_FD fd. Sibling of
/// `opaque_handle_export_round_trip_and_cross_flavor_rejection` covering
/// the GPU-resident path.
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn opaque_handle_device_local_export_round_trip() {
    let device = match HostVulkanDevice::new() {
        Ok(d) => d,
        Err(_) => {
            println!("Skipping - no Vulkan device available");
            return;
        }
    };
    if device.opaque_handle_buffer_pool_device_local().is_none() {
        println!("Skipping - DEVICE_LOCAL OPAQUE_FD buffer pool unavailable on this driver");
        return;
    }

    let buf = HostVulkanBuffer::new_exported_as_an_opaque_handle_device_local(
        &device,
        128_u64 * 128_u64 * 4_u64,
    )
    .expect("new_exported_as_an_opaque_handle_device_local failed");
    // DEVICE_LOCAL allocations are not host-mapped.
    assert!(
        buf.mapped_ptr().is_null(),
        "DEVICE_LOCAL OPAQUE_FD buffers must not expose a host pointer; \
         callers populate via vkCmdCopyImageToBuffer / vkCmdBlitImage"
    );
    assert_eq!(buf.size(), (128 * 128 * 4) as vk::DeviceSize);
    buf.export_opaque_handle_to_memory()
        .expect("export_opaque_handle_to_memory failed");
}

/// `physical_device_uuid()` returns 16 bytes that look like a real
/// UUID — neither all-zero (would indicate `vkGetPhysicalDeviceProperties2`
/// never ran) nor all-the-same-byte (would catch a constant-write bug
/// like `[0u8; 16].fill(1)`). Real GPU UUIDs from NVIDIA / AMD / Intel
/// have many distinct byte values; a threshold of >= 4 distinct bytes
/// is comfortably below every observed real-device UUID and well
/// above any plausible constant-write bug.
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn physical_device_uuid_is_populated() {
    let device = match HostVulkanDevice::new() {
        Ok(d) => d,
        Err(_) => {
            println!("Skipping - no Vulkan device available");
            return;
        }
    };
    let uuid = device.physical_device_uuid();
    assert!(
        uuid.iter().any(|b| *b != 0),
        "physical_device_uuid should not be all-zero — got {uuid:?}"
    );
    let distinct: std::collections::HashSet<u8> = uuid.iter().copied().collect();
    assert!(
        distinct.len() >= 4,
        "physical_device_uuid should have >= 4 distinct byte values \
         (real GPU UUIDs do; a constant-write bug wouldn't) — got {uuid:02x?} \
         with {} distinct values",
        distinct.len()
    );

    // Cheap idempotence check: the accessor is a copy of a stored
    // array; calling it twice must yield identical bytes.
    assert_eq!(
        uuid,
        device.physical_device_uuid(),
        "physical_device_uuid must be stable across calls"
    );

    println!("physical_device_uuid: {uuid:02x?}");
}

/// A second export of one buffer answers a handle of its own, and both import
/// as the buffer's memory after the first is closed.
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn every_export_of_one_buffer_imports_as_its_memory() {
    use streamlib_consumer_rhi::{ConsumerVulkanBuffer, ConsumerVulkanDevice};

    let device = match HostVulkanDevice::new() {
        Ok(d) => d,
        Err(_) => {
            println!("Skipping - no Vulkan device available");
            return;
        }
    };
    if device.opaque_handle_buffer_pool().is_none() {
        println!("Skipping - no opaque-handle buffer pool on this driver");
        return;
    }
    let consumer_device = Arc::new(
        ConsumerVulkanDevice::new_on_the_device_the_runtime_named(device.physical_device_uuid())
            .expect("a consumer device on the host's GPU"),
    );

    const SIZE: u64 = 64 * 64 * 4;
    let exported =
        HostVulkanBuffer::new_exported_as_an_opaque_handle(&device, SIZE).expect("an export");
    let memory_type_index = exported
        .vma_allocation_memory_type_index()
        .expect("the exporter states its memory type index");
    for stamp in [0x11u8, 0x22, 0x33] {
        // SAFETY: the export is a live mapping of SIZE bytes.
        unsafe { std::ptr::write_bytes(exported.mapped_ptr(), stamp, SIZE as usize) };
        let imported = ConsumerVulkanBuffer::from_opaque_handle_at_stated_memory_type_index(
            &consumer_device,
            exported
                .export_opaque_handle_to_memory()
                .expect("each export answers a handle"),
            SIZE as vk::DeviceSize,
            memory_type_index,
        )
        .unwrap_or_else(|failure| panic!("each export must import: {failure}"));
        // SAFETY: the import is a live mapping of SIZE bytes.
        let seen = unsafe { std::slice::from_raw_parts(imported.mapped_ptr(), SIZE as usize) };
        assert!(seen.iter().all(|byte| *byte == stamp));
    }
}
