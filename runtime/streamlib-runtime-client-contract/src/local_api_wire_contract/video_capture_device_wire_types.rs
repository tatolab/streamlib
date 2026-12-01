// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use serde::{Deserialize, Serialize};

/// The `list_video_capture_devices` operation's result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct ListVideoCaptureDevicesToolResult {
    /// The video backend this machine's runtime opens cameras through: `v4l2`, `avfoundation`,
    /// or `refusing-null` where it found none.
    pub video_backend: String,
    /// Each camera the backend can open, the one an unset `device_id` opens first.
    pub devices: Vec<VideoCaptureDeviceOnTheWire>,
}

/// One camera a Camera Source's `device_id` names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct VideoCaptureDeviceOnTheWire {
    /// What a Camera Source's `device_id` names the camera by.
    pub id: String,
    /// The name a person reads, as the camera's driver reports it.
    pub name: String,
}
