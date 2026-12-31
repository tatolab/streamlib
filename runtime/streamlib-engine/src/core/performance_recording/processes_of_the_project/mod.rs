// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What the runtime's process and each node's own hold in memory and move to and from disk while a
//! project is recorded, read a few times a second.

use std::collections::BTreeMap;
use std::time::Duration;

use super::performance_recorder_of_one_project::RowOfANodeInRecordings;
use crate::core::memory_and_disk_use_of_a_process::{
    MemoryAndDiskUse, use_of_the_child_and_what_it_started, use_of_the_process,
};

const TIME_BETWEEN_READINGS: Duration = Duration::from_millis(250);

/// Whose a process is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) enum WhoseProcess {
    /// The runtime's, which every project shares.
    TheRuntimes,
    /// The one the node of a row runs in, with the programs it started.
    OfTheNode(RowOfANodeInRecordings),
}

/// Reads what a process of a number uses; `None` where it is not told.
pub(super) type ReadsWhatAProcessUses = fn(WhoseProcess, u32) -> Option<MemoryAndDiskUse>;

/// Read it from the system.
pub(super) fn what_a_process_uses(
    whose: WhoseProcess,
    process_id: u32,
) -> Option<MemoryAndDiskUse> {
    match whose {
        WhoseProcess::TheRuntimes => use_of_the_process(process_id),
        WhoseProcess::OfTheNode(_) => use_of_the_child_and_what_it_started(process_id),
    }
}

/// One figure of a process.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum FigureOfAProcess {
    /// What it holds in memory, in billions of bytes.
    Memory,
    /// In millions of bytes a second.
    ReadFromDisk,
    /// In millions of bytes a second.
    WrittenToDisk,
}

/// A figure of a process from a moment on, until the next of it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct FigureOfAProcessFrom {
    pub(super) whose: WhoseProcess,
    pub(super) figure: FigureOfAProcess,
    pub(super) from_ns: u64,
    pub(super) value: f64,
}

#[derive(Debug, Clone, Copy)]
struct ReadLast {
    process_id: u32,
    at_ns: u64,
    used: MemoryAndDiskUse,
}

/// The processes of a project under recording, as they were last read.
#[derive(Debug)]
pub(super) struct ProcessesOfTheProject {
    reads: Option<ReadsWhatAProcessUses>,
    read_at: Option<Duration>,
    read_last: BTreeMap<WhoseProcess, ReadLast>,
}

impl ProcessesOfTheProject {
    pub(super) fn read_by(reads: Option<ReadsWhatAProcessUses>) -> Self {
        Self {
            reads,
            read_at: None,
            read_last: BTreeMap::new(),
        }
    }

    /// Whether they are read, and it is a while since they last were at `now`.
    pub(super) fn are_due(&self, now: Duration) -> bool {
        self.reads.is_some()
            && self
                .read_at
                .is_none_or(|read_at| now >= read_at + TIME_BETWEEN_READINGS)
    }

    /// Read each of `processes`, by whose it is and its number, at `now`, and hand `take` each
    /// figure of it: what moved since it was last read as from then on. One read before and not
    /// among them holds and moves nothing from now on.
    pub(super) fn read(
        &mut self,
        processes: &BTreeMap<WhoseProcess, u32>,
        now: Duration,
        mut take: impl FnMut(FigureOfAProcessFrom),
    ) {
        let Some(reads) = self.reads else { return };
        self.read_at = Some(now);
        let at_ns = now.as_nanos() as u64;
        let read: BTreeMap<_, _> = processes
            .iter()
            .filter_map(|(&whose, &process_id)| {
                let used = reads(whose, process_id)?;
                Some((
                    whose,
                    ReadLast {
                        process_id,
                        at_ns,
                        used,
                    },
                ))
            })
            .collect();
        let read_before = std::mem::replace(&mut self.read_last, read);
        for (&whose, now) in &self.read_last {
            let mut take = |figure, from_ns, value| {
                take(FigureOfAProcessFrom {
                    whose,
                    figure,
                    from_ns,
                    value,
                });
            };
            take(
                FigureOfAProcess::Memory,
                at_ns,
                now.used.memory_bytes as f64 / 1e9,
            );
            let Some(before) = read_before
                .get(&whose)
                .filter(|before| before.process_id == now.process_id && before.at_ns < at_ns)
            else {
                continue;
            };
            // Bytes in a thousandth of a millisecond are millions of them in a second. A program
            // that ended may take what it moved with it.
            let millions_a_second = |now: u64, then: u64| {
                now.saturating_sub(then) as f64 * 1e3 / (at_ns - before.at_ns) as f64
            };
            take(
                FigureOfAProcess::ReadFromDisk,
                before.at_ns,
                millions_a_second(now.used.bytes_read, before.used.bytes_read),
            );
            take(
                FigureOfAProcess::WrittenToDisk,
                before.at_ns,
                millions_a_second(now.used.bytes_written, before.used.bytes_written),
            );
        }
        for whose in read_before.into_keys() {
            if self.read_last.contains_key(&whose) {
                continue;
            }
            for figure in [
                FigureOfAProcess::Memory,
                FigureOfAProcess::ReadFromDisk,
                FigureOfAProcess::WrittenToDisk,
            ] {
                take(FigureOfAProcessFrom {
                    whose,
                    figure,
                    from_ns: at_ns,
                    value: 0.0,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests;
