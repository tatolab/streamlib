// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a process uses, asked of Windows.

use std::os::windows::io::AsRawHandle as _;

use streamlib_runtime_client_contract::windows_process::open_the_process;
use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows_sys::Win32::System::Threading::{
    GetProcessIoCounters, IO_COUNTERS, PROCESS_QUERY_LIMITED_INFORMATION,
};

use crate::core::child_process_lifetime::the_processes_in_the_job_of_the_child;
use crate::core::memory_and_disk_use_of_a_process::MemoryAndDiskUse;

/// What process `process_id` alone uses.
pub(crate) fn use_of_the_process(process_id: u32) -> Option<MemoryAndDiskUse> {
    let process = open_the_process(process_id, PROCESS_QUERY_LIMITED_INFORMATION).ok()?;
    let mut memory = PROCESS_MEMORY_COUNTERS::default();
    let mut moved = IO_COUNTERS::default();
    // SAFETY: the handle is open for the duration, and both structures outlive the calls, the
    // first of the length passed.
    let both_read = unsafe {
        K32GetProcessMemoryInfo(
            process.as_raw_handle(),
            &mut memory,
            size_of_val(&memory) as u32,
        ) != 0
            && GetProcessIoCounters(process.as_raw_handle(), &mut moved) != 0
    };
    both_read.then_some(MemoryAndDiskUse {
        memory_bytes: memory.WorkingSetSize as u64,
        bytes_read: moved.ReadTransferCount,
        bytes_written: moved.WriteTransferCount,
    })
}

/// Every other process in the job of child `process_id`.
pub(crate) fn processes_the_child_started(process_id: u32) -> Vec<u32> {
    let mut in_its_job = the_processes_in_the_job_of_the_child(process_id);
    in_its_job.retain(|process| *process != process_id);
    in_its_job
}
