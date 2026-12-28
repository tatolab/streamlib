// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Tato Studio Camera on Windows, as a DirectShow source filter.
//!
//! Windows loads this DLL into the program that opened the camera: a calling app, a browser, a
//! recorder. So it holds no engine and no GPU, starts one thread while the camera plays and none
//! otherwise, and lets no panic out: every entry that locks, clones or
//! allocates goes through [`com_boundary::stopping_panics`], and the others do nothing that panics.

#[cfg(windows)]
mod camera_filter;
#[cfg(windows)]
mod camera_pin;
#[cfg(windows)]
mod camera_state;
#[cfg(windows)]
mod com_boundary;
#[cfg(windows)]
pub mod dll_entry_points;
#[cfg(windows)]
mod enumerators;
#[cfg(windows)]
mod media_type;
#[cfg(windows)]
mod picture_stream;
#[cfg(windows)]
mod pictures_a_project_sends;
