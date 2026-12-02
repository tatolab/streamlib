// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A device that refused a module's open: missing, busy, not permitted, or not looked up since the
//! system could not list its devices, each its own status on the table, raised to the module's
//! Python half as `tatolab.stream.DeviceRefused` and read back from it.

use crate::module_host_table_abi::{
    MODULE_HOST_TABLE_STATUS_DEVICE_BUSY, MODULE_HOST_TABLE_STATUS_DEVICE_LIST_NOT_READ,
    MODULE_HOST_TABLE_STATUS_DEVICE_MISSING, MODULE_HOST_TABLE_STATUS_DEVICE_NOT_PERMITTED,
    ModuleHostTableStatus,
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
    /// The system failed a read of its device list, so the device could not be looked up.
    ListNotRead,
}

impl ModuleHostWhyTheDeviceRefused {
    /// Every reason, for the tests that read each one.
    pub const EVERY: [Self; 4] = [
        Self::Missing,
        Self::Busy,
        Self::NotPermitted,
        Self::ListNotRead,
    ];

    /// The status a verb answers a refusal for this reason with.
    #[must_use]
    pub fn status_on_the_table(self) -> ModuleHostTableStatus {
        match self {
            Self::Missing => MODULE_HOST_TABLE_STATUS_DEVICE_MISSING,
            Self::Busy => MODULE_HOST_TABLE_STATUS_DEVICE_BUSY,
            Self::NotPermitted => MODULE_HOST_TABLE_STATUS_DEVICE_NOT_PERMITTED,
            Self::ListNotRead => MODULE_HOST_TABLE_STATUS_DEVICE_LIST_NOT_READ,
        }
    }

    /// The reason a verb's `status` names; `None` for a status that names no device refusal.
    #[must_use]
    pub fn of_the_status(status: ModuleHostTableStatus) -> Option<Self> {
        Self::EVERY
            .into_iter()
            .find(|why| why.status_on_the_table() == status)
    }

    /// The reason as `tatolab.stream.DeviceRefused` spells it: `missing`, `busy`,
    /// `not_permitted` or `list_not_read`.
    #[must_use]
    pub fn as_python_spells_it(self) -> &'static str {
        match self {
            Self::Missing => "missing",
            Self::Busy => "busy",
            Self::NotPermitted => "not_permitted",
            Self::ListNotRead => "list_not_read",
        }
    }

    /// The reason `tatolab.stream.DeviceRefused` spells as `spelled`; `None` for a spelling that
    /// names no reason.
    #[must_use]
    pub fn of_the_python_spelling(spelled: &str) -> Option<Self> {
        Self::EVERY
            .into_iter()
            .find(|why| why.as_python_spells_it() == spelled)
    }
}

/// The module `tatolab.stream.DeviceRefused` is defined in.
pub const DEVICE_REFUSED_PYTHON_MODULE: &str = "tatolab.stream._device_refused";

/// `tatolab.stream.DeviceRefused` as this interpreter has loaded it; `None` while nothing has
/// imported `tatolab.stream`.
///
/// Read from `sys.modules` and never imported: a device refusal is raised and recognised on a
/// scope's worker, where an import could deadlock against the node's own import of
/// `tatolab.stream` on another thread, and a node that opens a device has imported it.
#[cfg(feature = "pyo3")]
fn device_refused_class(python: pyo3::Python<'_>) -> Option<pyo3::Bound<'_, pyo3::PyAny>> {
    use pyo3::prelude::*;

    python
        .import("sys")
        .ok()?
        .getattr("modules")
        .ok()?
        .get_item(DEVICE_REFUSED_PYTHON_MODULE)
        .ok()?
        .getattr("DeviceRefused")
        .ok()
}

/// `words`, a device's refusal for `why`, raised as `tatolab.stream.DeviceRefused`, so a build
/// that raises it shows the device's own kind on its node; an `OSError` while that class is not
/// loaded.
#[cfg(feature = "pyo3")]
#[must_use]
pub fn raised_as_a_device_refusal(
    why: ModuleHostWhyTheDeviceRefused,
    words: String,
) -> pyo3::PyErr {
    use pyo3::exceptions::PyOSError;
    use pyo3::prelude::*;

    Python::attach(|python| {
        match device_refused_class(python).and_then(|class| {
            class
                .call1((why.as_python_spells_it(), words.as_str()))
                .ok()
        }) {
            Some(device_refused) => PyErr::from_value(device_refused),
            None => PyOSError::new_err(words),
        }
    })
}

/// The reason and words `raised` carries when it is a `tatolab.stream.DeviceRefused`; `None` for
/// any other exception, and for one whose `why` names no reason.
#[cfg(feature = "pyo3")]
#[must_use]
pub fn the_device_refusal_raised(
    python: pyo3::Python<'_>,
    raised: &pyo3::PyErr,
) -> Option<(ModuleHostWhyTheDeviceRefused, String)> {
    use pyo3::prelude::*;

    let raised = raised.value(python);
    if !raised.is_instance(&device_refused_class(python)?).ok()? {
        return None;
    }
    let why = ModuleHostWhyTheDeviceRefused::of_the_python_spelling(
        &raised.getattr("why").ok()?.extract::<String>().ok()?,
    )?;
    let words = raised.getattr("words").ok()?.extract::<String>().ok()?;
    Some((why, words))
}

#[cfg(test)]
mod tests;
