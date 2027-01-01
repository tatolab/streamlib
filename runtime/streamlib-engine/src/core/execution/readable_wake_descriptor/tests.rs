// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::{ReadableWakeDescriptor, raw_waited_descriptor_of};
use crate::core::test_support::is_readable_within;

fn is_readable(wake: &ReadableWakeDescriptor) -> bool {
    is_readable_within(
        raw_waited_descriptor_of(&wake.readable_end()),
        std::time::Duration::ZERO,
    )
}

#[test]
fn a_wake_stays_readable_however_often_it_is_made_so_until_it_is_drained() {
    let wake = ReadableWakeDescriptor::create().unwrap();
    assert!(!is_readable(&wake));

    for _ in 0..1000 {
        wake.make_readable().unwrap();
    }
    assert!(is_readable(&wake));

    wake.drain();
    assert!(!is_readable(&wake));
    wake.drain();
    assert!(
        !is_readable(&wake),
        "draining a drained wake neither blocks nor wakes"
    );

    wake.make_readable().unwrap();
    assert!(is_readable(&wake));
}
