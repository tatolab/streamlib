// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! `tatolab enable-virtual-camera`: the one-time grant behind the virtual camera's loopback door.

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(unix)]
pub(crate) use unix::run_the_enable_virtual_camera_verb;
#[cfg(windows)]
pub(crate) use windows::run_the_enable_virtual_camera_verb;
