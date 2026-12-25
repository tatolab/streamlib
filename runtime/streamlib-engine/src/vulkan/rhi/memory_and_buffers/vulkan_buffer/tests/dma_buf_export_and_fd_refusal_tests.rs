// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Exporting buffers as DMA-BUF, which handle each allocation flavor exports, and closing an fd an import refuses.

use super::*;

use std::sync::Arc;

use crate::vulkan::rhi::device::dma_buf_export_test_device_fixture::a_device_that_exports_dma_buf_or_skip;

#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn test_dma_buf_export() {
    let Some(device) = a_device_that_exports_dma_buf_or_skip("test_dma_buf_export") else {
        return;
    };

    let buf = HostVulkanBuffer::new(&device, 1920_u64 * 1080_u64 * 4_u64)
        .expect("buffer creation failed");

    let fd = buf.export_dma_buf_fd().expect("DMA-BUF export failed");
    assert!(fd >= 0, "DMA-BUF fd must be non-negative, got {fd}");

    println!("DMA-BUF exported: fd={fd}");
    // fd ownership is caller's — close it
    unsafe { libc::close(fd) };
}

/// An index the imported buffer cannot bind is refused by name
/// rather than handed to `vkBindBufferMemory`, which would violate
/// VUID-vkBindBufferMemory-memory-01035 inside the driver, and the
/// refusal closes the fd it was handed — as does a zero-size refusal.
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_stated_memory_type_index_the_importer_cannot_bind_is_refused_by_name() {
    use crate::core::rhi::plane_fd_under_test::PlaneFdUnderTest;
    use streamlib_consumer_rhi::{
        ConsumerVulkanBuffer, ConsumerVulkanDevice,
        vulkan_device_uuid_of_the_first_device_the_loader_enumerates,
    };

    let consumer_device = match vulkan_device_uuid_of_the_first_device_the_loader_enumerates()
        .and_then(ConsumerVulkanDevice::new_on_the_device_the_runtime_named)
    {
        Ok(d) => Arc::new(d),
        Err(e) => {
            println!("Skipping - ConsumerVulkanDevice unavailable: {e}");
            return;
        }
    };

    const NOT_A_MEMORY_TYPE_INDEX: u32 = 99;
    let handed_fd = PlaneFdUnderTest::mint();
    let refusal = match ConsumerVulkanBuffer::from_opaque_handle_at_stated_memory_type_index(
        &consumer_device,
        handed_fd.handed_over(),
        4096,
        NOT_A_MEMORY_TYPE_INDEX,
    ) {
        Ok(_) => panic!("an index past VK_MAX_MEMORY_TYPES binds nothing"),
        Err(refusal) => refusal.to_string(),
    };
    assert!(
        refusal.contains("99") && refusal.contains("memoryTypeBits"),
        "the refusal must name the stated index and what the buffer can bind, \
         got: {refusal}"
    );
    assert!(
        handed_fd.was_closed(),
        "the memoryTypeBits refusal must close the fd it was handed"
    );

    let handed_fd = PlaneFdUnderTest::mint();
    ConsumerVulkanBuffer::from_opaque_handle_at_stated_memory_type_index(
        &consumer_device,
        handed_fd.handed_over(),
        0,
        0,
    )
    .err()
    .expect("a zero-size import is refused");
    assert!(
        handed_fd.was_closed(),
        "the zero-size refusal must close the fd it was handed"
    );
}

/// `export_external_handle` dispatches to the correct
/// `RhiExternalHandle` variant for each allocation flavor.
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn export_external_handle_dispatches_on_allocation_flavor() {
    use crate::core::rhi::RhiExternalHandle;

    let device = match HostVulkanDevice::new() {
        Ok(d) => d,
        Err(_) => {
            println!("Skipping - no Vulkan device available");
            return;
        }
    };

    // DMA-BUF flavor → DmaBuf variant, on a device that exports DMA-BUF;
    // a refusal naming the device on one that does not.
    let dma_buf =
        HostVulkanBuffer::new(&device, 64_u64 * 64_u64 * 4_u64).expect("dma-buf buffer failed");
    match dma_buf.export_external_handle() {
        Ok(RhiExternalHandle::DmaBuf { size, .. }) if device.supports_dma_buf_export() => {
            assert_eq!(size, (64 * 64 * 4) as usize);
        }
        Err(Error::NotSupported(refusal)) if !device.supports_dma_buf_export() => {
            assert!(refusal.contains(&device.name()), "{refusal}");
            assert!(refusal.contains("exports no DMA-BUF"), "{refusal}");
        }
        other => panic!(
            "expected DmaBuf on a DMA-BUF device, a refusal elsewhere (supports_dma_buf_export \
             = {}), got: {other:?}",
            device.supports_dma_buf_export()
        ),
    }

    // OPAQUE_FD flavor → OpaqueHandle variant. Skip if the pool isn't
    // available on this driver (already tested separately above).
    if device.opaque_handle_buffer_pool().is_some() {
        let opaque_buf =
            HostVulkanBuffer::new_exported_as_an_opaque_handle(&device, 64_u64 * 64_u64 * 4_u64)
                .expect("new_exported_as_an_opaque_handle failed");
        match opaque_buf.export_external_handle() {
            Ok(RhiExternalHandle::OpaqueHandle {
                size,
                exporting_allocation_memory_type_index,
                ..
            }) => {
                assert_eq!(size, (64 * 64 * 4) as usize);
                assert_eq!(
                    Some(exporting_allocation_memory_type_index),
                    opaque_buf.vma_allocation_memory_type_index(),
                    "the handle states the allocation's own memory type"
                );
            }
            other => panic!("expected OpaqueHandle, got: {other:?}"),
        }
        match opaque_buf.export_dma_buf_fd() {
            Err(Error::NotSupported(refusal)) => {
                assert!(refusal.contains(&device.name()), "{refusal}");
                assert!(refusal.contains("exports no DMA-BUF"), "{refusal}");
            }
            other => panic!("an OPAQUE_FD buffer must refuse a DMA-BUF export, got {other:?}"),
        }
    }
}
