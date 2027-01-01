// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::path::PathBuf;

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;
use streamlib_runtime_client_contract::local_api_wire_contract::{
    ExternalControl, ExternalControlBehavior, ExternalControlTarget,
};
use uuid::Uuid;

use super::{
    AUTHOR_ARGUMENT_DESCRIPTION, IDEMPOTENCY_KEY_ARGUMENT_DESCRIPTION,
    PROJECT_DIRECTORY_ARGUMENT_DESCRIPTION, PROJECT_ID_ARGUMENT_DESCRIPTION,
    ProjectTransactionAuthorArgument,
};

/// The longest `learn_external_control` waits, in seconds.
pub const LONGEST_SECONDS_A_CONTROL_IS_LEARNED_FOR: u32 = 120;

/// How long `learn_external_control` waits when its call names no time, in seconds.
pub const DEFAULT_SECONDS_A_CONTROL_IS_LEARNED_FOR: u32 = 30;

/// `list_external_controls`' params.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListExternalControlsRequest {
    /// The project whose bindings are listed.
    #[serde(default)]
    #[schemars(
        description = "The project whose bindings are listed, by its directory; absent, only the devices and the OSC port are."
    )]
    pub project_directory: Option<PathBuf>,
}

/// `learn_external_control`'s params.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LearnExternalControlRequest {
    /// How long it waits for a control to be moved.
    #[serde(default)]
    #[schemars(
        range(min = 1),
        description = "How many seconds it waits for a control to be moved or pressed, from 1 to 120; 30 when absent."
    )]
    pub seconds: Option<u32>,
    /// The project the control is learned for.
    #[serde(default)]
    #[schemars(
        description = "The folder of the project the control is learned for. Of the keys and events told to a project only its own are then heard, an event no binding names yet among them. Every project's are heard when absent."
    )]
    pub project_directory: Option<PathBuf>,
}

/// `report_external_control_move`'s params.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReportExternalControlMoveRequest {
    /// The one project it moves anything in.
    #[schemars(description = PROJECT_ID_ARGUMENT_DESCRIPTION)]
    pub project_id: String,
    /// The key or the event.
    #[schemars(
        description = "The key or the event: `{\"kind\": \"key\", \"code\": \"KeyW\", \"shift\": true}` with the modifiers held now, or `{\"kind\": \"event\", \"name\": \"goal\"}`."
    )]
    pub control: ExternalControl,
    /// Where it is.
    #[serde(default)]
    #[schemars(
        range(min = 0),
        description = "From 0 to 1, 1 when absent: a key is 1 as it is pressed and 0 as it is let go. An event is a press each time, and its number is how far it pushes what `follow`s it."
    )]
    pub position: Option<f64>,
    /// Who or what moved it.
    #[serde(default)]
    #[schemars(
        description = "Who or what moved it, by a name that stays the same from a press to its release, so one person letting go ends no other's hold; absent, someone at this computer."
    )]
    pub source: Option<String>,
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
        with = "Option<u32>",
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

/// `set_remote_events`' params.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetRemoteEventsRequest {
    /// The project's directory.
    #[schemars(description = PROJECT_DIRECTORY_ARGUMENT_DESCRIPTION)]
    pub project_directory: PathBuf,
    /// Whether the project takes events from other programs.
    #[schemars(description = "Whether the project takes events from other programs.")]
    pub taking: bool,
    /// The TCP port.
    #[serde(default)]
    #[schemars(
        with = "Option<u32>",
        range(min = 1),
        description = "The TCP port, from 1 to 65535, the same for every project, taken as events are turned on; as before when absent, 9010 at first."
    )]
    pub port: Option<u16>,
    /// Whether events from other machines are taken.
    #[serde(default)]
    #[schemars(
        description = "Whether programs on other machines on the network reach the port, the same for every project; as before when absent, only this machine's at first."
    )]
    pub from_other_machines: Option<bool>,
    /// Whether the token is replaced.
    #[serde(default)]
    #[schemars(
        description = "Whether the project's token is replaced, so the one before is refused from now on; `false` when absent. Turning events off and on again replaces it too."
    )]
    pub replace_token: bool,
}

/// `set_external_control_binding`'s params.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetExternalControlBindingRequest {
    /// The project's directory.
    #[schemars(description = PROJECT_DIRECTORY_ARGUMENT_DESCRIPTION)]
    pub project_directory: PathBuf,
    /// The binding replaced.
    #[serde(default)]
    #[schemars(
        description = "The binding to replace whole, by the UUID `list_external_controls` lists it under; absent, one more is made."
    )]
    pub binding: Option<Uuid>,
    /// The control.
    #[schemars(description = "The control, as `learn_external_control` answered it.")]
    pub control: ExternalControl,
    /// What it moves.
    #[schemars(
        description = "What it moves: `{\"kind\": \"input\", \"node\": …, \"input\": …}`, the node by the `id` `graph` lists it under, at any level. `member` names one member of a bundle, and `component` one number of a vector, a color or a rectangle, such as `y`. Or a named action, `{\"kind\": \"action\", \"action\": \"jump\"}`: every Action node that carries the name."
    )]
    pub target: ExternalControlTarget,
    /// What a move or a press does.
    #[schemars(
        description = "What a move or a press does: `follow`, the input is as far between `low` and `high` as the control is between its ends; `toggle`, each press changes it from one to the other; `hold`, it is `high` while the control is pressed; `fire`, each press fires a Trigger input. An action is pressed and let go by `hold`, pressed by one press and let go by the next by `toggle`, tapped by `fire`, and only pushed, from `low` to `high`, by `follow`."
    )]
    pub behavior: ExternalControlBehavior,
    /// The input's value at the control's low end.
    #[serde(default)]
    #[schemars(
        description = "The value at the control's low end, or while it is off, of the type the input takes; absent, the low end of the range the input declares, else 0, `false` or a menu's first option."
    )]
    pub low: Option<Value>,
    /// The input's value at the control's high end.
    #[serde(default)]
    #[schemars(
        description = "The value at the control's high end, or while it is on; absent, the high end of the range the input declares, else 1, `true` or a menu's last option. Less than `low`, the input falls as the control rises."
    )]
    pub high: Option<Value>,
    /// The number the control sends at its low end.
    #[serde(default)]
    #[schemars(
        description = "The number the control sends at its low end, 0 when absent. A MIDI control sends from 0 to 1; an OSC address sends what its sender chose, such as 0 to 255."
    )]
    pub control_low: Option<f64>,
    /// The number the control sends at its high end.
    #[serde(default)]
    #[schemars(description = "The number the control sends at its high end, 1 when absent.")]
    pub control_high: Option<f64>,
    /// Who the change is by.
    #[schemars(description = AUTHOR_ARGUMENT_DESCRIPTION)]
    pub author: Option<ProjectTransactionAuthorArgument>,
    /// The key the caller minted for this gesture.
    #[schemars(description = IDEMPOTENCY_KEY_ARGUMENT_DESCRIPTION)]
    pub idempotency_key: Option<String>,
}

/// `remove_external_control_binding`'s params.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveExternalControlBindingRequest {
    /// The project's directory.
    #[schemars(description = PROJECT_DIRECTORY_ARGUMENT_DESCRIPTION)]
    pub project_directory: PathBuf,
    /// The binding.
    #[schemars(description = "The binding, by the UUID `list_external_controls` lists it under.")]
    pub binding: Uuid,
    /// Who the change is by.
    #[schemars(description = AUTHOR_ARGUMENT_DESCRIPTION)]
    pub author: Option<ProjectTransactionAuthorArgument>,
    /// The key the caller minted for this gesture.
    #[schemars(description = IDEMPOTENCY_KEY_ARGUMENT_DESCRIPTION)]
    pub idempotency_key: Option<String>,
}
