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

/// Every reason is in `EVERY`, so a reason added later fails this match until it is listed.
#[test]
fn every_reason_is_listed() {
    let listed = |why: WhyTheDeviceRefused| match why {
        WhyTheDeviceRefused::Missing
        | WhyTheDeviceRefused::Busy
        | WhyTheDeviceRefused::NotPermitted
        | WhyTheDeviceRefused::ListNotRead => WhyTheDeviceRefused::EVERY.contains(&why),
    };
    assert!(WhyTheDeviceRefused::EVERY.into_iter().all(listed));
    for why in [
        WhyTheDeviceRefused::Missing,
        WhyTheDeviceRefused::Busy,
        WhyTheDeviceRefused::NotPermitted,
        WhyTheDeviceRefused::ListNotRead,
    ] {
        assert!(listed(why), "{why:?}");
    }
}
