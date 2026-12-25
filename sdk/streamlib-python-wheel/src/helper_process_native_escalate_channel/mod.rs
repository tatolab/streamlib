// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The channel a helper's native code sends escalate requests to its parent
//! over, with no Python on either end of the call.

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(unix)]
pub(crate) use unix::HelperProcessNativeEscalateChannel;
#[cfg(windows)]
pub(crate) use windows::HelperProcessNativeEscalateChannel;
