// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The local API's listener, the only one a runtime's control plane has.

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(unix)]
pub(crate) use unix::{RunningLocalApiSocketServer, bind_local_api_socket};
#[cfg(windows)]
pub(crate) use windows::{RunningLocalApiSocketServer, bind_local_api_socket};
