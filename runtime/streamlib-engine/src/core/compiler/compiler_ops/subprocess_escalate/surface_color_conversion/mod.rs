// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The color conversion a helper process asks the engine to run.

#[cfg(all(test, target_os = "linux"))]
mod a_conversion_signals_its_completion_tests;
#[cfg(all(test, target_os = "linux"))]
mod decoded_main10_picture_tests;
mod surface_color_conversion_op;
#[cfg(all(test, any(target_os = "linux", target_os = "windows")))]
mod tests;
#[cfg(all(test, target_os = "windows"))]
mod windows_d3d11_texture_conversion_tests;

pub(super) use surface_color_conversion_op::handle_convert_surface_into;
