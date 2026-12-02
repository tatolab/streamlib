// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A device that refused a module's open: missing, busy or not permitted, each its own status on
//! the table, raised to the module's Python half as `tatolab.stream.DeviceRefused`.

use crate::module_host_table_abi::{
    MODULE_HOST_TABLE_STATUS_DEVICE_BUSY, MODULE_HOST_TABLE_STATUS_DEVICE_MISSING,
    MODULE_HOST_TABLE_STATUS_DEVICE_NOT_PERMITTED, ModuleHostTableStatus,
};

/// Why a device refused a module's open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ModuleHostWhyTheDeviceRefused {
    /// The device is not attached, or no device of its kind is.
    Missing,
    /// Another holder has the device open.
    Busy,
    /// This runtime is not permitted to open the device.
    NotPermitted,
}

impl ModuleHostWhyTheDeviceRefused {
    /// Every reason, for the tests that read each one.
    pub const EVERY: [Self; 3] = [Self::Missing, Self::Busy, Self::NotPermitted];

    /// The status a verb answers a refusal for this reason with.
    #[must_use]
    pub fn status_on_the_table(self) -> ModuleHostTableStatus {
        match self {
            Self::Missing => MODULE_HOST_TABLE_STATUS_DEVICE_MISSING,
            Self::Busy => MODULE_HOST_TABLE_STATUS_DEVICE_BUSY,
            Self::NotPermitted => MODULE_HOST_TABLE_STATUS_DEVICE_NOT_PERMITTED,
        }
    }

    /// The reason a verb's `status` names; `None` for a status that names no device refusal.
    #[must_use]
    pub fn of_the_status(status: ModuleHostTableStatus) -> Option<Self> {
        Self::EVERY
            .into_iter()
            .find(|why| why.status_on_the_table() == status)
    }

    /// The reason as `tatolab.stream.DeviceRefused` spells it: `missing`, `busy` or
    /// `not_permitted`.
    #[must_use]
    pub fn as_python_spells_it(self) -> &'static str {
        match self {
            Self::Missing => "missing",
            Self::Busy => "busy",
            Self::NotPermitted => "not_permitted",
        }
    }
}

/// `words`, a device's refusal for `why`, raised as `tatolab.stream.DeviceRefused`, so a build
/// that raises it shows the device's own kind on its node; an `OSError` where that class cannot
/// be imported.
#[cfg(feature = "pyo3")]
#[must_use]
pub fn raised_as_a_device_refusal(
    why: ModuleHostWhyTheDeviceRefused,
    words: String,
) -> pyo3::PyErr {
    use pyo3::exceptions::PyOSError;
    use pyo3::prelude::*;

    Python::attach(|python| {
        let raised = python
            .import("tatolab.stream._device_refused")
            .and_then(|module| module.getattr("DeviceRefused"))
            .and_then(|device_refused| {
                device_refused.call1((why.as_python_spells_it(), words.as_str()))
            });
        match raised {
            Ok(device_refused) => PyErr::from_value(device_refused),
            Err(_) => PyOSError::new_err(words),
        }
    })
}

#[cfg(test)]
mod tests {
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
        for status in [-1, 0, 1, 2, 3] {
            assert_eq!(ModuleHostWhyTheDeviceRefused::of_the_status(status), None);
        }
    }
}
