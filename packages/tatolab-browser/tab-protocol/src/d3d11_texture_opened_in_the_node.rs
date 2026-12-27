// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A shared Direct3D 11 texture a message hands the node: a named pipe carries no handle, so the
//! host opens one in the node's process and the message names its value there.

#[cfg(windows)]
use std::os::windows::io::{FromRawHandle as _, OwnedHandle};

use serde::{Deserialize, Serialize};
#[cfg(windows)]
use streamlib_surface_client::windows_handles_shared_with_a_client_process::HandleValueInTheClient;

/// One texture a page's paint was copied into, opened in the node's process.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct D3D11TextureOpenedInTheNode {
    /// The same for every paint the host copies into one texture, and never another texture's
    /// within a tab.
    pub shared_texture_number: u64,
    /// The NT handle's value in the node, which closes it; each message opens a new one.
    pub handle_value_in_the_node: u64,
}

impl D3D11TextureOpenedInTheNode {
    /// The handle the host opened here.
    ///
    /// # Safety
    ///
    /// The message came from the host this process connected to, and this is called once for it.
    #[cfg(windows)]
    pub unsafe fn into_the_handle(self) -> OwnedHandle {
        let value = HandleValueInTheClient::from_bits(self.handle_value_in_the_node);
        // SAFETY: the caller's: the host opened this handle here for this message alone.
        unsafe { OwnedHandle::from_raw_handle(value.as_raw_handle()) }
    }
}
