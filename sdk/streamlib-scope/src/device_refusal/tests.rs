// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

/// Each reason reads back from its Python spelling, and a spelling of no reason reads as none.
#[test]
fn each_reason_reads_back_from_its_python_spelling() {
    for why in WhyTheDeviceRefused::EVERY {
        assert_eq!(
            WhyTheDeviceRefused::of_the_python_spelling(why.as_python_spells_it()),
            Some(why)
        );
    }
    assert_eq!(
        WhyTheDeviceRefused::of_the_python_spelling("unplugged"),
        None
    );
}
