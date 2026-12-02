// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

/// Each reason answers a status of its own that reads back as itself, and no other status
/// reads as a device refusal.
#[test]
fn each_reason_answers_a_status_of_its_own_that_reads_back_as_itself() {
    for why in ModuleHostWhyTheDeviceRefused::EVERY {
        assert_eq!(
            ModuleHostWhyTheDeviceRefused::of_the_status(why.status_on_the_table()),
            Some(why)
        );
    }
    for status in [-6, -1, 0, 1, 2, 3] {
        assert_eq!(ModuleHostWhyTheDeviceRefused::of_the_status(status), None);
    }
}

/// Each reason is spelled as Python spells it and reads back as itself.
#[test]
fn each_reason_reads_back_from_its_python_spelling() {
    for why in ModuleHostWhyTheDeviceRefused::EVERY {
        assert_eq!(
            ModuleHostWhyTheDeviceRefused::of_the_python_spelling(why.as_python_spells_it()),
            Some(why)
        );
    }
    assert_eq!(
        ModuleHostWhyTheDeviceRefused::of_the_python_spelling("unplugged"),
        None
    );
}
