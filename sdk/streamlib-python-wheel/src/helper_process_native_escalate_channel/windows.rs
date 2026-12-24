// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! No channel: a Windows runtime starts no helper yet to hand one to.

use std::sync::Arc;

/// A channel that cannot exist on Windows, as no parent hands one over.
pub(crate) enum HelperProcessNativeEscalateChannel {}

impl HelperProcessNativeEscalateChannel {
    /// `None`, which every caller refuses by name.
    pub(crate) fn of_this_helper_process() -> Option<Arc<Self>> {
        None
    }

    pub(crate) fn request_from_parent(
        &self,
        _op: serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        match *self {}
    }
}
