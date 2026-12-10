// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a camera capture is opened with, besides the camera itself.

use tatolab_module_sdk::colour_space_names::ColourSpaceName;

/// The settings `CameraSource` opens a capture with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CameraCaptureSettings {
    /// The widest frame size negotiated.
    pub max_width: u32,
    /// The tallest frame size negotiated.
    pub max_height: u32,
    /// How many converted frames the output pool rotates before reusing a free slot.
    pub output_pool_rotation_depth: u32,
    /// The colour space each frame names, the one the footage was shot in.
    pub input_colour_space: Option<&'static ColourSpaceName>,
}
