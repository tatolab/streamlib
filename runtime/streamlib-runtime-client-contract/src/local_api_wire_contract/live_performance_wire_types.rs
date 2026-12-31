// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What an open project did in each second, as a client watching it is sent it.

use serde::{Deserialize, Serialize};
use streamlib_node_schema::pin_type::PinType;

/// `live_performance_measured`'s params: seconds of an open project not sent to this connection
/// before, oldest first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct LivePerformanceMeasuredOnTheWire {
    /// The open project, by project id.
    pub project_id: String,
    /// Whether every second and every list sent before is let go of: on the first sent
    /// after each `subscribe_live_performance`, and after the project was loaded again.
    pub starts_over: bool,
    /// Each list of wires `seconds` names that was not sent before.
    pub wire_lists: Vec<MeasuredWiresOnTheWire>,
    /// Each list of nodes `seconds` names that was not sent before.
    pub node_lists: Vec<MeasuredNodesOnTheWire>,
    /// Each list of steps and values `seconds` names that was not sent before.
    pub step_and_value_lists: Vec<MeasuredStepsAndValuesOnTheWire>,
    /// The seconds.
    pub seconds: Vec<LivePerformanceOfOneSecondOnTheWire>,
}

/// The wires of a project between one change of them and the next.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct MeasuredWiresOnTheWire {
    /// What a second names the list by.
    pub wire_list: u64,
    /// Each wire whose messages are counted, in the order a second gives their counts. A wire
    /// carried in or out of a comp is given once, between the nodes it runs between.
    pub counted: Vec<MeasuredWireOnTheWire>,
    /// Each wire no message is sent on, as its value is worked out again at each read.
    pub worked_out_at_each_read: Vec<MeasuredWireOnTheWire>,
}

/// One wire between two running nodes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct MeasuredWireOnTheWire {
    /// The link's id, as `graph` gives it.
    pub link: String,
    /// A number the wire is given as it is made, another when it is made again: counts on either
    /// side of a change of it are not to be subtracted.
    pub made: u64,
    /// The type of what it carries; absent where its output's is not settled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub carries: Option<PinType>,
    /// The output it carries from.
    pub source: EndOfAMeasuredWireOnTheWire,
    /// The input it carries into.
    pub target: EndOfAMeasuredWireOnTheWire,
}

/// One end of a wire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct EndOfAMeasuredWireOnTheWire {
    /// The node, by its graph `id`.
    pub node_id: String,
    /// The node's name in the comp it runs in.
    pub node: String,
    /// The comp it runs in, by the name the project places it under; absent for a node of none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comp: Option<String>,
    /// The port.
    pub port: String,
}

/// What a project did up to the end of one second.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct LivePerformanceOfOneSecondOnTheWire {
    /// When it was measured, on the machine's monotonic clock in microseconds. A rate is a
    /// difference of two seconds' counts over the difference of their `measured_at_us`.
    pub measured_at_us: u64,
    /// The counts of each wire.
    pub wires: WireCountsOfOneSecondOnTheWire,
    /// What each node did in the last whole second before `measured_at_us`.
    pub nodes: NodesOfOneSecondOnTheWire,
    /// What each step a node times came to in that same second, the last value of each name a node
    /// reports values under, and the time of each graphics pass.
    pub steps_and_values: StepsAndValuesOfOneSecondOnTheWire,
    /// How many ticks of the beat the project skipped since the second before, because the
    /// graphics card had as many of its frames under way as it may.
    pub ticks_skipped_for_the_graphics_card: u64,
}

/// The nodes of a project between one change of them and the next.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct MeasuredNodesOnTheWire {
    /// What a second names the list by.
    pub node_list: u64,
    /// Each node, in the order a second gives what they did.
    pub nodes: Vec<MeasuredNodeOnTheWire>,
}

/// One node of a project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct MeasuredNodeOnTheWire {
    /// The node, by its graph `id`.
    pub node_id: String,
    /// The node's name in the comp it runs in.
    pub node: String,
    /// The comp it runs in, by the name the project places it under; absent for a node of none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comp: Option<String>,
    /// Whether it has runs to time.
    pub runs: HowAMeasuredNodeRunsOnTheWire,
}

/// Whether a node has runs of its own to time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum HowAMeasuredNodeRunsOnTheWire {
    /// It is run on each tick or message, and each run is timed.
    OnEachTickOrMessage,
    /// It is worked out inside the runs of the nodes it feeds, so its time is in theirs; for one
    /// that cannot work it out, in a helper the runtime runs for it, whose time is not given.
    InsideTheRunsOfOthers,
    /// It paces itself, as a camera does, so it has no runs.
    OnItsOwn,
    /// It has not started.
    NotStarted,
}

/// What each node of a list did in one second, one column for each figure, each in the order of
/// the list's `nodes`. Every column but the last is null for a node with no runs of its own.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct NodesOfOneSecondOnTheWire {
    /// The list the columns are in the order of.
    pub node_list: u64,
    /// The runs that finished in the second. A longer run is counted in the second it finished in.
    pub runs: Vec<Option<u64>>,
    /// The time half of the runs were within, to about a sixteenth; null where none finished.
    pub median_ms: Vec<Option<f64>>,
    /// The time 99 in 100 of the runs were within, to about a sixteenth; null where none finished.
    pub ninety_ninth_percentile_ms: Vec<Option<f64>>,
    /// The longest run; null where none finished.
    pub longest_ms: Vec<Option<f64>>,
    /// The processor time the node's thread spent on the runs; null where none finished, or where
    /// it was not measured. On Windows, what it spent between them is counted too.
    pub processor_ms: Vec<Option<f64>>,
    /// The ticks of the project's beat the runs went past; 0 for a node run on an interval of its
    /// own or as messages arrive, which has none to skip.
    pub ticks_skipped: Vec<Option<u64>>,
    /// How long the graphics card took over the node's work that completed in the second; null
    /// where none did, or where the card tells no times.
    pub graphics_ms: Vec<Option<f64>>,
}

/// The steps the nodes of a project timed and the values they reported so far, and the passes the
/// graphics card runs for them, between one change of them and the next.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct MeasuredStepsAndValuesOnTheWire {
    /// What a second names the list by.
    pub step_and_value_list: u64,
    /// Each step, in the order a second gives what they came to: a node's together, in the order it
    /// first timed each. A node's steps past 256 names go by `other names`.
    pub steps: Vec<NameANodeGaveOnTheWire>,
    /// Each name a value was reported under, in the order a second gives their last values.
    pub values: Vec<NameANodeGaveOnTheWire>,
    /// Each pass the graphics card ran for a node in the last ten seconds, in the order a second
    /// gives their times: a node's together, in the order it first ran each.
    pub graphics_passes: Vec<NameANodeGaveOnTheWire>,
}

/// The name a node gave a step, a value or a graphics pass.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct NameANodeGaveOnTheWire {
    /// The node, by its graph `id`.
    pub node_id: String,
    /// The name.
    pub name: String,
}

/// What each step and value of a list came to by the end of one second, one column for each figure:
/// every one but the last two in the order of the list's `steps`. A step that raised is not counted.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct StepsAndValuesOfOneSecondOnTheWire {
    /// The list the columns are in the order of.
    pub step_and_value_list: u64,
    /// How many times the step finished in the second.
    pub times: Vec<u64>,
    /// The time half of those were within, to about a sixteenth; null where none finished.
    pub median_ms: Vec<Option<f64>>,
    /// The longest; null where none finished.
    pub longest_ms: Vec<Option<f64>>,
    /// All of them added up, which may be over a second where several ran at once.
    pub total_ms: Vec<f64>,
    /// What of `total_ms` was not spent in other steps inside them. The time of a step given by
    /// `report_timing` is all its own, and is not taken off a step it was spent in.
    pub own_ms: Vec<f64>,
    /// The last value reported under each of the list's `values`, however long ago.
    pub last_value: Vec<f64>,
    /// The average time the graphics card took over each of the list's `graphics_passes`, over the
    /// last second it ran in.
    pub graphics_pass_average_ms: Vec<f64>,
}

/// The counts of each wire of a list at the end of one second, one column for each figure, each in
/// the order of the list's `counted`. Every count is a running total, starting again at zero where
/// it is lower than before. On a wire into a function node that several readers evaluate, each
/// reader's counts are added up, so a message sent once is counted once for each.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct WireCountsOfOneSecondOnTheWire {
    /// The list the columns are in the order of.
    pub wire_list: u64,
    /// The messages sent while its reader was connected.
    pub sent: Vec<u64>,
    /// The messages its reader read.
    pub read: Vec<u64>,
    /// The messages passed over for a newer one.
    pub passed_over: Vec<u64>,
    /// The messages lost on their way to a reader that reads each in turn.
    pub dropped: Vec<u64>,
    /// How old, in milliseconds of project time, the content read last in the second was as it was
    /// read; null where nothing was read in it. Absent, with the one after it, while the project's
    /// time is held, in the second it is carried on in, and while it runs on any clock but real
    /// time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub age_of_the_last_read_ms: Option<Vec<Option<f64>>>,
    /// How old the oldest content read in the second was as it was read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub age_of_the_oldest_read_ms: Option<Vec<Option<f64>>>,
}
