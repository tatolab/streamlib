// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Why a device refused, as the engine and the module host table each name it: the one place the
//! two are read as each other.

use streamlib_scope::WhyTheDeviceRefused;
use tatolab_module_sdk::ModuleHostWhyTheDeviceRefused;

/// The engine's reason for `why`, as the module host table names it.
pub(crate) fn the_engines_reason(why: ModuleHostWhyTheDeviceRefused) -> WhyTheDeviceRefused {
    match why {
        ModuleHostWhyTheDeviceRefused::Missing => WhyTheDeviceRefused::Missing,
        ModuleHostWhyTheDeviceRefused::Busy => WhyTheDeviceRefused::Busy,
        ModuleHostWhyTheDeviceRefused::NotPermitted => WhyTheDeviceRefused::NotPermitted,
        ModuleHostWhyTheDeviceRefused::ListNotRead => WhyTheDeviceRefused::ListNotRead,
    }
}

/// The module host table's reason for `why`, as the engine names it.
pub(crate) fn the_module_host_tables_reason(
    why: WhyTheDeviceRefused,
) -> ModuleHostWhyTheDeviceRefused {
    match why {
        WhyTheDeviceRefused::Missing => ModuleHostWhyTheDeviceRefused::Missing,
        WhyTheDeviceRefused::Busy => ModuleHostWhyTheDeviceRefused::Busy,
        WhyTheDeviceRefused::NotPermitted => ModuleHostWhyTheDeviceRefused::NotPermitted,
        WhyTheDeviceRefused::ListNotRead => ModuleHostWhyTheDeviceRefused::ListNotRead,
    }
}

#[cfg(test)]
mod tests;
