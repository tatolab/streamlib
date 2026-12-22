// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The bytes the engine read from one helper process, whichever of its
//! sockets they came over: its bridge, its native code's escalate socket, and
//! each connection it opens to the surface-share service.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Weak};

use parking_lot::Mutex;

/// What was read from one helper process, counted up by whatever reads one of
/// its sockets.
#[derive(Debug, Default)]
pub(crate) struct BytesReadFromAHelperProcess {
    every_byte: AtomicU64,
    bytes_of_requests: AtomicU64,
}

/// The count of each helper process that something still reads or reports,
/// by its process id.
static COUNTS_BY_PROCESS_ID: LazyLock<Mutex<HashMap<u32, Weak<BytesReadFromAHelperProcess>>>> =
    LazyLock::new(Mutex::default);

impl BytesReadFromAHelperProcess {
    /// The one count of process `process_id`, for the bridge that reports it
    /// and each service the process connects to. It starts again from zero
    /// once neither holds it, so a later process of the same id has its own.
    pub(crate) fn of_the_process(process_id: u32) -> Arc<Self> {
        let mut counts = COUNTS_BY_PROCESS_ID.lock();
        if let Some(held) = counts.get(&process_id).and_then(Weak::upgrade) {
            return held;
        }
        counts.retain(|_, count| count.strong_count() > 0);
        let count = Arc::<Self>::default();
        counts.insert(process_id, Arc::downgrade(&count));
        count
    }

    /// Every byte read from the process.
    pub(crate) fn every_byte(&self) -> u64 {
        self.every_byte.load(Ordering::Relaxed)
    }

    /// Of those, the bytes of the requests the process waits on an answer to,
    /// each frame's length prefix included.
    pub(crate) fn bytes_of_requests(&self) -> u64 {
        self.bytes_of_requests.load(Ordering::Relaxed)
    }

    /// Count `bytes` read, whatever they turn out to hold.
    pub(crate) fn count_bytes_read(&self, bytes: u64) {
        self.every_byte.fetch_add(bytes, Ordering::Relaxed);
    }

    /// Count `bytes` already counted as read as a request's.
    pub(crate) fn count_as_a_request(&self, bytes: u64) {
        self.bytes_of_requests.fetch_add(bytes, Ordering::Relaxed);
    }

    /// Count a whole request of `bytes`, not counted as read yet.
    pub(crate) fn count_a_request_read(&self, bytes: u64) {
        self.count_bytes_read(bytes);
        self.count_as_a_request(bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Process ids past any the kernel hands out, one per test.
    const A_PROCESS: u32 = u32::MAX - 1;
    const A_PROCESS_WHOSE_ID_IS_USED_AGAIN: u32 = u32::MAX - 2;

    #[test]
    fn everything_that_reads_from_one_process_counts_on_the_one_count() {
        let bridge = BytesReadFromAHelperProcess::of_the_process(A_PROCESS);
        let surface_share = BytesReadFromAHelperProcess::of_the_process(A_PROCESS);

        bridge.count_bytes_read(10);
        surface_share.count_a_request_read(30);

        assert_eq!(bridge.every_byte(), 40);
        assert_eq!(bridge.bytes_of_requests(), 30);
    }

    #[test]
    fn a_later_process_of_the_same_id_has_a_count_of_its_own() {
        let first = BytesReadFromAHelperProcess::of_the_process(A_PROCESS_WHOSE_ID_IS_USED_AGAIN);
        first.count_a_request_read(30);
        drop(first);

        let second = BytesReadFromAHelperProcess::of_the_process(A_PROCESS_WHOSE_ID_IS_USED_AGAIN);
        assert_eq!(second.every_byte(), 0);
    }
}
