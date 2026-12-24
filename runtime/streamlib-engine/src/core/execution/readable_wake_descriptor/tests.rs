// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::{ReadableWakeDescriptor, raw_waited_descriptor_of};
use crate::core::execution::readable_descriptor_wait::wait_until_any_is_readable;

fn is_readable(wake: &ReadableWakeDescriptor) -> bool {
    let waited = [raw_waited_descriptor_of(&wake.readable_end())];
    !wait_until_any_is_readable(&waited, std::time::Duration::ZERO)
        .unwrap()
        .is_empty()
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
