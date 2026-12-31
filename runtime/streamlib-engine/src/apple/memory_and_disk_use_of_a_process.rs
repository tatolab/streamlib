// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a process uses, asked of `libproc`.

use crate::core::memory_and_disk_use_of_a_process::MemoryAndDiskUse;

/// How many processes of a child's group are counted at most.
const MOST_PROCESSES_OF_A_CHILD: usize = 64;

/// What process `process_id` alone uses.
pub(crate) fn use_of_the_process(process_id: u32) -> Option<MemoryAndDiskUse> {
    let mut used = std::mem::MaybeUninit::<libc::rusage_info_v2>::zeroed();
    // SAFETY: the call writes at most one structure of the flavor named, which `used` has room for.
    let refused = unsafe {
        libc::proc_pid_rusage(
            process_id.try_into().ok()?,
            libc::RUSAGE_INFO_V2,
            used.as_mut_ptr().cast(),
        )
    };
    if refused != 0 {
        return None;
    }
    // SAFETY: zeroed before the call, and every bit pattern of its integers is one.
    let used = unsafe { used.assume_init() };
    Some(MemoryAndDiskUse {
        memory_bytes: used.ri_phys_footprint,
        bytes_read: used.ri_diskio_bytesread,
        bytes_written: used.ri_diskio_byteswritten,
    })
}

/// What this process uses.
pub(crate) fn use_of_this_process() -> Option<MemoryAndDiskUse> {
    use_of_the_process(std::process::id())
}

/// Every other process of the group that child `process_id` leads.
pub(crate) fn processes_the_child_started(process_id: u32) -> Vec<u32> {
    let mut group: [libc::pid_t; MOST_PROCESSES_OF_A_CHILD] = [0; MOST_PROCESSES_OF_A_CHILD];
    // SAFETY: the call writes no further than the length passed, which is the array's own. A pid
    // of this system fits its type.
    let found = unsafe {
        libc::proc_listpgrppids(
            process_id as libc::pid_t,
            group.as_mut_ptr().cast(),
            size_of_val(&group) as libc::c_int,
        )
    };
    group
        .into_iter()
        .take(found.try_into().unwrap_or(0))
        .filter_map(|process| u32::try_from(process).ok())
        .filter(|process| *process != 0 && *process != process_id)
        .collect()
}
