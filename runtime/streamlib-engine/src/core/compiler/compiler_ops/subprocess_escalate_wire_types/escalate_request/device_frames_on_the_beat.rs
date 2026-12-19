// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use serde::{Deserialize, Serialize};

/// The helper's node is about to write the frame of place `sequence` in its device's sequence,
/// captured at machine monotonic `capture_machine_ns`: the tick to write it on, when the
/// project's beat source names this node.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestDecideTheBeatTickOfADeviceFrame {
    /// The frame's place in its device's sequence.
    pub(crate) sequence: u64,

    /// When the device captured the frame, on the machine's monotonic clock, in nanoseconds.
    pub(crate) capture_machine_ns: i64,

    /// Correlates request with response. UUID string.
    pub(crate) request_id: String,
}

/// The helper's node wrote the frame it was told the tick `tick_index` of.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestReportTheDeviceFrameWritten {
    /// The tick the frame was written on.
    pub(crate) tick_index: i64,

    /// Correlates request with response. UUID string.
    pub(crate) request_id: String,
}
