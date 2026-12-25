// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Refuses the grant: the loopback device it opens exists on Linux alone.

use crate::TatolabCommandFailure;

/// `tatolab enable-virtual-camera`, with or without `--print`: refused, as neither its files nor
/// its commands mean anything to Windows.
pub(crate) fn run_the_enable_virtual_camera_verb(
    _print_grant_without_installing: bool,
) -> Result<u8, TatolabCommandFailure> {
    Err(TatolabCommandFailure::refused(
        "`tatolab enable-virtual-camera` is Linux-only: the virtual camera is a v4l2loopback \
         device, and this is Windows."
            .to_owned(),
    ))
}
