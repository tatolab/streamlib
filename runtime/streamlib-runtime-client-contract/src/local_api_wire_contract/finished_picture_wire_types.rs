// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! When a node of an open project finished each picture, as a client watching it is sent it, and
//! what every node did in one tick.

use serde::{Deserialize, Serialize};

/// `pictures_finished`'s params: the pictures a node of an open project finished that this
/// connection was not sent before.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct PicturesFinishedOnTheWire {
    /// The open project, by project id.
    pub project_id: String,
    /// The node, by the graph `id` the connection named.
    pub node: String,
    /// Whether every picture sent before is let go of: on the first sent after each
    /// `subscribe_finished_pictures`, and after the project started again or the node was renamed.
    pub starts_over: bool,
    /// How long one tick of the project's clock is, in the machine's time; absent for a clock that
    /// steps as fast as it can or faster than real time, which no time between pictures is late
    /// for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tick_ms: Option<f64>,
    /// The pictures.
    pub pictures: FinishedPicturesOnTheWire,
    /// How many more it finished whose graphics the graphics card told no times of.
    pub untimed: u32,
}

/// Pictures a node finished, one column for each fact, each in the order the pictures were
/// finished.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct FinishedPicturesOnTheWire {
    /// When the last of its graphics work was finished on the card, or when the run that made it
    /// ended for one with none, on the machine's monotonic clock.
    pub finished_at_us: Vec<u64>,
    /// The tick of the project's clock it is of; null for a node on an interval of its own, or on
    /// none.
    pub tick: Vec<Option<i64>>,
    /// How many times the project's beat had changed by it: ticks count anew from each change.
    pub beat_epoch: Vec<Option<u64>>,
    /// Whether the project's time was held as it was finished; the project's nodes run on.
    pub while_held: Vec<bool>,
}

/// The `read_project_tick` operation's result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct ReadProjectTickToolResult {
    /// Each node that ran on the tick, by when it began; none for a tick more than a minute old.
    pub nodes: Vec<NodeOfOneTickOnTheWire>,
}

/// What a node did in one tick of its project's clock.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct NodeOfOneTickOnTheWire {
    /// The node, by its graph `id`.
    pub node_id: String,
    /// Its path of names from the project's root.
    pub node: String,
    /// How many runs it had on the tick.
    pub runs: u32,
    /// When the first of them began, on the machine's monotonic clock.
    pub began_at_us: u64,
    /// How long they took together.
    pub took_ms: f64,
    /// The processor time its thread spent in them; absent where the platform does not measure one
    /// run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub processor_ms: Option<f64>,
    /// How long the graphics card took over its work; absent where it had none, the card is not
    /// done with it, or told no times of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graphics_ms: Option<f64>,
}
