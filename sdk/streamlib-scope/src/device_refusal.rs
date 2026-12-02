// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A device that refused a node: missing, busy or not permitted, a cause outside the node's
//! graph, told apart from a refusal over one of the node's values.

use std::fmt;

/// Why a device refused a node.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WhyTheDeviceRefused {
    /// The device is not attached, or no device of its kind is.
    Missing,
    /// Another holder has the device open.
    Busy,
    /// This runtime is not permitted to open the device.
    NotPermitted,
}

/// A device that refused a node, why, and the words of what refused it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceRefusal {
    /// Why the device refused.
    pub why: WhyTheDeviceRefused,
    /// The words of what refused it, naming the device and what to change.
    pub words: String,
}

impl DeviceRefusal {
    /// The device's refusal for `why`, in `words`.
    pub fn new(why: WhyTheDeviceRefused, words: impl Into<String>) -> Self {
        Self {
            why,
            words: words.into(),
        }
    }
}

impl fmt::Display for DeviceRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.words)
    }
}

impl std::error::Error for DeviceRefusal {}
