// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The colour spaces a picture can name, each by the id its frame carries: the module SDK's
//! table, which a Rust module reads and writes too, so there is one table.

pub use tatolab_module_sdk::colour_space_names::{
    AN_8_BIT_PICTURE_S_COLOUR_SPACE, COLOUR_SPACE_NAMES, ColourSpaceEncoding, ColourSpaceName,
    colour_space_of_id, colour_space_of_name,
    refusal_of_a_picture_an_8_bit_display_input_cannot_read,
};

/// The colour space `name` names, its name or an alias OCIO knows it by, refused for a name the
/// table lacks, listing the ones it has.
pub fn colour_space_named(name: &str) -> crate::core::Result<&'static ColourSpaceName> {
    colour_space_of_name(name).ok_or_else(|| {
        crate::core::Error::Configuration(
            tatolab_module_sdk::colour_space_names::refusal_of_a_colour_space_the_table_lacks(name),
        )
    })
}

#[cfg(test)]
mod tests;
