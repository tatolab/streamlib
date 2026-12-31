// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a process uses, read out of `/proc`.

use std::sync::LazyLock;

use crate::core::memory_and_disk_use_of_a_process::MemoryAndDiskUse;

/// How many processes a child's programs are looked for among, so a child that starts them without
/// end costs no more than this many.
const MOST_PROCESSES_OF_A_CHILD: usize = 64;

static BYTES_OF_A_PAGE: LazyLock<u64> = LazyLock::new(|| {
    // SAFETY: takes a name and answers a number.
    u64::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).unwrap_or(4096)
});

/// What process `process_id` alone uses, with the programs it started that ended since.
pub(crate) fn use_of_the_process(process_id: u32) -> Option<MemoryAndDiskUse> {
    let read = |file: &str| std::fs::read_to_string(format!("/proc/{process_id}/{file}")).ok();
    let pages_in_memory: u64 = read("statm")?.split(' ').nth(1)?.parse().ok()?;
    if pages_in_memory == 0 {
        // It ended, and its parent has yet to be told.
        return None;
    }
    let moved = read("io")?;
    let bytes = |name: &str| {
        moved
            .lines()
            .find_map(|line| line.strip_prefix(name)?.parse().ok())
    };
    Some(MemoryAndDiskUse {
        memory_bytes: pages_in_memory * *BYTES_OF_A_PAGE,
        bytes_read: bytes("read_bytes: ")?,
        bytes_written: bytes("write_bytes: ")?,
    })
}

/// Every process that process `process_id` started, and those started in turn.
pub(crate) fn processes_the_child_started(process_id: u32) -> Vec<u32> {
    let mut found = vec![process_id];
    let mut looked_at = 0;
    while let Some(parent) = found.get(looked_at)
        && found.len() < MOST_PROCESSES_OF_A_CHILD
    {
        looked_at += 1;
        // Each thread has the processes it started itself.
        let Ok(threads) = std::fs::read_dir(format!("/proc/{parent}/task")) else {
            continue;
        };
        for thread in threads.flatten() {
            if let Ok(children) = std::fs::read_to_string(thread.path().join("children")) {
                found.extend(
                    children
                        .split_ascii_whitespace()
                        .filter_map(|child| child.parse::<u32>().ok()),
                );
            }
        }
    }
    found.remove(0);
    found
}
