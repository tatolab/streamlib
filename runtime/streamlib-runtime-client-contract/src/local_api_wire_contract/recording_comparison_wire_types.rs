// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use serde::{Deserialize, Serialize};

use super::{
    KindOfARecordedRow, PackageOfARecording, SavedRecordingOnTheWire, WorkOfAGraphicsPass,
};

/// The `compare_recordings` operation's result: two recordings side by side. Each difference is
/// B's less A's.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct CompareRecordingsToolResult {
    /// The first recording: its runtime's version, its graphics device and driver, and what the
    /// graphics card said of itself in it.
    pub a: SavedRecordingOnTheWire,
    /// The second.
    pub b: SavedRecordingOnTheWire,
    /// The pictures of the node the comp's picture leaves by in A, and of the same node in B, or of
    /// the one it leaves by in B when A's did not run in it.
    pub pictures: ComparedPictures,
    /// Those that took the longest in all in either, each after those it is inside of.
    pub times: Vec<ComparedTimesOfRecordedBlocks>,
    /// Whether `times` has more than were asked for.
    pub more_times: bool,
    /// How much of each the engine was building shaders in, which slows everything beside it on the
    /// processor; absent from a runtime of an earlier version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shader_builds: Option<ComparedShaderBuilds>,
    /// What the input values were as each began; absent when either recording kept none, as those
    /// an earlier version made did not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_values: Option<ComparedInputValues>,
    /// Each package that is not the same in both, by name, and each installed from a folder whose
    /// code neither a commit tells nor anything else, which may differ though both sides read
    /// alike; absent when either recording does not know its packages.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub packages_that_differ: Option<Vec<PackageThatDiffers>>,
}

/// The shaders built for the project's nodes during each of two recordings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct ComparedShaderBuilds {
    /// Those during A.
    pub a: ShaderBuildsOfARecording,
    /// Those during B.
    pub b: ShaderBuildsOfARecording,
}

/// The shaders compiled and the pipelines made for a project's nodes during one recording, those
/// under way as it began or ended among them, which a recording an earlier version made lacks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct ShaderBuildsOfARecording {
    /// How many there were.
    pub build_count: u32,
    /// How long at least one was under way, in all.
    pub under_way_ns: u64,
}

/// A package of two recorded projects that is not the same in both, or may not be.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct PackageThatDiffers {
    /// Its name.
    pub name: String,
    /// What it was in A; absent when none of A's nodes come from it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub a: Option<PackageOfARecording>,
    /// What it was in B, as `a` states it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub b: Option<PackageOfARecording>,
}

/// The pictures of a node of one recording beside those of a node of another.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct ComparedPictures {
    /// Those in A; absent when it holds fewer than two.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub a: Option<PicturesOfANodeTogether>,
    /// Those in B; absent when it holds fewer than two.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub b: Option<PicturesOfANodeTogether>,
    /// How many more a second B finished; absent, with the two after it, when either side is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub per_second_difference: Option<f64>,
    /// How much longer B's median gap is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub median_gap_ns_difference: Option<i64>,
    /// How much longer the gap 99 in 100 of B's are within is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ninety_ninth_gap_ns_difference: Option<i64>,
}

/// The pictures one node finished in a recording, and the gaps from each to the next.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct PicturesOfANodeTogether {
    /// The node's path of names.
    pub node: String,
    /// The index of the node's row in `read_recording_stretch`'s `rows`, which
    /// `read_recording_pictures` takes too.
    pub row: u32,
    /// How many it finished.
    pub picture_count: u32,
    /// How many it finished a second, from the first to the last.
    pub per_second: f64,
    /// The gap half of them are no longer than.
    pub median_gap_ns: u64,
    /// The gap 99 in 100 of them are no longer than.
    pub ninety_ninth_gap_ns: u64,
    /// The longest gap.
    pub longest_gap_ns: u64,
}

/// The blocks of one name, node and kind, inside of the same others, in two recordings. Passes that
/// drew some of the same things count as one whatever their names, where any of them drew otherwise
/// in one recording than in the other and both say what the node's passes drew.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct ComparedTimesOfRecordedBlocks {
    /// Their name: the node's path of names for its runs, A's where the two differ.
    pub name: String,
    /// What they are.
    pub kind: KindOfARecordedRow,
    /// The path of names of the node they are of, A's where the two differ; absent for none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<String>,
    /// The name of every pass taken as one here, the longest first, where a node's passes drew some
    /// of the same things under other names, as when a group of materials gains one; empty where one
    /// name holds all.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub taken_together: Vec<String>,
    /// What they drew in A and not in B, such as a material, where the node says what its passes
    /// draw and both sides have some.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub drawn_only_in_a: Vec<String>,
    /// What they drew in B and not in A, as `drawn_only_in_a` states it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub drawn_only_in_b: Vec<String>,
    /// The index in `times` of those they are inside of, which is before them; absent for none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inside_of: Option<u32>,
    /// Those in A; absent when it holds none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub a: Option<TimesOfRecordedBlocks>,
    /// Those in B; absent when it holds none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub b: Option<TimesOfRecordedBlocks>,
    /// How much longer B's median is; absent, with the one after it, when either side is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub median_lasted_ns_difference: Option<i64>,
    /// How much longer the time 99 in 100 of B's are within is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ninety_ninth_lasted_ns_difference: Option<i64>,
}

/// How long some blocks of one recording took. Those that were on one tick count together, so a
/// pass drawn several times on each is told by what a tick of it took.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct TimesOfRecordedBlocks {
    /// How many they are.
    pub block_count: u32,
    /// How long they took in all.
    pub lasted_ns_in_all: u64,
    /// The time half of the ticks they were on took no longer than; a block on none is counted alone.
    pub median_lasted_ns: u64,
    /// The time 99 in 100 of those ticks took no longer than.
    pub ninety_ninth_lasted_ns: u64,
    /// How long the longest of those ticks took.
    pub longest_lasted_ns: u64,
    /// The middle one of each count of what the graphics card did on one of those ticks, for passes
    /// of a recording that counts that. A tick they ran on without uploading, or without building,
    /// moving or placing anything for rays, counts as 0 where they did on another.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub median_graphics_work: Option<WorkOfAGraphicsPass>,
    /// Each count of what the graphics card did in them added up, but for the sizes of their pictures,
    /// where the recording has any. It grows with the length of the recording: what tells apart one upload, or one building for rays, from one
    /// each time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graphics_work_in_all: Option<WorkOfAGraphicsPass>,
    /// The middle one of how often the pixel shader ran for each million pixels of the pictures drawn
    /// into, worked out for each of those ticks: 1,000,000 is once for each pixel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub median_pixel_shader_runs_for_each_million_pixels: Option<u64>,
}

/// The input values two recordings began with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct ComparedInputValues {
    /// Each input of a node in both whose value differed as they began.
    pub that_differ: Vec<InputValueThatDiffers>,
    /// The path of names of each node of A's comp that B's did not have.
    pub nodes_only_in_a: Vec<String>,
    /// The path of names of each node of B's comp that A's did not have.
    pub nodes_only_in_b: Vec<String>,
    /// Whether any of the three has more than were asked for.
    pub more: bool,
}

/// An input whose value was one thing as a recording began and another as a second did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct InputValueThatDiffers {
    /// The path of names of the input's node, A's where the two differ.
    pub node: String,
    /// The input.
    pub input: String,
    /// Its value in A as JSON text, its start alone and `…` for a long one, without the members
    /// of a bundle a wire fed; absent when it had none or a wire fed it whole.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub a: Option<String>,
    /// Its value in B, stated as A's is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub b: Option<String>,
}
