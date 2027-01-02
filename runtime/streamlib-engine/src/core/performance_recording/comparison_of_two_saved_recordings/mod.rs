// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Two saved recordings side by side: the pictures each finished, how long each node, step and
//! pass took in both, and the input values and packages that differed as they began.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde_json::Value;
use streamlib_runtime_client_contract::local_api_wire_contract::{
    CompareRecordingsToolResult, ComparedInputValues, ComparedPictures, ComparedShaderBuilds,
    ComparedTimesOfRecordedBlocks, InputValueThatDiffers, KindOfARecordedRow, PackageOfARecording,
    PackageThatDiffers, PicturesOfANodeTogether, ShaderBuildsOfARecording, TimesOfRecordedBlocks,
    WorkOfAGraphicsPass,
};

use super::one_block_of_a_saved_recording::{
    median_of, the_time_this_many_in_a_hundred_are_within,
};
use super::pictures_of_a_saved_recording::when_a_node_finished_its_pictures;
use super::questions_of_a_saved_recording::how_many_rows_to_answer;
use super::recording_read_into_memory::{RecordingInMemory, TickOfABlock};
use super::stretch_of_a_saved_recording::PartOfARecording;
use super::totals_of_a_saved_recording::{
    BlocksTogether, blocks_taken_together, first_of_each_name,
    the_longest_each_after_what_it_is_inside_of, time_any_of_them_covers,
};
use super::work_counted_in_a_pass::{
    median_pixel_shader_runs_for_each_million_pixels, median_work_of, pixels_drawn_into,
    work_in_all_of, work_of_both,
};
use super::{InputValuesOfANodeAsARecordingBegan, SavedPerformanceRecordings};
use crate::core::Result;

/// The most characters of an input's value that are answered.
const MOST_CHARACTERS_OF_A_VALUE: usize = 200;

impl SavedPerformanceRecordings {
    /// The recordings `recording_a` and `recording_b` side by side, with the `at_most` nodes,
    /// steps and passes that took the longest in all in either, and as many input values that
    /// differ. A node is the same in both by its id, or by its name when its id is only in one.
    pub fn comparison_of(
        &self,
        recording_a: &str,
        recording_b: &str,
        at_most: Option<u32>,
    ) -> Result<CompareRecordingsToolResult> {
        let at_most = how_many_rows_to_answer(at_most)?;
        let a = self.recording_in_memory(recording_a)?;
        let b = self.recording_in_memory(recording_b)?;
        let input_values = self
            .input_values_it_began_with(recording_a)?
            .zip(self.input_values_it_began_with(recording_b)?)
            .map(|(a, b)| input_values_compared(&a, &b, at_most));
        let nodes = NodesOfTwoRecordings::of(&a, &b);
        let (times, more_times) = times_compared(&a, &b, &nodes, at_most)?;
        let facts_of_a = self.one_as_it_stands(recording_a)?;
        let facts_of_b = self.one_as_it_stands(recording_b)?;
        let packages_that_differ = facts_of_a
            .packages
            .as_deref()
            .zip(facts_of_b.packages.as_deref())
            .map(|(a, b)| packages_that_differ(a, b));
        Ok(CompareRecordingsToolResult {
            a: facts_of_a,
            b: facts_of_b,
            pictures: pictures_compared(&a, &b, &nodes),
            times,
            more_times,
            shader_builds: Some(ComparedShaderBuilds {
                a: shader_builds_of(&a),
                b: shader_builds_of(&b),
            }),
            input_values,
            packages_that_differ,
        })
    }
}

fn shader_builds_of(recording: &RecordingInMemory) -> ShaderBuildsOfARecording {
    let mut builds: Vec<_> = recording
        .rows
        .iter()
        .filter(|row| row.kind == KindOfARecordedRow::ShaderCompiles)
        .flat_map(|row| row.blocks_by_depth.iter().flatten())
        .map(|build| {
            (
                build.began_after_ns,
                build.ended_after_ns(),
                &*recording.names[build.name as usize],
            )
        })
        .collect();
    builds.sort_unstable();
    // One for several nodes is on the row of each.
    builds.dedup();
    ShaderBuildsOfARecording {
        build_count: builds.len() as u32,
        under_way_ns: time_any_of_them_covers(builds.iter().map(|(from, to, _)| (*from, *to))),
    }
}

/// A node as one recording knows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct NodeOfARecording<'a> {
    id: Option<&'a str>,
    name: &'a str,
}

/// For each node of `in_b`, the place in `in_a` of the same one: the one of its id, else one of
/// its name whose id is not in `in_b`.
fn the_same_node_in_a(
    in_a: &[NodeOfARecording<'_>],
    in_b: &[NodeOfARecording<'_>],
) -> Vec<Option<usize>> {
    let place_of_each_id: HashMap<_, _> = (0..)
        .zip(in_a)
        .filter_map(|(place, node)| Some((node.id?, place)))
        .collect();
    let mut same: Vec<_> = in_b
        .iter()
        .map(|node| place_of_each_id.get(node.id?).copied())
        .collect();
    let found_by_id: HashSet<usize> = same.iter().flatten().copied().collect();
    let mut place_of_each_name: HashMap<_, _> = (0..)
        .zip(in_a)
        .filter(|(place, _)| !found_by_id.contains(place))
        .map(|(place, node)| (node.name, place))
        .collect();
    for (same, node) in same.iter_mut().zip(in_b) {
        if same.is_none() {
            *same = place_of_each_name.remove(node.name);
        }
    }
    same
}

/// The nodes that ran in one recording, once each, whichever of its rows they ran on.
struct NodesOfARecording<'a> {
    nodes: Vec<NodeOfARecording<'a>>,
    /// The place in `nodes` of the node of each row that is one's, by the row.
    of_each_row: HashMap<u32, usize>,
}

impl<'a> NodesOfARecording<'a> {
    fn of(recording: &'a RecordingInMemory) -> Self {
        let mut nodes = Vec::new();
        let mut place_of_each = HashMap::new();
        let of_each_row = (0..)
            .zip(&recording.rows)
            .filter(|(_, row)| row.kind == KindOfARecordedRow::Node)
            .map(|(row, held)| {
                let node = NodeOfARecording {
                    id: held.node_id.as_deref(),
                    name: &held.name,
                };
                let place = *place_of_each
                    .entry(node.id.ok_or(node.name))
                    .or_insert_with(|| {
                        nodes.push(node);
                        nodes.len() - 1
                    });
                (row, place)
            })
            .collect();
        Self { nodes, of_each_row }
    }
}

/// A node of either of two recordings: its place among A's nodes, or among B's when it ran in B
/// alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum NodeOfEither {
    OfA(usize),
    OnlyOfB(usize),
}

/// The node of each row that is one's, by the row.
type NodeOfEachRow = HashMap<u32, NodeOfEither>;

struct NodesOfTwoRecordings {
    of_each_row_of_a: NodeOfEachRow,
    of_each_row_of_b: NodeOfEachRow,
}

impl NodesOfTwoRecordings {
    fn of(a: &RecordingInMemory, b: &RecordingInMemory) -> Self {
        let (a, b) = (NodesOfARecording::of(a), NodesOfARecording::of(b));
        let same = the_same_node_in_a(&a.nodes, &b.nodes);
        Self {
            of_each_row_of_a: a
                .of_each_row
                .into_iter()
                .map(|(row, place)| (row, NodeOfEither::OfA(place)))
                .collect(),
            of_each_row_of_b: b
                .of_each_row
                .into_iter()
                .map(|(row, place)| {
                    let node = same[place].map_or(NodeOfEither::OnlyOfB(place), NodeOfEither::OfA);
                    (row, node)
                })
                .collect(),
        }
    }

    /// Whether `row_of_a` is of the node `row_of_b` is.
    fn are_of_one_node(&self, row_of_a: u32, row_of_b: u32) -> bool {
        self.of_each_row_of_a.get(&row_of_a) == self.of_each_row_of_b.get(&row_of_b)
    }

    /// The last row in B of the node of `row_of_a`.
    fn row_in_b_of(&self, row_of_a: u32) -> Option<u32> {
        self.of_each_row_of_b
            .keys()
            .copied()
            .filter(|row_of_b| self.are_of_one_node(row_of_a, *row_of_b))
            .max()
    }
}

/// How much more `b` is than `a`, both of them nanoseconds of one recording.
fn how_much_longer(a: u64, b: u64) -> i64 {
    b as i64 - a as i64
}

fn pictures_compared(
    a: &RecordingInMemory,
    b: &RecordingInMemory,
    nodes: &NodesOfTwoRecordings,
) -> ComparedPictures {
    let of_a = when_a_node_finished_its_pictures(a, None);
    let last_of_b = when_a_node_finished_its_pictures(b, None);
    let row_of_the_same_node_in_b = match (&of_a, &last_of_b) {
        (Some((row_of_a, _)), Some((row_of_b, _)))
            if !nodes.are_of_one_node(*row_of_a, *row_of_b) =>
        {
            nodes.row_in_b_of(*row_of_a)
        }
        _ => None,
    };
    let of_b = match row_of_the_same_node_in_b {
        Some(row) => when_a_node_finished_its_pictures(b, Some(row)),
        None => last_of_b,
    };
    let a = of_a.and_then(|(row, finished)| pictures_together(a, row, &finished));
    let b = of_b.and_then(|(row, finished)| pictures_together(b, row, &finished));
    let both = a.as_ref().zip(b.as_ref());
    ComparedPictures {
        per_second_difference: both.map(|(a, b)| b.per_second - a.per_second),
        median_gap_ns_difference: both
            .map(|(a, b)| how_much_longer(a.median_gap_ns, b.median_gap_ns)),
        ninety_ninth_gap_ns_difference: both
            .map(|(a, b)| how_much_longer(a.ninety_ninth_gap_ns, b.ninety_ninth_gap_ns)),
        a,
        b,
    }
}

/// The pictures the node of `row` finished at each of `finished_after_ns`, in that order; `None`
/// for fewer than two, and for ones all finished at once.
fn pictures_together(
    recording: &RecordingInMemory,
    row: u32,
    finished_after_ns: &[u64],
) -> Option<PicturesOfANodeTogether> {
    let from_first_to_last_ns = finished_after_ns.last()? - finished_after_ns.first()?;
    if from_first_to_last_ns == 0 {
        return None;
    }
    let mut gaps: Vec<_> = finished_after_ns
        .windows(2)
        .map(|two| two[1] - two[0])
        .collect();
    Some(PicturesOfANodeTogether {
        node: recording.rows[row as usize].name.clone(),
        row,
        picture_count: finished_after_ns.len() as u32,
        per_second: gaps.len() as f64 * 1e9 / from_first_to_last_ns as f64,
        longest_gap_ns: gaps.iter().copied().max().unwrap_or(0),
        ninety_ninth_gap_ns: the_time_this_many_in_a_hundred_are_within(&mut gaps, 99),
        median_gap_ns: median_of(&mut gaps),
    })
}

/// What makes blocks of two recordings the same.
#[derive(PartialEq, Eq, Hash)]
struct WhatBlocksOfTwoRecordingsShare<'a> {
    node: Option<NodeOfEither>,
    kind: KindOfARecordedRow,
    inside_of: Option<u32>,
    /// `None` for a node's runs, whose name is the node's and may differ between the two.
    name: Option<&'a str>,
}

/// The blocks of one recording that are the same as some of the other's.
#[derive(Default)]
struct BlocksOfOneSide {
    /// How long those of each tick took together, and each on no tick alone.
    times: Vec<u64>,
    /// The place in `times` of each tick.
    of_each_tick: HashMap<TickOfABlock, usize>,
    /// What the graphics card did in those of each tick that say so, by its place in `times`.
    works: BTreeMap<usize, WorkOfAGraphicsPass>,
    /// How many pixels the pictures drawn into on each of those ticks have in all, by the same
    /// place; `None` where one's is not known.
    pixels: BTreeMap<usize, Option<u64>>,
    block_count: u32,
    lasted_ns_in_all: u64,
    /// What they drew, for passes whose node says.
    drew: BTreeSet<String>,
}

impl BlocksOfOneSide {
    /// Take blocks that lasted `times`, each on its place of `ticks`, in which the graphics card did
    /// `works`, each with its place.
    fn take(
        &mut self,
        times: &[u64],
        ticks: &[Option<TickOfABlock>],
        works: &[(usize, WorkOfAGraphicsPass)],
    ) {
        let mut works = works.iter().peekable();
        for (block, (lasted_ns, tick)) in times.iter().zip(ticks).enumerate() {
            let place = self.take_a_time(*lasted_ns, *tick);
            if let Some((_, work)) = works.next_if(|(of_block, _)| *of_block == block) {
                self.take_the_work_of_a_place(place, work);
                if work.pixel_shader_runs.is_some() {
                    self.take_the_pixels_of_a_place(place, pixels_drawn_into(work));
                }
            }
        }
        self.block_count += times.len() as u32;
    }

    /// Take the blocks of `other` too, those of one tick with this one's of that tick.
    fn take_those_of(&mut self, other: Self) {
        let tick_of_each_place: HashMap<_, _> = other
            .of_each_tick
            .into_iter()
            .map(|(tick, place)| (place, tick))
            .collect();
        for (its_place, lasted_ns) in other.times.into_iter().enumerate() {
            let tick = tick_of_each_place.get(&its_place).copied();
            let place = self.take_a_time(lasted_ns, tick);
            if let Some(work) = other.works.get(&its_place) {
                self.take_the_work_of_a_place(place, work);
            }
            if let Some(pixels) = other.pixels.get(&its_place) {
                self.take_the_pixels_of_a_place(place, *pixels);
            }
        }
        self.block_count += other.block_count;
        self.lasted_ns_in_all += other.lasted_ns_in_all;
        self.drew.extend(other.drew);
    }

    /// Take a time on `tick`, and answer its place: that of the tick's others, or one of its own.
    fn take_a_time(&mut self, lasted_ns: u64, tick: Option<TickOfABlock>) -> usize {
        let place = match tick {
            Some(tick) => *self.of_each_tick.entry(tick).or_insert(self.times.len()),
            None => self.times.len(),
        };
        match self.times.get_mut(place) {
            Some(together) => *together += lasted_ns,
            None => self.times.push(lasted_ns),
        }
        place
    }

    fn take_the_work_of_a_place(&mut self, place: usize, work: &WorkOfAGraphicsPass) {
        self.works
            .entry(place)
            .and_modify(|together| *together = work_of_both(together, work))
            .or_insert(*work);
    }

    fn take_the_pixels_of_a_place(&mut self, place: usize, pixels: Option<u64>) {
        self.pixels
            .entry(place)
            .and_modify(|together| {
                *together = together
                    .zip(pixels)
                    .map(|(one, other)| one.saturating_add(other));
            })
            .or_insert(pixels);
    }

    fn answered(mut self) -> Option<TimesOfRecordedBlocks> {
        let longest_lasted_ns = self.times.iter().copied().max()?;
        Some(TimesOfRecordedBlocks {
            block_count: self.block_count,
            lasted_ns_in_all: self.lasted_ns_in_all,
            ninety_ninth_lasted_ns: the_time_this_many_in_a_hundred_are_within(&mut self.times, 99),
            median_lasted_ns: median_of(&mut self.times),
            longest_lasted_ns,
            graphics_work_in_all: work_in_all_of(self.works.values()),
            median_graphics_work: median_work_of(self.works.values(), self.times.len()),
            median_pixel_shader_runs_for_each_million_pixels:
                median_pixel_shader_runs_for_each_million_pixels(
                    self.pixels
                        .iter()
                        .map(|(place, pixels)| (self.works[place].pixel_shader_runs, *pixels)),
                ),
        })
    }
}

struct BlocksOfBothSides {
    name: String,
    kind: KindOfARecordedRow,
    node: Option<String>,
    inside_of: Option<u32>,
    a: BlocksOfOneSide,
    b: BlocksOfOneSide,
    /// The names of those taken as one, where there are several.
    taken_together: Vec<String>,
}

impl BlocksOfBothSides {
    /// How long those of the side they took the longest on did in all.
    fn lasted_ns(&self) -> u64 {
        self.a.lasted_ns_in_all.max(self.b.lasted_ns_in_all)
    }

    /// Whether they drew something in one and not in the other.
    fn drew_otherwise_in_one(&self) -> bool {
        self.a.drew != self.b.drew
    }

    /// These and the `others` as one, called by the name of whichever took longest, those names
    /// the longest first.
    fn taken_as_one_with(mut self, others: Vec<Self>) -> Self {
        if others.is_empty() {
            return self;
        }
        let mut lasted_ns_of_each = vec![(self.lasted_ns(), self.name)];
        for other in others {
            lasted_ns_of_each.push((other.lasted_ns(), other.name));
            self.a.take_those_of(other.a);
            self.b.take_those_of(other.b);
        }
        lasted_ns_of_each.sort_by_key(|(lasted_ns, _)| Reverse(*lasted_ns));
        let names = lasted_ns_of_each.into_iter().map(|(_, name)| name);
        self.taken_together = names.collect();
        self.name = self.taken_together[0].clone();
        self
    }
}

/// The blocks of two recordings, the same of both together.
#[derive(Default)]
struct BlocksOfTwoRecordings<'a> {
    together: Vec<BlocksOfBothSides>,
    of_each: HashMap<WhatBlocksOfTwoRecordingsShare<'a>, u32>,
}

impl<'a> BlocksOfTwoRecordings<'a> {
    /// Take the blocks of `recording`, whose rows are of `nodes`, into the side `side_of` answers.
    fn take(
        &mut self,
        recording: &'a RecordingInMemory,
        nodes: &NodeOfEachRow,
        side_of: impl Fn(&mut BlocksOfBothSides) -> &mut BlocksOfOneSide,
    ) -> Result<()> {
        let part = PartOfARecording::of(recording, None, None)?;
        let first_of_each_name = first_of_each_name(recording);
        let mut drawn: HashMap<(u32, u32), BTreeSet<&str>> = HashMap::new();
        for ((row, name), drew) in &recording.drawn_by_passes {
            drawn
                .entry((*row, first_of_each_name[*name as usize]))
                .or_default()
                .extend(drew.iter().map(String::as_str));
        }
        let mut place_of_each = Vec::new();
        for BlocksTogether {
            row,
            name,
            inside_of,
            times,
            ticks,
            works,
            lasted_ns_in_the_part,
            ..
        } in blocks_taken_together(recording, part, &first_of_each_name)
        {
            let row_of_its_node = recording.row_of_the_node_of(row);
            let name_of_its_node = row_of_its_node.map(|node| &*recording.rows[node as usize].name);
            let kind = recording.rows[row as usize].kind;
            let drew = drawn.get(&(row, name));
            let name = &*recording.names[name as usize];
            let inside_of = inside_of.map(|around| place_of_each[around as usize]);
            let is_a_run_of_its_node =
                kind == KindOfARecordedRow::Node && name_of_its_node == Some(name);
            let shared = WhatBlocksOfTwoRecordingsShare {
                node: row_of_its_node.and_then(|node| nodes.get(&node).copied()),
                kind,
                inside_of,
                name: (!is_a_run_of_its_node).then_some(name),
            };
            let place = *self.of_each.entry(shared).or_insert_with(|| {
                self.together.push(BlocksOfBothSides {
                    name: name.to_owned(),
                    kind,
                    node: name_of_its_node.map(str::to_owned),
                    inside_of,
                    a: BlocksOfOneSide::default(),
                    b: BlocksOfOneSide::default(),
                    taken_together: Vec::new(),
                });
                self.together.len() as u32 - 1
            });
            place_of_each.push(place);
            let side = side_of(&mut self.together[place as usize]);
            side.take(&times, &ticks, &works);
            side.lasted_ns_in_all += lasted_ns_in_the_part;
            side.drew
                .extend(drew.into_iter().flatten().map(|drew| (*drew).to_owned()));
        }
        Ok(())
    }

    /// The blocks of both, with the passes of a node that drew some of the same things as one,
    /// wherever any of them drew otherwise in one recording than in the other. Those of a node are
    /// left as they are where either recording says nothing of what its passes drew.
    fn with_passes_of_the_same_things_as_one(self) -> Vec<BlocksOfBothSides> {
        let mut node_of_each = vec![None; self.together.len()];
        for (shared, place) in &self.of_each {
            node_of_each[*place as usize] = shared.node;
        }
        let nodes_that_say_in = |side: fn(&BlocksOfBothSides) -> &BlocksOfOneSide| {
            let of_each = node_of_each.iter().zip(&self.together);
            of_each
                .filter(|(_, both)| !side(both).drew.is_empty())
                .map(|(node, _)| *node)
                .collect::<HashSet<_>>()
        };
        let say_in_a = nodes_that_say_in(|both| &both.a);
        let say_in_b = nodes_that_say_in(|both| &both.b);
        // Each place whose blocks may go to an earlier one, and which.
        let mut goes_to: Vec<usize> = (0..self.together.len()).collect();
        let ends_at = |goes_to: &[usize], mut place: usize| {
            while goes_to[place] != place {
                place = goes_to[place];
            }
            place
        };
        let mut first_to_draw = HashMap::new();
        for (place, both) in self.together.iter().enumerate() {
            let node = node_of_each[place];
            if !say_in_a.contains(&node) || !say_in_b.contains(&node) {
                continue;
            }
            for drew in both.a.drew.iter().chain(&both.b.drew) {
                let first = *first_to_draw
                    .entry((node, both.inside_of, drew))
                    .or_insert(place);
                let (one, other) = (ends_at(&goes_to, first), ends_at(&goes_to, place));
                goes_to[one.max(other)] = one.min(other);
            }
        }
        let drew_otherwise: HashSet<usize> = self
            .together
            .iter()
            .enumerate()
            .filter(|(_, both)| both.drew_otherwise_in_one())
            .map(|(place, _)| ends_at(&goes_to, place))
            .collect();
        let mut place_of_each_kept = Vec::with_capacity(self.together.len());
        let mut kept: Vec<(BlocksOfBothSides, Vec<BlocksOfBothSides>)> = Vec::new();
        for (place, mut both) in self.together.into_iter().enumerate() {
            let goes_to = ends_at(&goes_to, place);
            if goes_to == place || !drew_otherwise.contains(&goes_to) {
                place_of_each_kept.push(kept.len() as u32);
                both.inside_of = both
                    .inside_of
                    .map(|around| place_of_each_kept[around as usize]);
                kept.push((both, Vec::new()));
            } else {
                let taken_into = place_of_each_kept[goes_to];
                place_of_each_kept.push(taken_into);
                kept[taken_into as usize].1.push(both);
            }
        }
        kept.into_iter()
            .map(|(one, others)| one.taken_as_one_with(others))
            .collect()
    }
}

/// The `at_most` nodes, steps and passes that took the longest in all in either recording, each
/// after those it is inside of, and whether there are more.
fn times_compared(
    a: &RecordingInMemory,
    b: &RecordingInMemory,
    nodes: &NodesOfTwoRecordings,
    at_most: usize,
) -> Result<(Vec<ComparedTimesOfRecordedBlocks>, bool)> {
    let mut blocks = BlocksOfTwoRecordings::default();
    blocks.take(a, &nodes.of_each_row_of_a, |both| &mut both.a)?;
    blocks.take(b, &nodes.of_each_row_of_b, |both| &mut both.b)?;
    let together = blocks.with_passes_of_the_same_things_as_one();
    let (longest, more) = the_longest_each_after_what_it_is_inside_of(
        together
            .iter()
            .map(|both| (both.lasted_ns(), both.inside_of)),
        at_most,
    );
    let mut together: Vec<_> = together.into_iter().map(Some).collect();
    let times = longest
        .into_iter()
        .filter_map(|place| {
            let both = together[place.its].take()?;
            let (drew_in_a, drew_in_b) = (&both.a.drew, &both.b.drew);
            let both_are_known = !drew_in_a.is_empty() && !drew_in_b.is_empty();
            let drawn_only_in = |one: &BTreeSet<String>, other: &BTreeSet<String>| {
                one.difference(other)
                    .filter(|_| both_are_known)
                    .cloned()
                    .collect()
            };
            let drawn_only_in_a = drawn_only_in(drew_in_a, drew_in_b);
            let drawn_only_in_b = drawn_only_in(drew_in_b, drew_in_a);
            let (a, b) = (both.a.answered(), both.b.answered());
            let sides = a.zip(b);
            Some(ComparedTimesOfRecordedBlocks {
                name: both.name,
                kind: both.kind,
                node: both.node,
                taken_together: both.taken_together,
                drawn_only_in_a,
                drawn_only_in_b,
                inside_of: place.inside_of,
                a,
                b,
                median_lasted_ns_difference: sides
                    .map(|(a, b)| how_much_longer(a.median_lasted_ns, b.median_lasted_ns)),
                ninety_ninth_lasted_ns_difference: sides.map(|(a, b)| {
                    how_much_longer(a.ninety_ninth_lasted_ns, b.ninety_ninth_lasted_ns)
                }),
            })
        })
        .collect();
    Ok((times, more))
}

/// At most `at_most` of what differs between the input values `a` and `b` began with.
fn input_values_compared(
    a: &[InputValuesOfANodeAsARecordingBegan],
    b: &[InputValuesOfANodeAsARecordingBegan],
    at_most: usize,
) -> ComparedInputValues {
    let same = the_same_node_in_a(&as_nodes(a), &as_nodes(b));
    let mut b_of_each_a = vec![None; a.len()];
    let mut nodes_only_in_b = Vec::new();
    for (in_a, node) in same.into_iter().zip(b) {
        match in_a {
            Some(place) => b_of_each_a[place] = Some(node),
            None => nodes_only_in_b.push(node.node.clone()),
        }
    }
    let mut that_differ = Vec::new();
    let mut nodes_only_in_a = Vec::new();
    for (in_a, in_b) in a.iter().zip(b_of_each_a) {
        match in_b {
            Some(in_b) => that_differ.extend(values_that_differ(in_a, in_b)),
            None => nodes_only_in_a.push(in_a.node.clone()),
        }
    }
    let more = that_differ
        .len()
        .max(nodes_only_in_a.len())
        .max(nodes_only_in_b.len())
        > at_most;
    that_differ.truncate(at_most);
    nodes_only_in_a.truncate(at_most);
    nodes_only_in_b.truncate(at_most);
    ComparedInputValues {
        that_differ,
        nodes_only_in_a,
        nodes_only_in_b,
        more,
    }
}

/// Each package that is not the same in `a` as in `b`, or may not be, by name.
fn packages_that_differ(
    a: &[PackageOfARecording],
    b: &[PackageOfARecording],
) -> Vec<PackageThatDiffers> {
    let mut both: BTreeMap<&str, [Option<&PackageOfARecording>; 2]> = BTreeMap::new();
    for (side, packages) in [a, b].into_iter().enumerate() {
        for package in packages {
            both.entry(&package.name).or_default()[side] = Some(package);
        }
    }
    both.into_iter()
        .filter(|(_, [a, b])| a != b || a.is_some_and(is_of_code_nothing_tells))
        .map(|(name, [a, b])| PackageThatDiffers {
            name: name.to_owned(),
            a: a.cloned(),
            b: b.cloned(),
        })
        .collect()
}

/// Whether `package` came from a folder whose code no commit tells.
fn is_of_code_nothing_tells(package: &PackageOfARecording) -> bool {
    package.folder.is_some() && (package.commit.is_none() || package.changed_since_its_commit)
}

fn as_nodes(nodes: &[InputValuesOfANodeAsARecordingBegan]) -> Vec<NodeOfARecording<'_>> {
    nodes
        .iter()
        .map(|node| NodeOfARecording {
            id: Some(&node.node_id),
            name: &node.node,
        })
        .collect()
}

/// Each input of a node whose value `a` and `b` state differently.
fn values_that_differ<'a>(
    a: &'a InputValuesOfANodeAsARecordingBegan,
    b: &'a InputValuesOfANodeAsARecordingBegan,
) -> impl Iterator<Item = InputValueThatDiffers> + 'a {
    let only_in_b = b
        .input_values
        .keys()
        .filter(|input| !a.input_values.contains_key(*input));
    a.input_values
        .keys()
        .chain(only_in_b)
        .filter_map(move |input| {
            let (in_a, in_b) = (a.input_values.get(input), b.input_values.get(input));
            (!are_the_same_values(in_a, in_b)).then(|| InputValueThatDiffers {
                node: a.node.clone(),
                input: input.clone(),
                a: in_a.map(value_as_it_is_answered),
                b: in_b.map(value_as_it_is_answered),
            })
        })
}

/// Whether `a` and `b` are the same value, a whole number the same with a fraction of zero as without.
fn are_the_same_values(a: Option<&Value>, b: Option<&Value>) -> bool {
    match (a, b) {
        (Some(Value::Number(a)), Some(Value::Number(b))) => {
            a == b || ((a.is_f64() || b.is_f64()) && a.as_f64() == b.as_f64())
        }
        (Some(Value::Array(a)), Some(Value::Array(b))) => {
            a.len() == b.len()
                && a.iter()
                    .zip(b)
                    .all(|(a, b)| are_the_same_values(Some(a), Some(b)))
        }
        (Some(Value::Object(a)), Some(Value::Object(b))) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(key, a)| are_the_same_values(Some(a), b.get(key)))
        }
        _ => a == b,
    }
}

/// `value` as JSON text, its start alone and `…` for a long one.
fn value_as_it_is_answered(value: &Value) -> String {
    let mut text = value.to_string();
    if let Some((end, _)) = text.char_indices().nth(MOST_CHARACTERS_OF_A_VALUE) {
        text.truncate(end);
        text.push('…');
    }
    text
}

#[cfg(test)]
mod tests;
