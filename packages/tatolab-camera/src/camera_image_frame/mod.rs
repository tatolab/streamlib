// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The Image frame this camera publishes on `video`: a converted frame named by
//! its output-pool slot, with the color it was captured in.

use tatolab_module_sdk::color_space_names::{ColorSpaceName, color_space_id_of};
use tatolab_module_sdk::{
    ModuleHostImageFrame, ModuleHostSurface, ModuleHostTablePayloadDescriptor,
};

use crate::camera_frame_publication::CONVERTED_FRAME_TEXTURE_FORMAT;
use crate::captured_frame_color_description::CapturedFrameColorDescription;

/// The Image frame descriptor of `converted_frame_texture`, a texture from the
/// converted-frame pool, captured in `color`, naming `color_space`, the one the footage was shot
/// in.
pub fn image_frame_payload_descriptor_of_a_converted_frame(
    converted_frame_texture: &ModuleHostSurface,
    width: u32,
    height: u32,
    color: &CapturedFrameColorDescription,
    color_space: Option<&ColorSpaceName>,
) -> Result<ModuleHostTablePayloadDescriptor, String> {
    let image_frame = image_frame_of_a_converted_frame(width, height, color, color_space)?;
    let gpu_pool_slot_frame = converted_frame_texture
        .gpu_pool_slot_frame()
        .map_err(|refusal| refusal.to_string())?;
    image_frame
        .payload_descriptor_in_the_slot(&gpu_pool_slot_frame)
        .map_err(|refusal| refusal.to_string())
}

/// The Image frame a converted frame is, captured in `color`, naming `color_space`.
fn image_frame_of_a_converted_frame(
    width: u32,
    height: u32,
    color: &CapturedFrameColorDescription,
    color_space: Option<&ColorSpaceName>,
) -> Result<ModuleHostImageFrame, String> {
    let texture_format =
        ModuleHostImageFrame::texture_format_of_the_wire_name(CONVERTED_FRAME_TEXTURE_FORMAT)
            .ok_or_else(|| format!("{CONVERTED_FRAME_TEXTURE_FORMAT:?} names no texture format"))?;
    Ok(ModuleHostImageFrame {
        width,
        height,
        texture_format,
        color: color.image_frame_h273_color(),
        color_space: color_space_id_of(color_space),
    })
}

#[cfg(test)]
mod tests;
