// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use serde::{Deserialize, Serialize};

/// The `list_color_spaces` tool's result: what the OpenColorIO setup a project takes its
/// color from offers, by name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct ListColorSpacesToolResult {
    /// The setup the project names, or OCIO's ACES studio setup by its `ocio://` name where it
    /// names none.
    pub ocio: String,
    /// The display a picture is shown on unless a node names another.
    pub default_display: String,
    /// The view onto the default display unless a node names another.
    pub default_view: String,
    /// Each color space, in the setup's order.
    pub color_spaces: Vec<ColorSpaceInAnOcio>,
    /// Each display, with the views onto it.
    pub displays: Vec<DisplayInAnOcio>,
    /// Each look.
    pub looks: Vec<LookInAnOcio>,
}

/// One color space of an OpenColorIO setup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct ColorSpaceInAnOcio {
    /// Its name, as a picture names its color space and a Color transform takes it.
    pub name: String,
    /// The category OCIO sorts it under, such as `ACES` or `Utility`; may be empty.
    pub category: String,
    /// How its values are encoded, such as `scene-linear`, `log` or `sdr-video`; may be empty.
    pub encoding: String,
    /// The other names the setup knows it by.
    pub aliases: Vec<String>,
}

/// One display of an OpenColorIO setup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct DisplayInAnOcio {
    /// Its name, as Output transform and Color transform take it.
    pub name: String,
    /// The views onto it, by name, the default first.
    pub views: Vec<String>,
    /// The color space each view writes, by the view's name, such as `sRGB - Display` for an
    /// SDR view onto the sRGB display: what a picture Output transform takes through it names.
    #[serde(default)]
    pub color_space_of_each_view: std::collections::BTreeMap<String, String>,
}

/// One look of an OpenColorIO setup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct LookInAnOcio {
    /// Its name, as Color transform takes it.
    pub name: String,
    /// The color space it is applied in.
    pub process_space: String,
}
