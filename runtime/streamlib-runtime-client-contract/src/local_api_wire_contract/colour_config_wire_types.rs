// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use serde::{Deserialize, Serialize};

/// The `list_colour_config` tool's result: what the OpenColorIO config a project takes its
/// colour from offers, by name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct ListColourConfigToolResult {
    /// The config the project names, or OCIO's ACES studio config by its `ocio://` name where it
    /// names none.
    pub config: String,
    /// The display a picture is shown on unless a node names another.
    pub default_display: String,
    /// The view onto the default display unless a node names another.
    pub default_view: String,
    /// Each colour space, in the config's order.
    pub colour_spaces: Vec<ColourSpaceInAColourConfig>,
    /// Each display, with the views onto it.
    pub displays: Vec<DisplayInAColourConfig>,
    /// Each look.
    pub looks: Vec<LookInAColourConfig>,
}

/// One colour space of an OpenColorIO config.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct ColourSpaceInAColourConfig {
    /// Its name, as a picture names its colour space and a Colour transform takes it.
    pub name: String,
    /// The family the config files it under, such as `ACES` or `Utility`; may be empty.
    pub family: String,
    /// How its values are encoded, such as `scene-linear`, `log` or `sdr-video`; may be empty.
    pub encoding: String,
    /// The other names the config knows it by.
    pub aliases: Vec<String>,
}

/// One display of an OpenColorIO config.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct DisplayInAColourConfig {
    /// Its name, as Output transform and Colour transform take it.
    pub name: String,
    /// The views onto it, by name, the default first.
    pub views: Vec<String>,
}

/// One look of an OpenColorIO config.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct LookInAColourConfig {
    /// Its name, as Colour transform takes it.
    pub name: String,
    /// The colour space it is applied in.
    pub process_space: String,
}
