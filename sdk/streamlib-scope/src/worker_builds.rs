// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The worker thread of a scope with a computed value: it builds each value left to build, off
//! the frame thread, and parks while none is.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use super::{
    AnyValue, BuildFailure, BuildOfAnyValue, EndOfABuiltValue, HandOver, Read,
    ReadOfAComputedValueNotYetBuilt, Reading, ScopeAcrossThreads, ScopeId, lock,
    message_of_a_panic, replace_reading, sync,
};

/// Run `build` with its `.get()` reads served from `values` and recorded, and return its result
/// and the slots it read.
fn run_a_build(
    scope_id: ScopeId,
    build: &BuildOfAnyValue,
    values: Vec<Option<AnyValue>>,
    running: EndOfABuiltValue,
) -> (Result<AnyValue, BuildFailure>, Vec<usize>) {
    let previous = replace_reading(Some(Reading::Build {
        scope_id,
        values,
        read: Vec::new(),
        running,
    }));
    let built = catch_unwind(AssertUnwindSafe(|| build()));
    let Some(Reading::Build { mut read, .. }) = replace_reading(previous) else {
        unreachable!("the worker's reading is the build's own")
    };
    read.sort_unstable();
    read.dedup();
    let built = match built {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(why)) => Err(why),
        Err(payload) if payload.is::<ReadOfAComputedValueNotYetBuilt>() => {
            Err(BuildFailure::ReadAComputedValueNotYetBuilt)
        }
        Err(payload) => Err(BuildFailure::Panicked(message_of_a_panic(payload.as_ref()))),
    };
    (built, read)
}

pub(super) fn build_until_closed(shared: &Arc<ScopeAcrossThreads>) {
    // After a build is thrown away, the next search starts past it, so a value whose inputs
    // change faster than it builds does not starve the others.
    let mut first = 0;
    loop {
        shared.release_replaced();
        let mut slots = lock(&shared.slots);
        if slots.closing {
            return;
        }
        let Some(next) = slots.next_build(first) else {
            let soonest_built_again = slots.soonest_built_again();
            drop(slots);
            // A value dropped above may have taken the unpark of a flush that replaced another,
            // so look before parking.
            let replaced_left = lock(&shared.hand_over)
                .iter()
                .any(|cell| matches!(cell, HandOver::Replaced(_)));
            if !replaced_left {
                // A write, a flush that replaced a value or the close unparks the worker, and a
                // build its device refused wakes it when due; an unpark that lands before the
                // park makes it return at once.
                sync::park_until(soonest_built_again);
            }
            continue;
        };
        drop(slots);
        let running = EndOfABuiltValue {
            scope: Arc::downgrade(shared),
            index: next.index,
            number: next.number,
            worker: sync::current(),
        };
        let (built, read) = run_a_build(shared.scope_id, &next.build, next.values, running);
        let read_at: Vec<Read> = read
            .into_iter()
            .map(|slot| Read {
                slot,
                seen: next.changed_at[slot],
            })
            .collect();
        let mut slots = lock(&shared.slots);
        // The newest inputs win: the loop builds again from the newest values.
        if slots.any_changed_since(&read_at) {
            // Its value is never served, so an end of it that came before it landed ends nothing.
            slots.in_flight = None;
            drop(slots);
            drop(built);
            first = next.index + 1;
            continue;
        }
        first = 0;
        let superseded = slots
            .record_build(next.index, next.number, read_at, &built)
            .map(|value| shared.hand_over(std::iter::once((next.index, value))));
        let report = slots.take_a_report_of_the_builds();
        drop(slots);
        shared.publish(report);
        // An equal, superseded or thrown-away value is released only after the lock, in case its
        // Drop is slow.
        drop(superseded);
        drop(built);
    }
}
