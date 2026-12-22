// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A read of project time raced against the engine changing the clock.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Read project time with `read_project_time` over and over for 300 ms while another thread
/// changes the clock with `the_engine_changes_the_clock`, and assert no read is earlier than
/// the one before it, over enough reads to have raced the changes.
pub(crate) fn assert_project_time_never_steps_back_while(
    the_engine_changes_the_clock: impl Fn() + Sync,
    mut read_project_time: impl FnMut() -> i64,
) {
    let the_engine_changes_it = AtomicBool::new(true);
    let (first_step_back, reads_taken) = std::thread::scope(|scope| {
        scope.spawn(|| {
            while the_engine_changes_it.load(Ordering::Relaxed) {
                the_engine_changes_the_clock();
                // A helper waits out a marked board, so a change back to back with the next
                // could starve it of a steady read.
                std::thread::sleep(Duration::from_micros(20));
            }
        });
        let mut last_read = i64::MIN;
        let mut first_step_back = None;
        let mut reads_taken = 0;
        let reading_until = std::time::Instant::now() + Duration::from_millis(300);
        while first_step_back.is_none() && std::time::Instant::now() < reading_until {
            let read = read_project_time();
            if read < last_read {
                first_step_back = Some((last_read, read));
            }
            last_read = read;
            reads_taken += 1;
        }
        the_engine_changes_it.store(false, Ordering::Relaxed);
        (first_step_back, reads_taken)
    });

    assert_eq!(
        first_step_back, None,
        "project time stepped back (from, to)"
    );
    assert!(
        reads_taken > 100,
        "project time was read {reads_taken} times while the engine changed the clock, too few to \
         have raced a change"
    );
}
