// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Reading what a helper wrote into a staging buffer's mapped pages. They are write-combined where
//! the device has such memory: quick to write in order, and read by a plain copy at a few hundred
//! megabytes a second, as each load goes to the memory on its own. A streaming load takes a whole
//! cache line of it at once.

/// The `byte_count` bytes from `source`.
///
/// # Safety
///
/// `source` maps at least `byte_count` bytes. Another process may still write them: what is read is
/// whatever they hold.
pub(super) unsafe fn bytes_read_from_mapped_memory(
    source: *const u8,
    byte_count: usize,
) -> Vec<u8> {
    let mut read = Vec::with_capacity(byte_count);
    let destination: *mut u8 = read.as_mut_ptr();
    // SAFETY: as the caller holds, and `read` has room for `byte_count` bytes, each of which one of
    // the two copies writes.
    unsafe {
        #[cfg(target_arch = "x86_64")]
        let streamed = if std::arch::is_x86_feature_detected!("sse4.1") {
            stream(source, destination, byte_count)
        } else {
            0
        };
        #[cfg(not(target_arch = "x86_64"))]
        let streamed = 0;
        std::ptr::copy_nonoverlapping(
            source.add(streamed),
            destination.add(streamed),
            byte_count - streamed,
        );
        read.set_len(byte_count);
    }
    read
}

/// Copies from the start of `source` to `destination` by streaming loads, and answers how many of
/// the `byte_count` bytes it copied: all but those past the last whole cache line.
///
/// # Safety
///
/// As [`bytes_read_from_mapped_memory`], on a processor with SSE4.1, and `destination` has room for
/// `byte_count` bytes.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "sse4.1")]
unsafe fn stream(source: *const u8, destination: *mut u8, byte_count: usize) -> usize {
    use std::arch::x86_64::{__m128i, _mm_mfence, _mm_storeu_si128, _mm_stream_load_si128};

    const LINE: usize = 64;
    const LOAD: usize = size_of::<__m128i>();
    // A streaming load reads aligned memory.
    let before_the_first_line = source.align_offset(LINE).min(byte_count);
    let lines = (byte_count - before_the_first_line) / LINE;
    // SAFETY: as the caller holds; every offset is below `byte_count`, and each load's source is
    // aligned, being a multiple of a load past a line's start.
    unsafe {
        std::ptr::copy_nonoverlapping(source, destination, before_the_first_line);
        // A streaming load may otherwise be answered from a line read before what was written since.
        _mm_mfence();
        for at in (0..lines * LINE).step_by(LOAD) {
            let at = before_the_first_line + at;
            let read = _mm_stream_load_si128(source.add(at).cast::<__m128i>());
            _mm_storeu_si128(destination.add(at).cast::<__m128i>(), read);
        }
    }
    before_the_first_line + lines * LINE
}
