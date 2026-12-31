// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What an open project did over the past hour, a point every ten seconds.

use serde::{Deserialize, Serialize};

use super::EndOfAMeasuredWireOnTheWire;

/// The `read_past_hour` operation's result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct ReadPastHourToolResult {
    /// How long one tick of the project's clock is now, in the machine's time; absent while the
    /// project does not play, and for a clock that steps as fast as it can or faster than real time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tick_ms: Option<f64>,
    /// The points kept, oldest first.
    pub points: PointsOfThePastHourOnTheWire,
    /// Each node asked for that any of them tells of.
    pub nodes: Vec<NodeOverThePastHourOnTheWire>,
    /// Each wire asked for that any of them tells of.
    pub wires: Vec<WireOverThePastHourOnTheWire>,
}

/// The points of the past hour, one column for each fact. A stretch the project was stopped in, or
/// closed, has none.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct PointsOfThePastHourOnTheWire {
    /// When the ten seconds it is of ended, on the machine's monotonic clock.
    pub ended_at_us: Vec<u64>,
    /// The machine's clock time then, in milliseconds since 1970, to label it by.
    pub ended_at_unix_ms: Vec<u64>,
    /// How many of its ten seconds were measured: fewer where the project started or stopped in
    /// them. A rate is a count over this.
    pub seconds_measured: Vec<u32>,
    /// The ticks of the beat the project skipped because the graphics card had as many of its frames
    /// under way as it may.
    pub ticks_skipped_for_the_graphics_card: Vec<u64>,
}

/// What a node did over the past hour, one column for each figure, each in the order of the points
/// and null for a point the node was not running in.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct NodeOverThePastHourOnTheWire {
    /// The node, by its graph `id`.
    pub node_id: String,
    /// The name it last had in the comp it runs in.
    pub node: String,
    /// The comp it runs in, by the name the project places it under; absent for a node of none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comp: Option<String>,
    /// The runs that finished in the ten seconds; 0 too for a node with no runs of its own.
    pub runs: Vec<Option<u32>>,
    /// The time half of the runs of the ten seconds were within, to about a sixteenth; null where
    /// none finished.
    pub median_ms: Vec<Option<f64>>,
    /// The time 99 in 100 of the runs of the ten seconds were within, to about a sixteenth. An
    /// hour's cannot be worked out from these.
    pub ninety_ninth_percentile_ms: Vec<Option<f64>>,
    /// The longest run.
    pub longest_ms: Vec<Option<f64>>,
    /// The processor time the node's thread spent on the runs of one second, on average; null where
    /// it was not measured.
    pub processor_ms_a_second: Vec<Option<f64>>,
    /// How long the graphics card took over the node's work of one second, on average; null where it
    /// had none, or where the card tells no times.
    pub graphics_ms_a_second: Vec<Option<f64>>,
    /// The ticks of the project's beat the runs went past.
    pub ticks_skipped: Vec<Option<u32>>,
    /// The pictures it finished, as `subscribe_finished_pictures` tells of them.
    pub pictures: Vec<Option<u32>>,
    /// The time half of the gaps between one picture and the next were within, to about a
    /// sixteenth; null where there was no gap, and where the card told no times of a picture.
    pub median_gap_ms: Vec<Option<f64>>,
    /// The time 99 in 100 of the gaps were within, to about a sixteenth.
    pub ninety_ninth_percentile_gap_ms: Vec<Option<f64>>,
    /// The longest gap.
    pub longest_gap_ms: Vec<Option<f64>>,
    /// Each value it reported, by name.
    pub values: Vec<ValueOverThePastHourOnTheWire>,
}

/// A value a node reported over the past hour.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct ValueOverThePastHourOnTheWire {
    /// The name the node reports it under.
    pub name: String,
    /// The last it had reported by the end of each point, however long before, to about seven
    /// digits; null for a point the node was not running in, or had not reported it by.
    pub last_value: Vec<Option<f64>>,
}

/// What became of a wire's messages over the past hour, one column for each figure, each in the
/// order of the points and null for a point the wire was not there in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct WireOverThePastHourOnTheWire {
    /// The link's id, as `graph` last gave it.
    pub link: String,
    /// The output it carries from.
    pub source: EndOfAMeasuredWireOnTheWire,
    /// The input it carries into.
    pub target: EndOfAMeasuredWireOnTheWire,
    /// The messages sent in the ten seconds.
    pub sent: Vec<Option<u32>>,
    /// The messages its reader read.
    pub read: Vec<Option<u32>>,
    /// The messages passed over for a newer one.
    pub passed_over: Vec<Option<u32>>,
    /// The messages lost on their way.
    pub dropped: Vec<Option<u32>>,
    /// How old, in milliseconds of project time, the content read last in a second was as it was
    /// read: the middle one of the ten seconds. Null where nothing was read, and while the project's
    /// time was held or ran on any clock but real time.
    pub median_age_ms: Vec<Option<f64>>,
    /// How old the oldest content read was.
    pub longest_age_ms: Vec<Option<f64>>,
}
