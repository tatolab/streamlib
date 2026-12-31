// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a process uses, asked of Windows.

use std::os::windows::io::AsRawHandle as _;

use streamlib_runtime_client_contract::windows_process::open_the_process;
use windows_sys::Win32::Foundation::STILL_ACTIVE;
use windows_sys::Win32::System::ProcessStatus::{
    K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX,
};
use windows_sys::Win32::System::Threading::{
    GetExitCodeProcess, GetProcessIoCounters, IO_COUNTERS, PROCESS_QUERY_LIMITED_INFORMATION,
};

use crate::core::child_process_lifetime::the_processes_in_the_job_of_the_child;
use crate::core::memory_and_disk_use_of_a_process::MemoryAndDiskUse;

/// What process `process_id` alone uses; `None` where it ended, as one that is still held open
/// does tell its last figures.
pub(crate) fn use_of_the_process(process_id: u32) -> Option<MemoryAndDiskUse> {
    let process = open_the_process(process_id, PROCESS_QUERY_LIMITED_INFORMATION).ok()?;
    let mut exit_code = 0;
    let mut memory = PROCESS_MEMORY_COUNTERS_EX::default();
    let mut moved = IO_COUNTERS::default();
    // SAFETY: the handle is open for the duration, and what each call writes to outlives it, the
    // memory's of the length passed, which is how the call tells the longer structure.
    let it_runs_and_told = unsafe {
        GetExitCodeProcess(process.as_raw_handle(), &mut exit_code) != 0
            && exit_code == STILL_ACTIVE as u32
            && K32GetProcessMemoryInfo(
                process.as_raw_handle(),
                (&raw mut memory).cast(),
                size_of_val(&memory) as u32,
            ) != 0
            && GetProcessIoCounters(process.as_raw_handle(), &mut moved) != 0
    };
    it_runs_and_told.then_some(MemoryAndDiskUse {
        memory_bytes: memory.PrivateUsage as u64,
        bytes_read: moved.ReadTransferCount,
        bytes_written: moved.WriteTransferCount,
    })
}

/// What this process uses.
pub(crate) fn use_of_this_process() -> Option<MemoryAndDiskUse> {
    use_of_the_process(std::process::id())
}

/// Every other process in the job of child `process_id`.
pub(crate) fn processes_the_child_started(process_id: u32) -> Vec<u32> {
    let mut in_its_job = the_processes_in_the_job_of_the_child(process_id);
    in_its_job.retain(|process| *process != process_id);
    in_its_job
}
