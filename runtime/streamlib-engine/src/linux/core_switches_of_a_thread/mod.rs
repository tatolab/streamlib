// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! When one thread went on a processor core and off it, as Linux counts it for an ordinary user:
//! of a thread of one of their own processes alone.

use std::io;
use std::num::NonZeroU32;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::core::performance_recording::{
    ChangeOfAThreadOnItsCore, SeenOfAThread, SeesAThreadOnItsCore, WhatAThreadDid,
};

/// The pages of records the kernel fills for one thread, a power of two: about 340 switches. They
/// are locked in memory, of which a user has a few megabytes for every thread.
const PAGES_OF_RECORDS: usize = 2;

const PERF_TYPE_SOFTWARE: u32 = 1;
const PERF_COUNT_SW_DUMMY: u64 = 9;
const PERF_SAMPLE_TIME: u64 = 1 << 2;
const PERF_SAMPLE_CPU: u64 = 1 << 7;
const PERF_FLAG_FD_CLOEXEC: libc::c_ulong = 1 << 3;

/// The kernel's work is left out, which an ordinary user may not count.
const EXCLUDE_KERNEL: u64 = 1 << 5;
const EXCLUDE_HYPERVISOR: u64 = 1 << 6;
/// Its end is told too.
const TASK: u64 = 1 << 13;
/// Each record, not only a sample, says when and on which core.
const SAMPLE_ID_ALL: u64 = 1 << 18;
const USE_CLOCKID: u64 = 1 << 25;
const CONTEXT_SWITCH: u64 = 1 << 26;

const PERF_RECORD_LOST: u32 = 2;
const PERF_RECORD_EXIT: u32 = 4;
const PERF_RECORD_SWITCH: u32 = 14;
const PERF_RECORD_MISC_SWITCH_OUT: u16 = 1 << 13;
const PERF_RECORD_MISC_SWITCH_OUT_PREEMPT: u16 = 1 << 14;

/// `struct perf_event_attr` as `PERF_ATTR_SIZE_VER3` has it, which ends with the clock.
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

fn bytes_mapped(page_bytes: usize) -> usize {
    page_bytes * (1 + PAGES_OF_RECORDS)
}

const BYTES_BEFORE_A_RECORD: u64 = 8;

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
    /// See the thread `thread`, by the kernel's number, from now on; `None` where it is there no
    /// longer. Refused where the system is set to let no ordinary user, or has none of this.
    pub(crate) fn of_the_thread(thread: NonZeroU32) -> io::Result<Option<Self>> {
        let attributes = PerfEventAttributes {
            event_type: PERF_TYPE_SOFTWARE,
            size: std::mem::size_of::<PerfEventAttributes>() as u32,
            config: PERF_COUNT_SW_DUMMY,
            sample_type: PERF_SAMPLE_TIME | PERF_SAMPLE_CPU,
            flags: EXCLUDE_KERNEL
                | EXCLUDE_HYPERVISOR
                | TASK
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
                thread.get() as libc::pid_t,
                ON_ANY_CORE,
                IN_NO_GROUP,
                PERF_FLAG_FD_CLOEXEC,
            )
        };
        if event < 0 {
            let refusal = io::Error::last_os_error();
            return match refusal.raw_os_error() {
                Some(libc::ESRCH) => Ok(None),
                _ => Err(refusal),
            };
        }
        // SAFETY: the call answered a new descriptor, which nothing else owns.
        let event = unsafe { OwnedFd::from_raw_fd(event as i32) };
        // SAFETY: asks for one number and takes no pointer.
        let page_bytes = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as usize;
        // SAFETY: a new mapping, wherever the kernel puts it, of the size a perf event is mapped by.
        let mapped = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                bytes_mapped(page_bytes),
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                event.as_raw_fd(),
                0,
            )
        };
        if mapped == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        Ok(Some(Self {
            mapped: NonNull::new(mapped.cast()).ok_or(io::ErrorKind::AddrNotAvailable)?,
            page_bytes,
            _event: event,
        }))
    }

    /// How far the kernel wrote.
    fn head(&self) -> &AtomicU64 {
        // SAFETY: an aligned word of the first page, which is mapped for as long as `self` is and
        // which the kernel writes one word at a time.
        unsafe { AtomicU64::from_ptr(self.mapped.as_ptr().add(OFFSET_OF_THE_HEAD).cast()) }
    }

    /// How far this gave the records back to the kernel.
    fn tail(&self) -> &AtomicU64 {
        // SAFETY: as in `head`; the kernel only reads this one.
        unsafe { AtomicU64::from_ptr(self.mapped.as_ptr().add(OFFSET_OF_THE_TAIL).cast()) }
    }

    /// The `BYTES` bytes of the records from `position`, which may run past their end to the start.
    ///
    /// # Safety
    ///
    /// They are between the tail and the head, where the kernel does not write.
    unsafe fn bytes_at<const BYTES: usize>(&self, position: u64) -> [u8; BYTES] {
        let bytes_of_records = self.page_bytes * PAGES_OF_RECORDS;
        std::array::from_fn(|byte| {
            let place = (position as usize).wrapping_add(byte) & (bytes_of_records - 1);
            // SAFETY: `place` is within the records, which are mapped after the first page.
            unsafe {
                self.mapped
                    .as_ptr()
                    .add(self.page_bytes + place)
                    .read_volatile()
            }
        })
    }

    /// What the record of `kind` at `position` tells, whose header says `misc`.
    ///
    /// # Safety
    ///
    /// The kernel wrote the whole of it, and the tail is not past it.
    unsafe fn what_the_record_tells(
        &self,
        position: u64,
        kind: u32,
        misc: u16,
    ) -> Option<SeenOfAThread> {
        // SAFETY: each word asked for below is within a record of its kind, by the kernel's layout.
        let word = |place: u64| unsafe {
            u64::from_ne_bytes(self.bytes_at(position + BYTES_BEFORE_A_RECORD + 8 * place))
        };
        Some(match kind {
            PERF_RECORD_SWITCH => SeenOfAThread::Changed(ChangeOfAThreadOnItsCore {
                at_ns: word(0),
                core: {
                    // SAFETY: the 32 bits after the time, by the kernel's layout.
                    u32::from_ne_bytes(unsafe {
                        self.bytes_at(position + BYTES_BEFORE_A_RECORD + 8)
                    })
                },
                did: if misc & PERF_RECORD_MISC_SWITCH_OUT == 0 {
                    WhatAThreadDid::WentOnIt
                } else if misc & PERF_RECORD_MISC_SWITCH_OUT_PREEMPT == 0 {
                    WhatAThreadDid::LeftItToWait
                } else {
                    WhatAThreadDid::WasTakenOffIt
                },
            }),
            // The number lost follows the event's own.
            PERF_RECORD_LOST => SeenOfAThread::Lost(word(1)),
            // The time follows four numbers of 32 bits, of the thread and its parent.
            PERF_RECORD_EXIT => SeenOfAThread::Ended { at_ns: word(2) },
            _ => return None,
        })
    }
}

impl SeesAThreadOnItsCore for CoreSwitchesOfAThread {
    fn take_what_was_seen(&mut self, take: &mut dyn FnMut(SeenOfAThread)) {
        let written = self.head().load(Ordering::Acquire);
        let mut read = self.tail().load(Ordering::Relaxed);
        while read < written {
            // SAFETY: a record begins at `read`, which the kernel wrote up to `written`, and each
            // begins with its kind, a word about it and how long it is.
            let (kind, misc, bytes) = unsafe {
                (
                    u32::from_ne_bytes(self.bytes_at(read)),
                    u16::from_ne_bytes(self.bytes_at(read + 4)),
                    u64::from(u16::from_ne_bytes(self.bytes_at(read + 6))),
                )
            };
            if bytes < BYTES_BEFORE_A_RECORD {
                take(SeenOfAThread::Lost(1));
                read = written;
                break;
            }
            // SAFETY: the same record.
            if let Some(seen) = unsafe { self.what_the_record_tells(read, kind, misc) } {
                take(seen);
            }
            read += bytes;
        }
        self.tail().store(read, Ordering::Release);
    }
}

impl Drop for CoreSwitchesOfAThread {
    fn drop(&mut self) {
        // SAFETY: the mapping `of_the_thread` made, of the same size, which nothing refers to now.
        unsafe {
            libc::munmap(self.mapped.as_ptr().cast(), bytes_mapped(self.page_bytes));
        }
    }
}

#[cfg(test)]
mod tests;
