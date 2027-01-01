// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use serde::{Deserialize, Serialize};

/// What the shader of one pass of a node told of one number, every time the pass ran while the
/// recording was made taken together.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct TotalOfARecordedShaderNumber {
    /// The number, by the name its shader tells it by.
    pub number: String,
    /// The pass whose shader told it.
    pub pass: String,
    /// The node whose pass that is, by its path of names.
    pub node: String,
    /// Its UUID; absent for a node that had none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<String>,
    /// How many times the pass ran and told it.
    pub counted_in_passes: u64,
    /// How many times it was told in all: once for each run of the pixel shader that told it.
    pub told: u64,
    /// The average of what was told, in thousandths; absent where one pass told more in all than the
    /// graphics card adds up to, about four billion.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub average_in_thousandths: Option<u64>,
    /// The most that was told at once.
    pub most: u64,
}

/// The `total_recorded_shader_numbers` operation's result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct TotalRecordedShaderNumbersToolResult {
    /// In the order of their nodes and passes, those of one pass by their names.
    pub numbers: Vec<TotalOfARecordedShaderNumber>,
    /// Whether there are more than were asked for.
    pub more: bool,
}
