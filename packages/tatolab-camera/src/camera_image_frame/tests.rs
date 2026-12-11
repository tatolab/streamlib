// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use tatolab_module_sdk::MODULE_HOST_NO_COLOR_SPACE;
use tatolab_module_sdk::color_space_names::color_space_of_name;

#[test]
fn a_camera_frame_names_the_color_space_its_footage_was_shot_in() {
    let s_log3 = color_space_of_name("S-Log3 S-Gamut3.Cine").unwrap();
    let color = CapturedFrameColorDescription::default();
    let named = image_frame_of_a_converted_frame(1920, 1080, &color, Some(s_log3)).unwrap();
    assert_eq!(named.color_space, s_log3.id);
    let unnamed = image_frame_of_a_converted_frame(1920, 1080, &color, None).unwrap();
    assert_eq!(unnamed.color_space, MODULE_HOST_NO_COLOR_SPACE);
}
