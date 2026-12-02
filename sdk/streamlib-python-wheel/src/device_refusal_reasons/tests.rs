// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

/// Each reason reads as itself across the two names.
#[test]
fn each_reason_reads_back_as_itself_across_the_engine_and_the_table() {
    for why in ModuleHostWhyTheDeviceRefused::EVERY {
        assert_eq!(the_module_host_tables_reason(the_engines_reason(why)), why);
    }
}

/// The engine and the table spell each reason alike, as `tatolab.stream.DeviceRefused` does.
#[test]
fn each_reason_is_spelled_alike_by_the_engine_and_the_table() {
    for why in WhyTheDeviceRefused::EVERY {
        assert_eq!(
            the_module_host_tables_reason(why).as_python_spells_it(),
            why.as_python_spells_it()
        );
    }
}
