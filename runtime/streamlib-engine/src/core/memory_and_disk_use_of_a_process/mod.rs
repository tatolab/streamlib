// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a process holds in memory and what it reads from disk and writes to it, asked of the
//! system with an ordinary user's rights.

#[cfg(target_os = "macos")]
use crate::apple::memory_and_disk_use_of_a_process as this_system;
#[cfg(target_os = "linux")]
use crate::linux::memory_and_disk_use_of_a_process as this_system;
#[cfg(windows)]
use crate::windows::memory_and_disk_use_of_a_process as this_system;

/// What a process, or several together, hold in memory and moved to and from disk.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct MemoryAndDiskUse {
    /// What is in the machine's memory, that shared with other processes too.
    pub(crate) memory_bytes: u64,
    /// Read since each process started: on Windows from anything, a pipe too.
    pub(crate) bytes_read: u64,
    /// Written since each process started: on Windows to anything, a pipe too.
    pub(crate) bytes_written: u64,
}

/// What process `process_id` alone uses; `None` where it ended or the system does not say.
pub(crate) fn use_of_the_process(process_id: u32) -> Option<MemoryAndDiskUse> {
    this_system::use_of_the_process(process_id)
}

/// What the child `process_id` of this process uses together with every program it started that
/// still runs; `None` where it ended itself or the system does not say. On macOS a program that
/// left the child's process group is left out.
pub(crate) fn use_of_the_child_and_what_it_started(process_id: u32) -> Option<MemoryAndDiskUse> {
    let its_own = use_of_the_process(process_id)?;
    Some(
        this_system::processes_the_child_started(process_id)
            .into_iter()
            .filter_map(use_of_the_process)
            .fold(its_own, |together, one| MemoryAndDiskUse {
                memory_bytes: together.memory_bytes + one.memory_bytes,
                bytes_read: together.bytes_read + one.bytes_read,
                bytes_written: together.bytes_written + one.bytes_written,
            }),
    )
}

#[cfg(test)]
mod tests;
