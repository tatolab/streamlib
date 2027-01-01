// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A mark a helper's native code makes allocates nothing, so a sound device's callback may make
//! it. Its own test binary, since it replaces the allocator with one that counts the allocations of
//! the thread that asks.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::Arc;

use streamlib::sdk::context::{ProjectClock, ProjectClockSpec};
use streamlib::sdk::iceoryx2::Iceoryx2Node;

struct CountingOnOneThread;

thread_local! {
    static COUNTING: Cell<bool> = const { Cell::new(false) };
    static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
}

fn count_if_counting() {
    if COUNTING.get() {
        ALLOCATIONS.set(ALLOCATIONS.get() + 1);
    }
}

// SAFETY: every call forwards to `System` unchanged; counting touches only `const` thread
// locals, which neither allocate nor reenter the allocator.
unsafe impl GlobalAlloc for CountingOnOneThread {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count_if_counting();
        // SAFETY: the caller's contract for `alloc` is `System::alloc`'s.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        count_if_counting();
        // SAFETY: the caller's contract for `dealloc` is `System::dealloc`'s.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: CountingOnOneThread = CountingOnOneThread;

#[test]
fn a_thread_marking_blocks_and_values_neither_allocates_nor_frees_from_its_first_mark_on() {
    let service_name = format!("streamlib-test/native-marks/{}", std::process::id());
    let runtime = Iceoryx2Node::for_this_test_process();
    let _board = runtime
        .create_helper_process_loss_count_board(&service_name, Vec::new(), Vec::new())
        .unwrap();
    let helper = Iceoryx2Node::for_this_test_process();
    let writer = Arc::new(
        helper
            .open_helper_process_loss_count_board_writer(&service_name, &[], &[])
            .unwrap(),
    );
    writer.start_taking_the_marks_made_without_waiting(ProjectClock::starting_now(
        ProjectClockSpec::real(),
    ));

    let allocations = std::thread::scope(|scope| {
        scope
            .spawn(|| {
                COUNTING.set(true);
                for _ in 0..10_000 {
                    let block = writer.begin_a_block_without_waiting(b"fill the device", true);
                    writer.write_a_value_without_waiting(b"samples waiting", 480.0, true);
                    if let Some(block) = block {
                        writer.finish_a_block_without_waiting(block, false, true);
                    }
                }
                COUNTING.set(false);
                ALLOCATIONS.get()
            })
            .join()
            .unwrap()
    });

    assert_eq!(allocations, 0);
}
