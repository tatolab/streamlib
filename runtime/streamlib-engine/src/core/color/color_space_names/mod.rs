// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The color spaces a picture can name, each by the id its frame carries: the module SDK's
//! table, which a Rust module reads and writes too, so there is one table.

pub use tatolab_module_sdk::color_space_names::{
    AN_8_BIT_PICTURE_S_COLOR_SPACE, COLOR_SPACE_NAMES, ColorSpaceEncoding, ColorSpaceName,
    color_space_of_id, color_space_of_name,
    refusal_of_a_picture_an_8_bit_display_input_cannot_read,
};

/// The color space `name` names, its name or an alias OCIO knows it by, refused for a name the
/// table lacks, listing the ones it has.
pub fn color_space_named(name: &str) -> crate::core::Result<&'static ColorSpaceName> {
    color_space_of_name(name).ok_or_else(|| {
        crate::core::Error::Configuration(
            tatolab_module_sdk::color_space_names::refusal_of_a_color_space_the_table_lacks(name),
        )
    })
}

#[cfg(test)]
mod tests;
