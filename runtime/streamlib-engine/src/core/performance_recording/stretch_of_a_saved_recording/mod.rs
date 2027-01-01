// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A stretch of a saved recording at the detail a window can show: blocks thinner than a pixel
//! are drawn as one, which keeps the longest one's name so a spike does not vanish.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use streamlib_runtime_client_contract::local_api_wire_contract::RowOfARecording;

use super::SavedPerformanceRecordings;
use super::recording_read_into_memory::{
    BlockInMemory, RecordingInMemory, WhyARecordingDoesNotRead, read_a_recording_into_memory,
};
use super::saved_performance_recordings::the_recording_does_not_read;
use crate::core::{Error, Result};

/// The most blocks, stretches of lines or pictures one answer holds, of each.
pub(super) const MOST_ANSWERED: usize = 500_000;

/// Which part of a recording is asked for, and how fine.
#[derive(Debug, Clone, Copy, Default)]
pub struct StretchAskedFor {
    /// Where it begins, after the recording did; where the recording does when `None`.
    pub from_ns: Option<u64>,
    /// Where it ends; where the recording does when `None`.
    pub to_ns: Option<u64>,
    /// The one tick whose blocks are answered, and nothing on no tick.
    pub tick: Option<i64>,
    /// How many pixels wide it is drawn, each block thinner than one drawn with those beside it;
    /// each block by itself when `None`.
    pub pixels: Option<u32>,
}

/// What is on a stretch of a recording. The blocks and lines are laid out as
/// `ReadRecordingStretchToolResult` says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StretchOfARecording {
    /// How long the recording is.
    pub recording_lasted_ns: u64,
    /// Where the stretch begins.
    pub from_ns: u64,
    /// Where it ends.
    pub to_ns: u64,
    /// Every row of the recording.
    pub rows: Vec<RowOfARecording>,
    /// The names the blocks refer to by index.
    pub names: Vec<String>,
    /// How many blocks `blocks` holds.
    pub block_count: u32,
    /// The blocks and points.
    pub blocks: Vec<u8>,
    /// How many stretches of a line `lines` holds.
    pub line_count: u32,
    /// The lines.
    pub lines: Vec<u8>,
}

impl SavedPerformanceRecordings {
    /// What is on the stretch `asked_for` of the recording `recording_id`. Refused for a recording
    /// under way, damaged, too large or from a newer Tatolab, for a stretch that ends before it
    /// begins or is no pixels wide, and for one of more than [`MOST_ANSWERED`] blocks.
    pub fn stretch_of(
        &self,
        recording_id: &str,
        asked_for: StretchAskedFor,
    ) -> Result<StretchOfARecording> {
        stretch_in(&*self.recording_in_memory(recording_id)?, asked_for)
    }

    /// The recording `recording_id`, read into memory unless it is held there.
    pub(super) fn recording_in_memory(&self, recording_id: &str) -> Result<Arc<RecordingInMemory>> {
        let path = self.path_of_one_that_ended(recording_id)?;
        self.held_in_memory().held_or_read(recording_id, || {
            let it_may_stop = self.where_the_file_may_stop_of_one_in_a_form_read(recording_id)?;
            read_a_recording_into_memory(&path, it_may_stop).map_err(|why| match why {
                WhyARecordingDoesNotRead::TheFile(failure) => {
                    the_recording_does_not_read(recording_id, &failure)
                }
                WhyARecordingDoesNotRead::TooLarge => Error::Configuration(format!(
                    "the recording `{recording_id}` is too large to draw; export it and open it \
                     in Perfetto"
                )),
                WhyARecordingDoesNotRead::Damaged {
                    what_is_wrong,
                    at_byte,
                } => Error::Runtime(format!(
                    "the recording `{recording_id}` is damaged: byte {at_byte} of its file has \
                     {what_is_wrong}"
                )),
            })
        })
    }
}

/// From one moment of a recording to a later one, or the same.
#[derive(Debug, Clone, Copy)]
pub(super) struct PartOfARecording {
    from_ns: u64,
    to_ns: u64,
}

impl PartOfARecording {
    /// The part of `recording` `from_ns` to `to_ns`, which are its beginning and its end when absent.
    pub(super) fn of(
        recording: &RecordingInMemory,
        from_ns: Option<u64>,
        to_ns: Option<u64>,
    ) -> Result<Self> {
        let from_ns = from_ns.unwrap_or(0);
        let to_ns = to_ns.unwrap_or(recording.lasted_ns);
        if to_ns < from_ns {
            return Err(Error::Configuration(format!(
                "a stretch from {from_ns} to {to_ns} ns ends before it begins"
            )));
        }
        Ok(Self { from_ns, to_ns })
    }

    /// The part `block` ran on.
    pub(super) fn during(block: &BlockInMemory) -> Self {
        Self {
            from_ns: block.began_after_ns,
            to_ns: block.ended_after_ns(),
        }
    }

    /// From when to when `block` was on it, which end together when it was not.
    pub(super) fn what_it_holds_of(self, block: &BlockInMemory) -> (u64, u64) {
        let from_ns = block.began_after_ns.max(self.from_ns);
        (from_ns, block.ended_after_ns().min(self.to_ns).max(from_ns))
    }

    /// How long `block` was on it.
    pub(super) fn how_much_it_holds_of(self, block: &BlockInMemory) -> u64 {
        let (from_ns, to_ns) = self.what_it_holds_of(block);
        to_ns - from_ns
    }

    /// The places of those of `blocks`, all of one depth of a row, that are on it or touch it.
    pub(super) fn places_of_those_around_it(self, blocks: &[BlockInMemory]) -> Range<usize> {
        let began_in_time = blocks.partition_point(|block| block.began_after_ns <= self.to_ns);
        let first =
            blocks[..began_in_time].partition_point(|block| block.ended_after_ns() < self.from_ns);
        first..began_in_time
    }

    /// Whether `block` was on it for a time, or, taking none, at a moment of it.
    pub(super) fn holds_some_of(self, block: &BlockInMemory) -> bool {
        match block.lasted_ns {
            0 => (self.from_ns..=self.to_ns).contains(&block.began_after_ns),
            _ => self.how_much_it_holds_of(block) > 0,
        }
    }
}

/// What is on the stretch `asked_for` of `recording`.
fn stretch_in(
    recording: &RecordingInMemory,
    asked_for: StretchAskedFor,
) -> Result<StretchOfARecording> {
    let PartOfARecording { from_ns, to_ns } =
        PartOfARecording::of(recording, asked_for.from_ns, asked_for.to_ns)?;
    let pixel_ns = match asked_for.pixels {
        Some(0) => {
            return Err(Error::Configuration(
                "a stretch is drawn at least 1 pixel wide".to_owned(),
            ));
        }
        Some(pixels) => Some((to_ns - from_ns).div_ceil(pixels.into()).max(1)),
        None => None,
    };
    let mut blocks = Vec::new();
    let mut lines = Vec::new();
    for (row, held) in (0..).zip(&recording.rows) {
        for (depth, of_one_depth) in held.blocks_by_depth.iter().enumerate() {
            let depth = u16::try_from(depth).unwrap_or(u16::MAX);
            let first = of_one_depth.partition_point(|block| block.ended_after_ns() < from_ns);
            let on_the_stretch = of_one_depth[first..]
                .iter()
                .take_while(|block| block.began_after_ns <= to_ns)
                .filter(|block| asked_for.tick.is_none() || block.tick() == asked_for.tick);
            append_the_blocks(on_the_stretch, pixel_ns, row, depth, &mut blocks)?;
        }
        if asked_for.tick.is_none() {
            append_the_lines(&held.numbers, from_ns..=to_ns, pixel_ns, row, &mut lines)?;
        }
    }
    let mut names = NamesAnswered::default();
    for block in &mut blocks {
        block.is.name = names.index_of(block.is.name, &recording.names);
    }
    Ok(StretchOfARecording {
        recording_lasted_ns: recording.lasted_ns,
        from_ns,
        to_ns,
        rows: recording
            .rows
            .iter()
            .map(|row| RowOfARecording {
                name: row.name.clone(),
                kind: row.kind,
                under: row.under,
                node_id: row.node_id.clone(),
            })
            .collect(),
        names: names.answered,
        block_count: blocks.len() as u32,
        blocks: bytes_of_the_blocks(&blocks),
        line_count: lines.len() as u32,
        lines: bytes_of_the_lines(&lines),
    })
}

fn push_unless_it_is_too_many<Drawn>(drawn: &mut Vec<Drawn>, one_more: Drawn) -> Result<()> {
    if drawn.len() == MOST_ANSWERED {
        return Err(Error::Configuration(format!(
            "the stretch holds more than {MOST_ANSWERED} blocks; ask for less of it, or say how \
             few pixels wide it is drawn"
        )));
    }
    drawn.push(one_more);
    Ok(())
}

/// One block as it is drawn, which may stand for several.
#[derive(Debug, Clone, Copy)]
struct BlockDrawn {
    is: BlockInMemory,
    /// How long the longest it stands for is.
    longest_ns: u64,
    stands_for: u32,
    row: u32,
    depth: u16,
}

impl BlockDrawn {
    /// Take `next`, which begins after this ends, in.
    fn stand_for_also(&mut self, next: &BlockInMemory) {
        let ended_after_ns = self.is.ended_after_ns().max(next.ended_after_ns());
        let longest = if next.lasted_ns > self.longest_ns {
            *next
        } else {
            self.is
        };
        self.longest_ns = self.longest_ns.max(next.lasted_ns);
        self.is = BlockInMemory {
            began_after_ns: self.is.began_after_ns,
            lasted_ns: ended_after_ns - self.is.began_after_ns,
            messages: self.is.messages.saturating_add(next.messages),
            marks: self.is.marks | next.marks,
            ..longest
        };
        self.stands_for += 1;
    }
}

/// Append `blocks`, those of one depth in order, to `drawn`: each that lasts a pixel or longer by
/// itself, and the thinner ones that begin in one pixel as one. Pixels are counted from the
/// recording's start, so moving the stretch does not draw them another way.
fn append_the_blocks<'a>(
    blocks: impl Iterator<Item = &'a BlockInMemory>,
    pixel_ns: Option<u64>,
    row: u32,
    depth: u16,
    drawn: &mut Vec<BlockDrawn>,
) -> Result<()> {
    let mut pixel_of_the_last = None;
    for block in blocks {
        let its_pixel = pixel_ns
            .filter(|pixel_ns| block.lasted_ns < *pixel_ns)
            .map(|pixel_ns| block.began_after_ns / pixel_ns);
        match drawn.last_mut() {
            Some(last) if its_pixel.is_some() && its_pixel == pixel_of_the_last => {
                last.stand_for_also(block);
            }
            _ => push_unless_it_is_too_many(
                drawn,
                BlockDrawn {
                    is: *block,
                    longest_ns: block.lasted_ns,
                    stands_for: 1,
                    row,
                    depth,
                },
            )?,
        }
        pixel_of_the_last = its_pixel;
    }
    Ok(())
}

/// The numbers of one line that fall in one pixel.
#[derive(Debug, Clone, Copy)]
struct LineDrawn {
    after_ns: u64,
    lowest: f64,
    highest: f64,
    last: f64,
    row: u32,
    stands_for: u32,
}

/// Append those of `numbers` within `stretch` to `drawn`, and the last before it, which stands
/// where it begins.
fn append_the_lines(
    numbers: &[(u64, f64)],
    stretch: std::ops::RangeInclusive<u64>,
    pixel_ns: Option<u64>,
    row: u32,
    drawn: &mut Vec<LineDrawn>,
) -> Result<()> {
    let first_within = numbers.partition_point(|(at_ns, _)| at_ns < stretch.start());
    let mut pixel_of_the_last = None;
    for &(after_ns, number) in numbers[first_within.saturating_sub(1)..]
        .iter()
        .take_while(|(at_ns, _)| at_ns <= stretch.end())
    {
        let its_pixel = pixel_ns.map(|pixel_ns| after_ns / pixel_ns);
        match drawn.last_mut() {
            Some(last) if its_pixel.is_some() && its_pixel == pixel_of_the_last => {
                last.lowest = last.lowest.min(number);
                last.highest = last.highest.max(number);
                last.last = number;
                last.stands_for += 1;
            }
            _ => push_unless_it_is_too_many(
                drawn,
                LineDrawn {
                    after_ns,
                    lowest: number,
                    highest: number,
                    last: number,
                    row,
                    stands_for: 1,
                },
            )?,
        }
        pixel_of_the_last = its_pixel;
    }
    Ok(())
}

/// The names an answer's blocks refer to, each once.
#[derive(Default)]
struct NamesAnswered {
    answered: Vec<String>,
    index_of_each: HashMap<u32, u32>,
}

impl NamesAnswered {
    /// The index in the answer of the name at `held_at` among `held`.
    fn index_of(&mut self, held_at: u32, held: &[String]) -> u32 {
        *self.index_of_each.entry(held_at).or_insert_with(|| {
            self.answered.push(held[held_at as usize].clone());
            self.answered.len() as u32 - 1
        })
    }
}

fn bytes_of_the_blocks(blocks: &[BlockDrawn]) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut append = AppendsOneFactOfEach {
        of: blocks,
        to: &mut bytes,
    };
    append.fact(|block| (block.is.began_after_ns as f64).to_le_bytes());
    append.fact(|block| (block.is.lasted_ns as f64).to_le_bytes());
    append.fact(|block| {
        block
            .is
            .tick()
            .map_or(f64::NAN, |tick| tick as f64)
            .to_le_bytes()
    });
    append.fact(|block| block.row.to_le_bytes());
    append.fact(|block| block.is.name.to_le_bytes());
    append.fact(|block| block.stands_for.to_le_bytes());
    append.fact(|block| block.is.messages.to_le_bytes());
    append.fact(|block| block.is.beat_epoch.to_le_bytes());
    append.fact(|block| block.depth.to_le_bytes());
    append.fact(|block| [block.is.tick_counts]);
    append.fact(|block| [block.is.marks]);
    bytes
}

fn bytes_of_the_lines(lines: &[LineDrawn]) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut append = AppendsOneFactOfEach {
        of: lines,
        to: &mut bytes,
    };
    append.fact(|line| (line.after_ns as f64).to_le_bytes());
    append.fact(|line| line.lowest.to_le_bytes());
    append.fact(|line| line.highest.to_le_bytes());
    append.fact(|line| line.last.to_le_bytes());
    append.fact(|line| line.row.to_le_bytes());
    append.fact(|line| line.stands_for.to_le_bytes());
    bytes
}

/// Lays one fact of each of `of` after another in `to`.
pub(super) struct AppendsOneFactOfEach<'a, Drawn> {
    pub(super) of: &'a [Drawn],
    pub(super) to: &'a mut Vec<u8>,
}

impl<Drawn> AppendsOneFactOfEach<'_, Drawn> {
    pub(super) fn fact<const BYTES: usize>(&mut self, its_bytes: impl Fn(&Drawn) -> [u8; BYTES]) {
        self.to.extend(self.of.iter().flat_map(its_bytes));
    }
}

#[cfg(test)]
mod tests;
