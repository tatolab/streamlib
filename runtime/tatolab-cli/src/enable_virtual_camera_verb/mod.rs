// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! `tatolab enable-virtual-camera`: what a machine needs once before a `VirtualCameraSink` shows
//! on it. On Linux the grant behind the loopback door, on Windows Tato Studio Camera registered
//! for the person.

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(unix)]
pub(crate) use unix::run_the_enable_virtual_camera_verb;
#[cfg(windows)]
pub(crate) use windows::run_the_enable_virtual_camera_verb;

/// What the verb is asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EnableVirtualCameraRequest {
    Enable,
    /// `--print`: say what enabling changes, and change nothing.
    PrintWithoutEnabling,
    /// `--remove`: undo it.
    Remove,
}

impl EnableVirtualCameraRequest {
    pub(crate) fn from_flags(print_without_enabling: bool, remove: bool) -> Self {
        if remove {
            Self::Remove
        } else if print_without_enabling {
            Self::PrintWithoutEnabling
        } else {
            Self::Enable
        }
    }
}
