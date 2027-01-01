// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::time::{Duration, Instant};

use super::wait_until_any_is_readable;
use crate::core::execution::readable_wake_descriptor::{
    ReadableWakeDescriptor, raw_waited_descriptor_of,
};

#[test]
fn a_wait_answers_every_readable_descriptor_and_none_that_is_not() {
    let wakes = [(); 3].map(|()| ReadableWakeDescriptor::create().unwrap());
    let waited = wakes
        .each_ref()
        .map(|wake| raw_waited_descriptor_of(&wake.readable_end()));
    assert!(
        wait_until_any_is_readable(&waited, Duration::ZERO)
            .unwrap()
            .is_empty()
    );

    wakes[0].make_readable().unwrap();
    wakes[2].make_readable().unwrap();
    let found = wait_until_any_is_readable(&waited, Duration::from_secs(10)).unwrap();
    assert_eq!(
        [0, 1, 2].map(|index| found.contains(index)),
        [true, false, true]
    );
}

#[test]
fn a_wait_ends_when_another_thread_makes_a_descriptor_readable() {
    let wake = ReadableWakeDescriptor::create().unwrap();
    std::thread::scope(|threads| {
        threads.spawn(|| {
            std::thread::sleep(Duration::from_millis(50));
            wake.make_readable().unwrap();
        });
        let waited = [raw_waited_descriptor_of(&wake.readable_end())];
        assert!(
            wait_until_any_is_readable(&waited, Duration::from_secs(10))
                .unwrap()
                .contains(0)
        );
    });
}

#[test]
fn a_wait_nothing_ends_lasts_its_whole_time() {
    let wake = ReadableWakeDescriptor::create().unwrap();
    let waited = [raw_waited_descriptor_of(&wake.readable_end())];
    for descriptors in [&waited[..], &[]] {
        let waiting_since = Instant::now();
        let found = wait_until_any_is_readable(descriptors, Duration::from_millis(20)).unwrap();
        assert!(found.is_empty());
        assert!(waiting_since.elapsed() >= Duration::from_millis(19));
    }
}

#[test]
fn a_wait_on_more_descriptors_than_it_covers_is_refused() {
    let wake = ReadableWakeDescriptor::create().unwrap();
    let waited = [raw_waited_descriptor_of(&wake.readable_end()); 64];
    assert_eq!(
        wait_until_any_is_readable(&waited, Duration::ZERO)
            .unwrap_err()
            .kind(),
        std::io::ErrorKind::InvalidInput
    );
}
