// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The runtime's surface share as this wheel reaches it: a Unix socket on
//! Linux, a named pipe on Windows, a Mach service on macOS.

#[cfg(any(target_os = "linux", target_os = "windows"))]
pub use linux_and_windows::{SurfaceShareConnection, connect_to_the_runtimes_surface_share};
#[cfg(target_os = "macos")]
pub use macos::{SurfaceShareConnection, connect_to_the_runtimes_surface_share};

#[cfg(any(target_os = "linux", target_os = "windows"))]
mod linux_and_windows {
    use std::path::Path;

    pub use streamlib_surface_client::SurfaceShareConnection;
    use streamlib_surface_client::connect_to_surface_share;

    const SURFACE_SHARE_SOCKET_ENVIRONMENT_VARIABLE: &str = "STREAMLIB_SURFACE_SOCKET";

    /// Connect to the surface-share socket or pipe the runtime named at spawn.
    pub fn connect_to_the_runtimes_surface_share() -> Result<SurfaceShareConnection, String> {
        let surface_share_socket_path = std::env::var_os(SURFACE_SHARE_SOCKET_ENVIRONMENT_VARIABLE)
            .ok_or_else(|| {
                format!(
                    "{SURFACE_SHARE_SOCKET_ENVIRONMENT_VARIABLE} is not set, so no output texture \
                     can be checked out"
                )
            })?;
        connect_to_surface_share(Path::new(&surface_share_socket_path)).map_err(|connect_failure| {
            format!("the runtime's surface share refused a connection: {connect_failure}")
        })
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use streamlib_surface_client::{
        SURFACE_SHARE_MACH_SERVICE_ENVIRONMENT_VARIABLE, SurfaceShareMachServiceConnection,
    };

    /// How long the service may take to answer the connect handshake.
    const SURFACE_SHARE_HANDSHAKE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

    /// A connection to the runtime's surface-share Mach service.
    pub type SurfaceShareConnection = SurfaceShareMachServiceConnection;

    /// Connect to the surface-share Mach service the runtime named at spawn.
    pub fn connect_to_the_runtimes_surface_share() -> Result<SurfaceShareConnection, String> {
        let service_name =
            std::env::var(SURFACE_SHARE_MACH_SERVICE_ENVIRONMENT_VARIABLE).map_err(|_| {
                format!(
                    "{SURFACE_SHARE_MACH_SERVICE_ENVIRONMENT_VARIABLE} is not set, so no output \
                     texture can be checked out"
                )
            })?;
        SurfaceShareMachServiceConnection::connect(&service_name, SURFACE_SHARE_HANDSHAKE_TIMEOUT)
            .map_err(|connect_failure| {
                format!(
                    "the surface-share Mach service {service_name:?} refused a connection: \
                     {connect_failure}"
                )
            })
    }
}
