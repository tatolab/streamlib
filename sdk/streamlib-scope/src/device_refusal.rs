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

impl WhyTheDeviceRefused {
    /// Every reason, for the tests that read each one.
    pub const EVERY: [Self; 3] = [Self::Missing, Self::Busy, Self::NotPermitted];

    /// The reason as `tatolab.stream.DeviceRefused` spells it: `missing`, `busy` or
    /// `not_permitted`.
    #[must_use]
    pub const fn as_python_spells_it(self) -> &'static str {
        match self {
            Self::Missing => "missing",
            Self::Busy => "busy",
            Self::NotPermitted => "not_permitted",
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

#[cfg(test)]
mod tests {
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
}
