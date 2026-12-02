// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// The `describe_runtime` tool's result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct DescribeRuntimeToolResult {
    /// The runtime's crate version.
    pub version: String,
    /// `<crate version>+<git sha>.<per-build nonce>`, the build the helper check compares.
    pub build_id: String,
    /// Monotonic milliseconds since this runtime's engine started; a restart resets it.
    pub up_for_ms: u64,
    /// The folder the runtime's own log is written to, absolute for `tatolabd`; `None` when it
    /// keeps none.
    pub runtime_log_directory: Option<PathBuf>,
    /// The machine's name, the first part of `<machine>/<stream id>/<node>/<port>`: the name
    /// `graph` gives every loaded stream's graph under.
    pub machine: String,
    /// Tato Studio Camera's state on this machine, which says what the person must do before a
    /// `VirtualCameraSink` can feed it. Optional on the wire, so a client reads a runtime older
    /// than contract revision 5.4, which leaves it out, as one that carries no camera.
    #[serde(default)]
    pub tato_studio_camera: TatoStudioCameraStateOnTheWire,
}

/// Tato Studio Camera's state: macOS's answer to the runtime's request to turn its Camera
/// Extension on, checked against whether the camera's device is actually there.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum TatoStudioCameraStateOnTheWire {
    /// This runtime carries no Camera Extension: it runs on Linux, or outside Tato Studio's
    /// helper on macOS.
    #[default]
    NotCarried,
    /// macOS is still turning it on, or the runtime is turning it off and on again because its
    /// device did not appear.
    TurningOn,
    /// macOS waits for the person to allow it in System Settings.
    WaitingForApproval,
    /// macOS turns it on only after the Mac restarts.
    WaitingForRestart,
    /// macOS said it is on, yet its device never appeared, even after the runtime turned it off
    /// and on again; the person turns it off and on in System Settings.
    NotRunning,
    /// macOS refused to turn it on.
    Refused {
        /// What macOS said, and what the person can do about it.
        because: String,
    },
    /// Its device is there, so a `VirtualCameraSink` can feed it.
    Running,
}

/// The port the loopback HTTP listener binds on `127.0.0.1` when nothing names another; on macOS
/// its bind is the machine runtime lock.
pub const LOOPBACK_HTTP_LISTENER_DEFAULT_PORT: u16 = 4446;

/// The loopback HTTP listener's route answering the pid of the process serving it, as a
/// [`MachineRuntimeLockHolderPidAnswer`].
pub const MACHINE_RUNTIME_LOCK_HOLDER_ROUTE_PATH: &str = "/machine-runtime-lock-holder";

/// `GET` [`MACHINE_RUNTIME_LOCK_HOLDER_ROUTE_PATH`]'s answer: the serving process's pid, which a
/// prober names through the kernel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct MachineRuntimeLockHolderPidAnswer {
    /// The pid of the process serving the loopback HTTP listener.
    pub pid: i32,
}
