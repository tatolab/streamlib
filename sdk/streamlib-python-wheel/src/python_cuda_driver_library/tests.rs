// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What the driver is told of an allocation, which takes no GPU to check.

use super::*;

#[test]
fn a_dedicated_allocation_is_described_by_its_handle_size_and_dedication() {
    #[cfg(target_os = "linux")]
    let raw_handle = 42;
    #[cfg(target_os = "windows")]
    let raw_handle = std::ptr::without_provenance_mut(42);

    let described = the_descriptor_of_a_dedicated_allocation(raw_handle, 4096);

    #[cfg(target_os = "linux")]
    {
        assert_eq!(
            described.type_,
            sys::CUexternalMemoryHandleType::CU_EXTERNAL_MEMORY_HANDLE_TYPE_OPAQUE_FD
        );
        // SAFETY: the descriptor of an fd holds one.
        assert_eq!(unsafe { described.handle.fd }, raw_handle);
    }
    #[cfg(target_os = "windows")]
    {
        assert_eq!(
            described.type_,
            sys::CUexternalMemoryHandleType::CU_EXTERNAL_MEMORY_HANDLE_TYPE_OPAQUE_WIN32
        );
        // SAFETY: the descriptor of an NT handle holds one and a name.
        let named = unsafe { described.handle.win32 };
        assert_eq!(named.handle, raw_handle);
        assert!(named.name.is_null());
    }
    assert_eq!(described.size, 4096);
    assert_eq!(described.flags, sys::CUDA_EXTERNAL_MEMORY_DEDICATED);
}
