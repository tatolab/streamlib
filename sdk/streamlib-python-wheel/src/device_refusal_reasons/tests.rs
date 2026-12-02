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
