// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::hash::{BuildHasher as _, Hasher as _};
use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};

use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP, FILE_MAP_READ, FILE_MAP_WRITE, MEMORY_BASIC_INFORMATION,
    MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, OpenFileMappingW, PAGE_READWRITE, UnmapViewOfFile,
    VirtualQuery,
};

/// The name of the memory the host made, in the session's own namespace.
pub type SharedMemoryHandedOver = String;

/// Memory both sides map, mapped into this process.
pub(crate) struct MappedSharedMemory {
    /// Keeps the memory open by its name until the node has mapped it.
    _section: OwnedHandle,
    name: String,
    mapped_base: *mut u8,
    byte_size: usize,
}

impl MappedSharedMemory {
    /// Make `byte_size` zeroed bytes under a name no other process guesses, mapped for writing.
    pub(crate) fn create(byte_size: usize) -> std::io::Result<Self> {
        let name = a_name_no_other_process_guesses();
        let wide_name = nul_terminated_utf16_of(&name);
        let byte_size_of_the_section = byte_size as u64;
        // SAFETY: the name is NUL-terminated and outlives the call; the system's paging file
        // backs the section.
        let section = unsafe {
            CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                std::ptr::null(),
                PAGE_READWRITE,
                (byte_size_of_the_section >> 32) as u32,
                byte_size_of_the_section as u32,
                wide_name.as_ptr(),
            )
        };
        // SAFETY: reads this thread's last error, which the call above set.
        let already_existed = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        let section = owned_section(section)?;
        if already_existed {
            return Err(std::io::Error::other(format!(
                "another process already made the shared memory {name}"
            )));
        }
        Self::map(section, name, FILE_MAP_READ | FILE_MAP_WRITE)
    }

    /// Map all of the memory named `name`, for reading.
    pub(crate) fn map_handed_over(name: SharedMemoryHandedOver) -> std::io::Result<Self> {
        let wide_name = nul_terminated_utf16_of(&name);
        // SAFETY: the name is NUL-terminated and outlives the call.
        let section = unsafe { OpenFileMappingW(FILE_MAP_READ, 0, wide_name.as_ptr()) };
        Self::map(owned_section(section)?, name, FILE_MAP_READ)
    }

    fn map(section: OwnedHandle, name: String, access: FILE_MAP) -> std::io::Result<Self> {
        // SAFETY: the section is open, and a length of zero maps all of it.
        let mapped = unsafe { MapViewOfFile(section.as_raw_handle(), access, 0, 0, 0) }.Value;
        if mapped.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        let mut shared_memory = Self {
            _section: section,
            name,
            mapped_base: mapped.cast(),
            byte_size: 0,
        };
        let mut region = MEMORY_BASIC_INFORMATION::default();
        // SAFETY: `mapped` is the view just made, and the out-pointer is to a live local of the
        // length passed.
        let described =
            unsafe { VirtualQuery(mapped, &mut region, std::mem::size_of_val(&region)) };
        if described == 0 {
            return Err(std::io::Error::last_os_error());
        }
        shared_memory.byte_size = region.RegionSize;
        Ok(shared_memory)
    }

    pub(crate) fn mapped_base(&self) -> *mut u8 {
        self.mapped_base
    }

    /// The bytes mapped, whole pages of them.
    pub(crate) fn byte_size(&self) -> usize {
        self.byte_size
    }

    pub(crate) fn name(&self) -> &str {
        &self.name
    }
}

impl Drop for MappedSharedMemory {
    fn drop(&mut self) {
        // SAFETY: unmaps exactly the view this value made.
        unsafe {
            UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS {
                Value: self.mapped_base.cast(),
            });
        }
    }
}

fn owned_section(section: windows_sys::Win32::Foundation::HANDLE) -> std::io::Result<OwnedHandle> {
    if section.is_null() {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: the handle was just opened, and nothing else owns it.
    Ok(unsafe { OwnedHandle::from_raw_handle(section) })
}

fn a_name_no_other_process_guesses() -> String {
    let a_random_number = || {
        std::collections::hash_map::RandomState::new()
            .build_hasher()
            .finish()
    };
    format!(
        r"Local\tatolab-browser-frame-slots-{}-{:016x}{:016x}",
        std::process::id(),
        a_random_number(),
        a_random_number()
    )
}

fn nul_terminated_utf16_of(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}
