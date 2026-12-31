// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! When one thread went on a processor core and off it, as Linux counts it for an ordinary user:
//! of a thread of one of their own processes alone.

use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::core::performance_recording::{
    ChangeOfAThreadOnItsCore, SeenOfAThread, SeesAThreadOnItsCore, WhatAThreadDid,
};

/// The pages of records the kernel fills for one thread, a power of two: about 680 switches, ten
/// times what a busy thread makes between two reads.
const PAGES_OF_RECORDS: usize = 4;

const PERF_TYPE_SOFTWARE: u32 = 1;
const PERF_COUNT_SW_DUMMY: u64 = 9;
const PERF_SAMPLE_TIME: u64 = 1 << 2;
const PERF_SAMPLE_CPU: u64 = 1 << 7;
const PERF_FLAG_FD_CLOEXEC: libc::c_ulong = 1 << 3;

/// The kernel's work is left out, which an ordinary user may not count.
const EXCLUDE_KERNEL: u64 = 1 << 5;
const EXCLUDE_HYPERVISOR: u64 = 1 << 6;
/// Each record, not only a sample, says when and on which core.
const SAMPLE_ID_ALL: u64 = 1 << 18;
const USE_CLOCKID: u64 = 1 << 25;
const CONTEXT_SWITCH: u64 = 1 << 26;

const PERF_RECORD_LOST: u32 = 2;
const PERF_RECORD_SWITCH: u32 = 14;
const PERF_RECORD_MISC_SWITCH_OUT: u16 = 1 << 13;
const PERF_RECORD_MISC_SWITCH_OUT_PREEMPT: u16 = 1 << 14;

/// `struct perf_event_attr` as far as the clock, its third published size.
#[repr(C)]
#[derive(Default)]
struct PerfEventAttributes {
    event_type: u32,
    size: u32,
    config: u64,
    sample_period: u64,
    sample_type: u64,
    read_format: u64,
    flags: u64,
    wakeup_events: u32,
    breakpoint_type: u32,
    config1: u64,
    config2: u64,
    branch_sample_type: u64,
    sample_regs_user: u64,
    sample_stack_user: u32,
    clockid: i32,
}

/// Where `struct perf_event_mmap_page` holds how far the kernel wrote and how far this read.
const OFFSET_OF_THE_HEAD: usize = 1024;
const OFFSET_OF_THE_TAIL: usize = 1032;

const BYTES_BEFORE_A_RECORD: usize = 8;

/// The switches of one thread, from when this was made until it is dropped.
#[derive(Debug)]
pub(crate) struct CoreSwitchesOfAThread {
    /// A page of the kernel's account of the records, then the records.
    mapped: NonNull<u8>,
    page_bytes: usize,
    _event: OwnedFd,
}

// SAFETY: the mapping is this value's alone, read through `&mut self`, and tied to no thread.
unsafe impl Send for CoreSwitchesOfAThread {}

impl CoreSwitchesOfAThread {
    /// See the thread `thread`, by the kernel's number, from now on. Refused where the system is
    /// set to let no ordinary user, or has none of this.
    pub(crate) fn of_the_thread(thread: u32) -> io::Result<Self> {
        let attributes = PerfEventAttributes {
            event_type: PERF_TYPE_SOFTWARE,
            size: std::mem::size_of::<PerfEventAttributes>() as u32,
            config: PERF_COUNT_SW_DUMMY,
            sample_type: PERF_SAMPLE_TIME | PERF_SAMPLE_CPU,
            flags: EXCLUDE_KERNEL
                | EXCLUDE_HYPERVISOR
                | SAMPLE_ID_ALL
                | USE_CLOCKID
                | CONTEXT_SWITCH,
            clockid: libc::CLOCK_MONOTONIC,
            ..PerfEventAttributes::default()
        };
        const ON_ANY_CORE: libc::c_int = -1;
        const IN_NO_GROUP: libc::c_int = -1;
        // SAFETY: `attributes` is laid out as the kernel's, says its own size, and outlives the call.
        let event = unsafe {
            libc::syscall(
                libc::SYS_perf_event_open,
                &attributes,
                thread as libc::pid_t,
                ON_ANY_CORE,
                IN_NO_GROUP,
                PERF_FLAG_FD_CLOEXEC,
            )
        };
        if event < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the call answered a new descriptor, which nothing else owns.
        let event = unsafe { OwnedFd::from_raw_fd(event as i32) };
        // SAFETY: asks for one number and takes no pointer.
        let page_bytes = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as usize;
        // SAFETY: a new mapping, wherever the kernel puts it, of the size a perf event is mapped by.
        let mapped = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                page_bytes * (1 + PAGES_OF_RECORDS),
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                event.as_raw_fd(),
                0,
            )
        };
        if mapped == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        Ok(Self {
            mapped: NonNull::new(mapped.cast()).ok_or(io::ErrorKind::AddrNotAvailable)?,
            page_bytes,
            _event: event,
        })
    }

    fn position_at(&self, offset: usize) -> &AtomicU64 {
        // SAFETY: both offsets are of aligned 64-bit words in the first page, which is mapped for as
        // long as `self` is and which the kernel too reads and writes one word at a time.
        unsafe { AtomicU64::from_ptr(self.mapped.as_ptr().add(offset).cast()) }
    }

    /// The `BYTES` bytes of the records from `position`, which may run past their end to the start.
    fn bytes_at<const BYTES: usize>(&self, position: u64) -> [u8; BYTES] {
        let bytes_of_records = self.page_bytes * PAGES_OF_RECORDS;
        std::array::from_fn(|byte| {
            let place = (position as usize).wrapping_add(byte) & (bytes_of_records - 1);
            // SAFETY: `place` is within the records, which are mapped after the first page, and the
            // caller reads only those the kernel has written and this has not given back.
            unsafe {
                self.mapped
                    .as_ptr()
                    .add(self.page_bytes + place)
                    .read_volatile()
            }
        })
    }
}

impl SeesAThreadOnItsCore for CoreSwitchesOfAThread {
    fn take_what_was_seen(&mut self, take: &mut dyn FnMut(SeenOfAThread)) {
        let written = self.position_at(OFFSET_OF_THE_HEAD).load(Ordering::Acquire);
        let mut read = self.position_at(OFFSET_OF_THE_TAIL).load(Ordering::Relaxed);
        while read < written {
            let header: [u8; BYTES_BEFORE_A_RECORD] = self.bytes_at(read);
            let [kind @ .., _, _, _, _] = header;
            let [_, _, _, _, misc @ .., _, _] = header;
            let [_, _, _, _, _, _, bytes @ ..] = header;
            let bytes = u64::from(u16::from_ne_bytes(bytes));
            if bytes < BYTES_BEFORE_A_RECORD as u64 {
                read = written;
                break;
            }
            let word_at = |place: usize| {
                u64::from_ne_bytes(self.bytes_at(read + (BYTES_BEFORE_A_RECORD + 8 * place) as u64))
            };
            match u32::from_ne_bytes(kind) {
                PERF_RECORD_SWITCH => {
                    let misc = u16::from_ne_bytes(misc);
                    take(SeenOfAThread::Changed(ChangeOfAThreadOnItsCore {
                        at_ns: word_at(0),
                        core: u32::from_ne_bytes(
                            self.bytes_at(read + (BYTES_BEFORE_A_RECORD + 8) as u64),
                        ),
                        did: if misc & PERF_RECORD_MISC_SWITCH_OUT == 0 {
                            WhatAThreadDid::WentOnIt
                        } else if misc & PERF_RECORD_MISC_SWITCH_OUT_PREEMPT == 0 {
                            WhatAThreadDid::LeftItToWait
                        } else {
                            WhatAThreadDid::WasTakenOffIt
                        },
                    }));
                }
                // The number lost follows the event's own.
                PERF_RECORD_LOST => take(SeenOfAThread::Lost(word_at(1))),
                _ => {}
            }
            read += bytes;
        }
        self.position_at(OFFSET_OF_THE_TAIL)
            .store(read, Ordering::Release);
    }
}

impl Drop for CoreSwitchesOfAThread {
    fn drop(&mut self) {
        // SAFETY: the mapping `of_the_thread` made, of the same size, which nothing refers to now.
        unsafe {
            libc::munmap(
                self.mapped.as_ptr().cast(),
                self.page_bytes * (1 + PAGES_OF_RECORDS),
            );
        }
    }
}

#[cfg(test)]
mod tests;
