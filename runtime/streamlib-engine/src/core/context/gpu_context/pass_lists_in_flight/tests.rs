// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::{
    A_BATCH_ONLY_READING_A_STORAGE_BUFFER_ANOTHER_PROCESS_MAY_IMPORT_RETURNS_AT_ITS_SUBMIT,
    a_bound_storage_buffer_needs_the_batchs_wait,
};

/// Only Linux answers a batch only reading a storage buffer another process
/// may import at its submit; on every other platform, macOS among them, such
/// a batch waits, as one writing it does everywhere.
#[test]
fn a_batch_only_reading_a_shared_storage_buffer_waits_everywhere_but_linux() {
    assert_eq!(
        A_BATCH_ONLY_READING_A_STORAGE_BUFFER_ANOTHER_PROCESS_MAY_IMPORT_RETURNS_AT_ITS_SUBMIT,
        cfg!(target_os = "linux"),
        "a platform other than Linux answers a batch only reading a shared storage buffer at \
         its submit, though its helpers order no rewrite of a tensor after the reads of it"
    );
    let off_linux = false;
    assert!(
        a_bound_storage_buffer_needs_the_batchs_wait(true, false, off_linux),
        "off Linux, a batch only reading a shared storage buffer is answered at its submit"
    );
    assert!(
        a_bound_storage_buffer_needs_the_batchs_wait(true, true, off_linux),
        "off Linux, a batch writing a shared storage buffer is answered at its submit"
    );
    let on_linux = true;
    assert!(
        !a_bound_storage_buffer_needs_the_batchs_wait(true, false, on_linux),
        "on Linux, a batch only reading a shared storage buffer waits"
    );
    assert!(
        a_bound_storage_buffer_needs_the_batchs_wait(true, true, on_linux),
        "on Linux, a batch writing a shared storage buffer is answered at its submit"
    );
    assert!(
        !a_bound_storage_buffer_needs_the_batchs_wait(false, true, off_linux),
        "a batch writing a storage buffer no other process may import waits"
    );
}
