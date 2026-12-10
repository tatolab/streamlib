// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The Image frame this camera publishes on `video`: a converted frame named by
//! its output-pool slot, with the colour it was captured in.

use tatolab_module_sdk::colour_space_names::{ColourSpaceName, colour_space_id_of};
use tatolab_module_sdk::{
    ModuleHostImageFrame, ModuleHostSurface, ModuleHostTablePayloadDescriptor,
};

use crate::camera_frame_publication::CONVERTED_FRAME_TEXTURE_FORMAT;
use crate::captured_frame_colour_description::CapturedFrameColourDescription;

/// The Image frame descriptor of `converted_frame_texture`, a texture from the
/// converted-frame pool, captured in `colour`, naming `colour_space`, the one the footage was shot
/// in.
pub fn image_frame_payload_descriptor_of_a_converted_frame(
    converted_frame_texture: &ModuleHostSurface,
    width: u32,
    height: u32,
    colour: &CapturedFrameColourDescription,
    colour_space: Option<&ColourSpaceName>,
) -> Result<ModuleHostTablePayloadDescriptor, String> {
    let image_frame = image_frame_of_a_converted_frame(width, height, colour, colour_space)?;
    let gpu_pool_slot_frame = converted_frame_texture
        .gpu_pool_slot_frame()
        .map_err(|refusal| refusal.to_string())?;
    image_frame
        .payload_descriptor_in_the_slot(&gpu_pool_slot_frame)
        .map_err(|refusal| refusal.to_string())
}

/// The Image frame a converted frame is, captured in `colour`, naming `colour_space`.
fn image_frame_of_a_converted_frame(
    width: u32,
    height: u32,
    colour: &CapturedFrameColourDescription,
    colour_space: Option<&ColourSpaceName>,
) -> Result<ModuleHostImageFrame, String> {
    let texture_format =
        ModuleHostImageFrame::texture_format_of_the_wire_name(CONVERTED_FRAME_TEXTURE_FORMAT)
            .ok_or_else(|| format!("{CONVERTED_FRAME_TEXTURE_FORMAT:?} names no texture format"))?;
    Ok(ModuleHostImageFrame {
        width,
        height,
        texture_format,
        colour: colour.image_frame_h273_colour(),
        colour_space: colour_space_id_of(colour_space),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tatolab_module_sdk::MODULE_HOST_NO_COLOUR_SPACE;
    use tatolab_module_sdk::colour_space_names::colour_space_of_name;

    #[test]
    fn a_camera_frame_names_the_colour_space_its_footage_was_shot_in() {
        let s_log3 = colour_space_of_name("S-Log3 S-Gamut3.Cine").unwrap();
        let colour = CapturedFrameColourDescription::default();
        let named = image_frame_of_a_converted_frame(1920, 1080, &colour, Some(s_log3)).unwrap();
        assert_eq!(named.colour_space, s_log3.id);
        let unnamed = image_frame_of_a_converted_frame(1920, 1080, &colour, None).unwrap();
        assert_eq!(unnamed.colour_space, MODULE_HOST_NO_COLOUR_SPACE);
    }
}
