// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! An exported picture's bytes as another process gets at them: through a
//! mapping of its DMA-BUF on Linux, and through its NT handle imported onto a
//! second device on Windows.

use super::exported_decoded_picture_memory_ring::ExportedDecodedPictureMemory;

/// What `read` makes of every byte of `exported`'s allocation.
#[cfg(target_os = "linux")]
pub(super) fn read_as_an_importer_does<Made>(
    exported: &ExportedDecodedPictureMemory,
    read: impl FnOnce(&[u8]) -> Made,
) -> Made {
    use std::os::fd::AsRawFd as _;
    let byte_count = exported.allocation_byte_size as usize;
    // SAFETY: a read-only shared mapping of the whole allocation, unmapped
    // below before anything else touches the fd.
    let mapping = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            byte_count,
            libc::PROT_READ,
            libc::MAP_SHARED,
            exported.memory_handle.as_raw_fd(),
            0,
        )
    };
    assert_ne!(
        mapping,
        libc::MAP_FAILED,
        "the exported DMA-BUF maps for CPU reads: {}",
        std::io::Error::last_os_error()
    );
    // SAFETY: the mapping spans `byte_count` readable bytes until munmap.
    let made = read(unsafe { std::slice::from_raw_parts(mapping.cast::<u8>(), byte_count) });
    // SAFETY: the mapping made above, no longer borrowed.
    unsafe { libc::munmap(mapping, byte_count) };
    made
}

/// What `read` makes of every byte of `exported`'s allocation.
#[cfg(target_os = "windows")]
pub(super) fn read_as_an_importer_does<Made>(
    exported: &ExportedDecodedPictureMemory,
    read: impl FnOnce(&[u8]) -> Made,
) -> Made {
    use std::sync::{Arc, OnceLock};

    use streamlib_consumer_rhi::{
        ConsumerVulkanBuffer, ConsumerVulkanDevice,
        vulkan_device_uuid_of_the_first_device_the_loader_enumerates,
    };

    static IMPORTING_DEVICE: OnceLock<Arc<ConsumerVulkanDevice>> = OnceLock::new();
    let importing_device = IMPORTING_DEVICE.get_or_init(|| {
        let device_uuid = vulkan_device_uuid_of_the_first_device_the_loader_enumerates()
            .expect("the decoder's device enumerates");
        Arc::new(
            ConsumerVulkanDevice::new_on_the_device_the_runtime_named(device_uuid)
                .expect("a second device on the decoder's GPU"),
        )
    });
    let imported = ConsumerVulkanBuffer::from_opaque_handle_at_stated_memory_type_index(
        importing_device,
        exported
            .memory_handle
            .try_clone()
            .expect("the exported NT handle duplicates"),
        exported.allocation_byte_size,
        exported.memory_type_index,
    )
    .expect("the exported picture imports onto a second device");
    // SAFETY: the import is mapped whole while `imported` lives, and the
    // decoder writes no picture a consumer holds.
    read(unsafe {
        std::slice::from_raw_parts(
            imported.mapped_ptr(),
            exported.allocation_byte_size as usize,
        )
    })
}
