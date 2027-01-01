// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What the runtime and the camera DLL Windows loads into other programs agree on.
//!
//! The two are separate builds, and either may be the older one. The runtime writes YUY2 pictures
//! into named shared memory ([`shared_picture_memory`]); the DLL reads them back, treating every
//! field as untrusted, and draws each ([`camera_picture`]) in the format the program it is loaded
//! into chose ([`camera_format`]). [`registration`] names the registry entries that list the camera.
//! Nothing here calls Windows, so all of it is tested on any machine.

pub mod camera_format;
pub mod camera_picture;
pub mod registration;
pub mod shared_picture_memory;

/// The camera's name in every picker.
pub const TATO_STUDIO_CAMERA_NAME: &str = "Tato Studio Camera";
