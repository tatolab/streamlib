// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Both ends of the surface-share connection on Linux and Windows: a length-prefixed JSON request
//! and its reply, each carrying the handles its memory and timelines cross as.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
use linux as this_platform;
#[cfg(windows)]
use windows as this_platform;

pub use this_platform::{
    AcceptedSurfaceShareConnection, BorrowedSurfaceShareHandle, OwnedSurfaceShareHandle,
    SurfaceShareConnection, SurfaceShareListener, connect_to_surface_share,
    lend_a_surface_share_handle,
};

/// The most memory planes one surface has: as many as the DRM format modifiers of every format
/// exchanged take, NV12 splitting into two and a four-plane slot covering the rest.
pub const MAX_DMA_BUF_PLANES: usize = 4;

/// The most handles one surface-share message carries: [`MAX_DMA_BUF_PLANES`] planes, then the
/// `produce_done` and `consume_done` timelines.
pub const MAX_SURFACE_SHARE_HANDLES: usize = MAX_DMA_BUF_PLANES + 2;

/// The most bytes of JSON one message holds.
pub(crate) const MAX_SURFACE_SHARE_MESSAGE_BYTES: usize = 1024 * 1024;

/// One request as the service received it.
pub struct ReceivedSurfaceShareRequest {
    /// The request's JSON.
    pub json: Vec<u8>,
    /// The handles that came with it, owned by this process.
    pub handles: Vec<OwnedSurfaceShareHandle>,
    /// How many bytes were read for it.
    pub bytes_read: u64,
}

/// Send one request with `handles`, which stay the caller's, and wait for its reply and the
/// handles that came with that, at most `most_reply_handles` of them.
pub fn send_request_with_handles(
    connection: &SurfaceShareConnection,
    request: &serde_json::Value,
    handles: &[BorrowedSurfaceShareHandle<'_>],
    most_reply_handles: usize,
) -> std::io::Result<(serde_json::Value, Vec<OwnedSurfaceShareHandle>)> {
    if handles.len() > MAX_SURFACE_SHARE_HANDLES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!(
                "a surface-share request carries at most {MAX_SURFACE_SHARE_HANDLES} handles, \
                 not {}",
                handles.len()
            ),
        ));
    }
    this_platform::send_request_with_handles(connection, request, handles, most_reply_handles)
}

fn refuse_a_message_too_long_to_read(json_bytes: usize) -> std::io::Result<()> {
    if json_bytes > MAX_SURFACE_SHARE_MESSAGE_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "Message too large",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
