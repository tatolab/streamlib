// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The runtime's surface share as this wheel reaches it: a Unix socket on
//! Linux, a Mach service on macOS. Each output texture is checked out over it
//! as the texture it was acquired as.

#[cfg(target_os = "linux")]
pub use linux::{
    SurfaceShareConnection, check_out_texture_on_surface_share,
    connect_to_the_runtimes_surface_share,
};
#[cfg(target_os = "macos")]
pub use macos::{
    SurfaceShareConnection, check_out_texture_on_surface_share,
    connect_to_the_runtimes_surface_share,
};

#[cfg(target_os = "linux")]
mod linux {
    use std::os::unix::net::UnixStream;
    use std::path::Path;

    use streamlib_surface_client::{
        CheckedOutSurface, CheckedOutTexture, check_out_surface_on_surface_share,
        connect_to_surface_share_socket,
    };

    const SURFACE_SHARE_SOCKET_ENVIRONMENT_VARIABLE: &str = "STREAMLIB_SURFACE_SOCKET";

    /// A connection to the runtime's surface-share socket.
    pub type SurfaceShareConnection = UnixStream;

    /// Connect to the surface-share socket the runtime named at spawn.
    pub fn connect_to_the_runtimes_surface_share() -> Result<SurfaceShareConnection, String> {
        let surface_share_socket_path = std::env::var_os(SURFACE_SHARE_SOCKET_ENVIRONMENT_VARIABLE)
            .ok_or_else(|| {
                format!(
                    "{SURFACE_SHARE_SOCKET_ENVIRONMENT_VARIABLE} is not set, so no output texture \
                     can be checked out"
                )
            })?;
        connect_to_surface_share_socket(Path::new(&surface_share_socket_path)).map_err(
            |connect_failure| {
                format!("the surface-share socket refused a connection: {connect_failure}")
            },
        )
    }

    /// Check out `surface_id`, refusing one registered as anything but a texture.
    pub fn check_out_texture_on_surface_share(
        surface_share_connection: &SurfaceShareConnection,
        surface_id: &str,
    ) -> Result<CheckedOutTexture, String> {
        match check_out_surface_on_surface_share(surface_share_connection, surface_id)? {
            CheckedOutSurface::Texture(checked_out) => Ok(checked_out),
            CheckedOutSurface::PixelBuffer(_) => Err(format!(
                "output pool surface {surface_id:?} checked out as a pixel buffer, not the \
                 texture it was acquired as"
            )),
        }
    }
}

#[cfg(target_os = "macos")]
mod macos {
    pub use streamlib_surface_client::check_out_texture_on_surface_share;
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
