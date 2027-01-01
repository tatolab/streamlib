// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a process uses, read out of `/proc`.

use crate::core::memory_and_disk_use_of_a_process::MemoryAndDiskUse;

/// How many processes a child's programs are looked for among, so a child that starts them without
/// end costs no more than this many.
const MOST_PROCESSES_OF_A_CHILD: usize = 64;

/// The unit `getrusage` counts what was moved to and from disk in.
const BYTES_OF_A_BLOCK: u64 = 512;

/// What process `process_id` alone uses, and moved with the programs it started that ended since
/// and were waited for. One that ended and is not waited for holds nothing, and tells what it
/// moved to an administrator alone: an ordinary user is told it once its parent takes it over.
pub(crate) fn use_of_the_process(process_id: u32) -> Option<MemoryAndDiskUse> {
    let read = |file: &str| std::fs::read_to_string(format!("/proc/{process_id}/{file}")).ok();
    let status = read("status")?;
    let kilobytes =
        |name: &str| number_after(&status, name).map_or(0, |kilobytes| kilobytes * 1024);
    let moved = read("io")?;
    Some(MemoryAndDiskUse {
        memory_bytes: kilobytes("VmRSS:") + kilobytes("VmSwap:"),
        bytes_read: number_after(&moved, "read_bytes:")?,
        bytes_written: number_after(&moved, "write_bytes:")?,
    })
}

fn number_after(lines: &str, name: &str) -> Option<u64> {
    lines
        .lines()
        .find_map(|line| line.strip_prefix(name))?
        .split_ascii_whitespace()
        .next()?
        .parse()
        .ok()
}

/// What this process uses, less what the children it waited for moved, which the system adds to
/// its own.
pub(crate) fn use_of_this_process() -> Option<MemoryAndDiskUse> {
    loop {
        let moved_by_children = moved_by_the_children_waited_for();
        let used = use_of_the_process(std::process::id())?;
        // A child waited for meanwhile is in one of the two alone.
        if moved_by_the_children_waited_for() == moved_by_children {
            let (read, written) = moved_by_children;
            return Some(MemoryAndDiskUse {
                bytes_read: used.bytes_read.saturating_sub(read),
                bytes_written: used.bytes_written.saturating_sub(written),
                ..used
            });
        }
    }
}

/// The bytes read and written.
pub(crate) fn moved_by_the_children_waited_for() -> (u64, u64) {
    let mut used = std::mem::MaybeUninit::<libc::rusage>::zeroed();
    // SAFETY: the call writes at most the one structure, which is all integers and zeroed, so it
    // is whole whether the call is refused or not.
    let used = unsafe {
        libc::getrusage(libc::RUSAGE_CHILDREN, used.as_mut_ptr());
        used.assume_init()
    };
    (
        used.ru_inblock as u64 * BYTES_OF_A_BLOCK,
        used.ru_oublock as u64 * BYTES_OF_A_BLOCK,
    )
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
    found.truncate(MOST_PROCESSES_OF_A_CHILD);
    found.remove(0);
    found
}
