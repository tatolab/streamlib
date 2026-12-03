// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::time::{Duration, Instant};

use super::*;
use crate::{DeviceRefusal, FIRST_DOUBLING_WAIT, WhyTheDeviceRefused};

fn refused() -> Result<(), BuildFailure> {
    Err(BuildFailure::DeviceRefused(DeviceRefusal::new(
        WhyTheDeviceRefused::Missing,
        "the stub camera is unplugged",
    )))
}

/// Mental-revert: a value built resetting the waits opens a device that opens and stops at once
/// again every second, for ever.
#[test]
fn a_value_its_device_ends_as_soon_as_it_is_built_waits_twice_as_long_each_time() {
    let mut built_again = BuiltAgainAfterAFailureOutsideTheGraph::default();
    let mut now = Instant::now();
    let mut waits = Vec::new();
    for _ in 0..4 {
        built_again.after_a_build(&Ok::<_, BuildFailure>(()), now);
        assert_eq!(
            built_again.due(),
            None,
            "a value built is not built again on its own"
        );
        now += Duration::from_millis(50);
        built_again.after_a_failure_outside_the_graph(now);
        let due = built_again.due().expect("an ended value is built again");
        waits.push(due - now);
        now = due;
    }
    assert_eq!(
        waits,
        [1, 2, 4, 8].map(Duration::from_secs),
        "each end in a row doubles the wait"
    );
}

/// Mental-revert: a value that served for minutes before its camera was unplugged would wait as
/// long as the last of a string of refusals before it was opened again.
#[test]
fn a_value_that_served_for_the_longest_wait_waits_the_first_wait_once_its_device_ends_it() {
    let mut built_again = BuiltAgainAfterAFailureOutsideTheGraph::default();
    let mut now = Instant::now();
    for _ in 0..3 {
        built_again.after_a_build(&refused(), now);
        now = built_again.due().unwrap();
    }
    built_again.after_a_build(&Ok::<_, BuildFailure>(()), now);
    now += LONGEST_DOUBLING_WAIT;
    built_again.after_a_failure_outside_the_graph(now);
    assert_eq!(built_again.due(), Some(now + FIRST_DOUBLING_WAIT));
}
