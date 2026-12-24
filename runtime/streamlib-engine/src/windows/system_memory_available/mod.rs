// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The system's available memory, as Windows reports it.

use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

use crate::core::{Error, Result};

/// The physical memory Windows can still hand out without paging, in bytes.
pub(crate) fn read_the_system_memory_available_bytes() -> Result<u64> {
    // SAFETY: an all-zero MEMORYSTATUSEX is valid; its length is stated below.
    let mut memory_status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    memory_status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    // SAFETY: a valid out-parameter stating its own length.
    if unsafe { GlobalMemoryStatusEx(&mut memory_status) } == 0 {
        return Err(Error::Runtime(format!(
            "GlobalMemoryStatusEx failed: {}",
            std::io::Error::last_os_error()
        )));
    }
    Ok(memory_status.ullAvailPhys)
}

#[cfg(test)]
mod tests;
