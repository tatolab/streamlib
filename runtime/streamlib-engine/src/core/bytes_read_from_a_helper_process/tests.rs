// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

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
