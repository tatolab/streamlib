// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! An input written after a node's body declared its scope but before the scope starts is what
//! every computed value is first built reading: one build, never one with the value declared.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use streamlib_scope::{ScopeBeingDeclared, computed};

const SETTLE: Duration = Duration::from_secs(5);

/// Mental-revert: writing through the running scope once it starts builds the value with the
/// declared 0.1 first, then again with 0.5.
#[test]
fn a_value_written_before_the_scope_starts_is_the_one_its_first_build_reads() {
    let builds = Arc::new(AtomicUsize::new(0));
    let mut declared = ScopeBeingDeclared::new();
    let level = declared.input(0.1_f64);
    let counted = Arc::clone(&builds);
    let built = declared.declare(|| {
        computed(move || {
            counted.fetch_add(1, Ordering::SeqCst);
            Ok::<f64, String>(*level.get())
        })
    });
    declared.write_before_it_starts(level, 0.5);
    let (scope, mut view) = declared.start().unwrap();

    assert!(scope.wait_until_settled(SETTLE));
    let deadline = std::time::Instant::now() + SETTLE;
    let mut read = None;
    while read.is_none() {
        assert!(std::time::Instant::now() < deadline, "no frame ran");
        read = view.run_frame(|| *built.get());
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(read, Some(0.5));
    assert_eq!(builds.load(Ordering::SeqCst), 1);
}

/// Mental-revert: a write that took any handle would let one scope's input stand in another's
/// slot.
#[test]
#[should_panic(expected = "the handle belongs to another scope")]
fn a_handle_of_another_scope_is_refused_before_the_scope_starts() {
    let mut other = ScopeBeingDeclared::new();
    let of_another_scope = other.input(1_u32);
    let mut declared = ScopeBeingDeclared::new();
    declared.input(2_u32);
    declared.write_before_it_starts(of_another_scope, 3);
}
