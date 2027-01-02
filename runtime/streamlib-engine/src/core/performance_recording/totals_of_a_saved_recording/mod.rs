// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What the time of a saved recording went to: each node's runs, its steps inside of them, its passes
//! on the graphics card, its waits and shader compiles, each kind of block together.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

use streamlib_runtime_client_contract::local_api_wire_contract::{
    KindOfARecordedRow, TotalOfRecordedBlocks, TotalRecordedBlocksToolResult, WorkOfAGraphicsPass,
};

use super::SavedPerformanceRecordings;
use super::one_block_of_a_saved_recording::median_of;
use super::questions_of_a_saved_recording::how_many_rows_to_answer;
use super::recording_read_into_memory::messages_between_blocks::BlockByItsPlace;
use super::recording_read_into_memory::{BlockInMemory, RecordingInMemory, TickOfABlock};
use super::stretch_of_a_saved_recording::PartOfARecording;
use super::work_counted_in_a_pass::{
    median_pixel_shader_runs_for_each_million_pixels, median_work_of, pixels_drawn_into,
    work_in_all_of,
};
use crate::core::Result;

impl SavedPerformanceRecordings {
    /// The blocks that ran on the part `from_ns` to `to_ns` of the recording `recording_id`, all of
    /// it for `None`, those of one name inside of the same others together: the `at_most` that
    /// took the longest in all, each after those it is inside of.
    pub fn totals_of_blocks(
        &self,
        recording_id: &str,
        from_ns: Option<u64>,
        to_ns: Option<u64>,
        at_most: Option<u32>,
    ) -> Result<TotalRecordedBlocksToolResult> {
        let at_most = how_many_rows_to_answer(at_most)?;
        let recording = self.recording_in_memory(recording_id)?;
        let part = PartOfARecording::of(&recording, from_ns, to_ns)?;
        Ok(totals_in(&recording, part, at_most))
    }
}

/// How long after a run a step of it may end: a recording rounds the times of short blocks up.
const A_STEP_ENDS_WITH_ITS_RUN_WITHIN_NS: u64 = 1_000;

/// The blocks of one name, node and kind, inside of the same others.
pub(super) struct BlocksTogether {
    /// The first row any of them is on.
    pub(super) row: u32,
    pub(super) name: u32,
    /// The place of those they are inside of, which is before their own.
    pub(super) inside_of: Option<u32>,
    /// How long each took, whole.
    pub(super) times: Vec<u64>,
    /// The tick each was on, in the order of `times`.
    pub(super) ticks: Vec<Option<TickOfABlock>>,
    /// What the graphics card did in each that says so, with its place in `times`.
    pub(super) works: Vec<(usize, WorkOfAGraphicsPass)>,
    pub(super) lasted_ns_in_the_part: u64,
    /// Which of them each of those inside was in, and from when to when it was on the part.
    those_inside: Vec<(u32, u64, u64)>,
}

impl BlocksTogether {
    /// How long some block inside of each was running, once where several of the same one's were.
    fn time_of_those_inside(&mut self) -> u64 {
        self.those_inside.sort_unstable();
        self.those_inside
            .chunk_by(|(one, ..), (other, ..)| one == other)
            .map(|inside_of_one| {
                time_any_of_them_covers(
                    inside_of_one
                        .iter()
                        .map(|(_, from_ns, to_ns)| (*from_ns, *to_ns)),
                )
            })
            .sum()
    }
}

/// How long at least one of `stretches` was under way, each from when to when, in the order they
/// began.
pub(super) fn time_any_of_them_covers(stretches: impl Iterator<Item = (u64, u64)>) -> u64 {
    let mut counted_to = 0;
    let mut time = 0;
    for (from_ns, to_ns) in stretches {
        time += to_ns.saturating_sub(counted_to.max(from_ns));
        counted_to = counted_to.max(to_ns);
    }
    time
}

/// For each of the names of `recording`, the first that reads the same.
pub(super) fn first_of_each_name(recording: &RecordingInMemory) -> Vec<u32> {
    let mut first_of_each = HashMap::with_capacity(recording.names.len());
    (0..)
        .zip(&recording.names)
        .map(|(index, name)| *first_of_each.entry(&**name).or_insert(index))
        .collect()
}

/// Where a block taken is: those it is among, and how many of them were taken before it.
#[derive(Clone, Copy)]
struct PlaceOfATakenBlock {
    its: u32,
    taken_before_it: u32,
}

/// The blocks of one depth of a row around the part, in the order they began, and among which each
/// is, absent for one that only touches the part.
struct BlocksOfOneDepth<'a> {
    blocks: &'a [BlockInMemory],
    among: Vec<Option<PlaceOfATakenBlock>>,
}

/// The innermost block of a recording another began and ended in.
enum WhatIsAroundABlock {
    Nothing,
    Blocks {
        place: PlaceOfATakenBlock,
        that_ended_after_ns: u64,
    },
    /// One that only touches the part, as the block itself then does.
    OneLeftOut,
}

/// Finds the innermost block each of some blocks began in, asked in the order they began.
struct FindsWhatIsAround<'a> {
    /// The outermost first, each with how many of its blocks began no later than the last asked of.
    depths: Vec<(&'a BlocksOfOneDepth<'a>, usize)>,
}

impl FindsWhatIsAround<'_> {
    fn around(&mut self, block: &BlockInMemory) -> WhatIsAroundABlock {
        for (depth, began_no_later) in self.depths.iter_mut().rev() {
            *began_no_later += depth.blocks[*began_no_later..]
                .iter()
                .take_while(|other| other.began_after_ns <= block.began_after_ns)
                .count();
            let Some(place) = began_no_later.checked_sub(1) else {
                continue;
            };
            let that_ended_after_ns = depth.blocks[place].ended_after_ns();
            if block.began_after_ns > that_ended_after_ns
                || block.ended_after_ns() > that_ended_after_ns + A_STEP_ENDS_WITH_ITS_RUN_WITHIN_NS
                || (block.lasted_ns > 0 && block.began_after_ns == that_ended_after_ns)
            {
                continue;
            }
            return match depth.among[place] {
                Some(place) => WhatIsAroundABlock::Blocks {
                    place,
                    that_ended_after_ns,
                },
                None => WhatIsAroundABlock::OneLeftOut,
            };
        }
        WhatIsAroundABlock::Nothing
    }
}

/// What makes blocks one total.
#[derive(PartialEq, Eq, Hash)]
struct WhatBlocksShare {
    /// The row of their node, or their own when they are of none.
    row: u32,
    kind: KindOfARecordedRow,
    inside_of: Option<u32>,
    name: u32,
}

/// The blocks of a recording taken together by what they are.
struct TakenTogether<'a> {
    recording: &'a RecordingInMemory,
    part: PartOfARecording,
    /// As [`first_of_each_name`] tells it.
    first_of_each_name: &'a [u32],
    together: Vec<BlocksTogether>,
    of_each: HashMap<WhatBlocksShare, u32>,
}

impl<'a> TakenTogether<'a> {
    fn of(
        recording: &'a RecordingInMemory,
        part: PartOfARecording,
        first_of_each_name: &'a [u32],
    ) -> Self {
        Self {
            recording,
            part,
            first_of_each_name,
            together: Vec::new(),
            of_each: HashMap::new(),
        }
    }

    /// Take `block`, the one at `at`, unless it only touches the part; answers those it is among.
    fn take(
        &mut self,
        at: BlockByItsPlace,
        around_it: WhatIsAroundABlock,
        block: &BlockInMemory,
    ) -> Option<PlaceOfATakenBlock> {
        if !self.part.holds_some_of(block) {
            return None;
        }
        let inside_of = match around_it {
            WhatIsAroundABlock::Nothing => None,
            WhatIsAroundABlock::Blocks { place, .. } => Some(place.its),
            WhatIsAroundABlock::OneLeftOut => return None,
        };
        let row = at.row;
        let shared = WhatBlocksShare {
            row: self.recording.row_of_the_node_of(row).unwrap_or(row),
            kind: self.recording.rows[row as usize].kind,
            inside_of,
            name: self.first_of_each_name[block.name as usize],
        };
        let its = *self.of_each.entry(shared).or_insert_with(|| {
            self.together.push(BlocksTogether {
                row,
                name: block.name,
                inside_of,
                times: Vec::new(),
                ticks: Vec::new(),
                works: Vec::new(),
                lasted_ns_in_the_part: 0,
                those_inside: Vec::new(),
            });
            self.together.len() as u32 - 1
        });
        let (from_ns, to_ns) = self.part.what_it_holds_of(block);
        let blocks = &mut self.together[its as usize];
        let taken_before_it = blocks.times.len() as u32;
        blocks.works.extend(
            self.recording
                .work_of(at)
                .map(|work| (blocks.times.len(), work)),
        );
        blocks.times.push(block.lasted_ns);
        blocks.ticks.push(block.tick_of_the_recording());
        blocks.lasted_ns_in_the_part += to_ns - from_ns;
        if let WhatIsAroundABlock::Blocks {
            place: around,
            that_ended_after_ns,
        } = around_it
        {
            self.together[around.its as usize].those_inside.push((
                around.taken_before_it,
                from_ns,
                to_ns.min(that_ended_after_ns),
            ));
        }
        Some(PlaceOfATakenBlock {
            its,
            taken_before_it,
        })
    }

    /// Take every block of `row`, all of them inside of `runs` or of none; answers the outermost.
    fn take_a_row(
        &mut self,
        row: u32,
        runs: Option<&BlocksOfOneDepth<'a>>,
    ) -> Option<BlocksOfOneDepth<'a>> {
        let recording = self.recording;
        let mut depths = Vec::<BlocksOfOneDepth<'a>>::new();
        for (depth, of_its_depth) in recording.rows[row as usize]
            .blocks_by_depth
            .iter()
            .enumerate()
        {
            let around_the_part = self.part.places_of_those_around_it(of_its_depth);
            let blocks = &of_its_depth[around_the_part.clone()];
            let mut finds = FindsWhatIsAround {
                depths: runs
                    .into_iter()
                    .chain(&depths)
                    .map(|depth| (depth, 0))
                    .collect(),
            };
            let among = around_the_part
                .zip(blocks)
                .map(|(index, block)| {
                    let at = recording.place_of(row, depth, index);
                    self.take(at, finds.around(block), block)
                })
                .collect();
            depths.push(BlocksOfOneDepth { blocks, among });
        }
        depths.into_iter().next()
    }
}

fn totals_in(
    recording: &RecordingInMemory,
    part: PartOfARecording,
    at_most: usize,
) -> TotalRecordedBlocksToolResult {
    let together = blocks_taken_together(recording, part, &first_of_each_name(recording));
    answered(recording, together, at_most)
}

/// The blocks of `recording` that ran on `part` of it, those of one name, node and kind inside of
/// the same others together; `first_of_each_name` is what the function of that name answers, which
/// reads every name of the recording.
pub(super) fn blocks_taken_together(
    recording: &RecordingInMemory,
    part: PartOfARecording,
    first_of_each_name: &[u32],
) -> Vec<BlocksTogether> {
    let mut taken = TakenTogether::of(recording, part, first_of_each_name);
    let mut runs_of_each_node = HashMap::new();
    for (row, held) in (0..).zip(&recording.rows) {
        match held.kind {
            KindOfARecordedRow::Node => {
                if let Some(runs) = taken.take_a_row(row, None) {
                    runs_of_each_node.insert(row, runs);
                }
            }
            // A node's steps are inside of its runs, on whichever thread they were.
            KindOfARecordedRow::Blocks => {
                let runs = recording
                    .row_of_the_node_of(row)
                    .and_then(|node| runs_of_each_node.get(&node));
                taken.take_a_row(row, runs);
            }
            KindOfARecordedRow::GraphicsPasses
            | KindOfARecordedRow::ComputePasses
            | KindOfARecordedRow::TransferPasses
            | KindOfARecordedRow::ShaderCompiles
            | KindOfARecordedRow::Waits
            | KindOfARecordedRow::RequestsHandled
            | KindOfARecordedRow::WaitsForLocks => {
                taken.take_a_row(row, None);
            }
            _ => {}
        }
    }
    taken.together
}

/// One of some that may be inside of others, as it is answered.
pub(super) struct PlaceInAnAnswer {
    /// Its place among those handed in.
    pub(super) its: usize,
    /// The place in the answer of the one it is inside of.
    pub(super) inside_of: Option<u32>,
}

/// The `at_most` that took the longest of some, each after the one it is inside of, and whether
/// there are more. Each is handed in as how long it took and the place of the one it is inside of.
pub(super) fn the_longest_each_after_what_it_is_inside_of(
    each: impl Iterator<Item = (u64, Option<u32>)>,
    at_most: usize,
) -> (Vec<PlaceInAnAnswer>, bool) {
    let mut inside_of_each = HashMap::<u32, Vec<_>>::new();
    let mut next = BinaryHeap::new();
    for (its, (lasted_ns, inside_of)) in (0_u32..).zip(each) {
        let in_order = (lasted_ns, Reverse(its));
        match inside_of {
            Some(around) => inside_of_each.entry(around).or_default().push(in_order),
            None => next.push((in_order, None)),
        }
    }
    let mut longest = Vec::new();
    while longest.len() < at_most
        && let Some(((_, Reverse(its)), inside_of)) = next.pop()
    {
        let place = longest.len() as u32;
        next.extend(
            inside_of_each
                .remove(&its)
                .into_iter()
                .flatten()
                .map(|in_order| (in_order, Some(place))),
        );
        longest.push(PlaceInAnAnswer {
            its: its as usize,
            inside_of,
        });
    }
    (longest, !next.is_empty())
}

/// The `at_most` of `together` that took the longest in all, each after those it is inside of.
fn answered(
    recording: &RecordingInMemory,
    mut together: Vec<BlocksTogether>,
    at_most: usize,
) -> TotalRecordedBlocksToolResult {
    let (longest, more) = the_longest_each_after_what_it_is_inside_of(
        together
            .iter()
            .map(|blocks| (blocks.lasted_ns_in_the_part, blocks.inside_of)),
        at_most,
    );
    let totals = longest
        .into_iter()
        .map(|PlaceInAnAnswer { its, inside_of }| {
            let blocks = &mut together[its];
            let lasted_ns_in_all = blocks.lasted_ns_in_the_part;
            TotalOfRecordedBlocks {
                name: recording.names[blocks.name as usize].clone(),
                kind: recording.rows[blocks.row as usize].kind,
                row: blocks.row,
                node: recording.name_of_the_node_of(blocks.row),
                inside_of,
                block_count: blocks.times.len() as u32,
                lasted_ns_in_all,
                lasted_ns_outside_of_those_inside: lasted_ns_in_all
                    .saturating_sub(blocks.time_of_those_inside()),
                longest_lasted_ns: blocks.times.iter().copied().max().unwrap_or(0),
                median_lasted_ns: median_of(&mut blocks.times),
                median_graphics_work: median_work_of(
                    blocks.works.iter().map(|(_, work)| work),
                    blocks.times.len(),
                ),
                median_pixel_shader_runs_for_each_million_pixels:
                    median_pixel_shader_runs_for_each_million_pixels(
                        blocks
                            .works
                            .iter()
                            .map(|(_, work)| (work.pixel_shader_runs, pixels_drawn_into(work))),
                    ),
                graphics_work_in_all: work_in_all_of(blocks.works.iter().map(|(_, work)| work)),
                bytes_uploaded_in_all: blocks
                    .works
                    .iter()
                    .filter_map(|(_, work)| work.bytes_uploaded)
                    .reduce(u64::saturating_add),
            }
        })
        .collect();
    TotalRecordedBlocksToolResult { totals, more }
}

#[cfg(test)]
mod tests;
