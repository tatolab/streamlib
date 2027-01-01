// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use schemars::JsonSchema;
use serde::Deserialize;

/// The longest `learn_external_control` waits, in seconds.
pub const LONGEST_SECONDS_A_CONTROL_IS_LEARNED_FOR: u32 = 120;

/// How long `learn_external_control` waits when its call names no time, in seconds.
pub const DEFAULT_SECONDS_A_CONTROL_IS_LEARNED_FOR: u32 = 30;

/// `list_external_controls`' params: none.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListExternalControlsRequest {}

/// `learn_external_control`'s params.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LearnExternalControlRequest {
    /// How long it waits for a control to be moved.
    #[serde(default)]
    #[schemars(
        range(min = 1, max = 120),
        description = "How many seconds it waits for a control to be moved or pressed, from 1 to 120; 30 when absent."
    )]
    pub seconds: Option<u32>,
}

/// `set_osc_listening`'s params.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetOscListeningRequest {
    /// Whether OSC messages are listened for.
    #[schemars(description = "Whether OSC messages are listened for.")]
    pub listening: bool,
    /// The UDP port.
    #[serde(default)]
    #[schemars(
        range(min = 1),
        description = "The UDP port, from 1 to 65535; as before when absent, 9000 at first."
    )]
    pub port: Option<u16>,
    /// Whether messages from other machines are taken.
    #[serde(default)]
    #[schemars(
        description = "Whether messages from other machines on the network are taken, which lets any of them move what a person joined to an OSC address; as before when absent, only this machine's at first."
    )]
    pub from_other_machines: Option<bool>,
}
