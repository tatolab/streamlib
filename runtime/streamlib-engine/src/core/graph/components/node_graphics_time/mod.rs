// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! How long the graphics card took over what a node submits, as the engine measures it, whatever
//! the node reports of itself: what `graph` shows in the node's `metrics`.
//!
//! It is the time that went by on the card, waits and work it shared the card with included, not
//! how busy the node kept it.

mod histogram_of_the_last_seconds;

use std::collections::HashMap;
use std::time::Duration;

use parking_lot::Mutex;

use histogram_of_the_last_seconds::HistogramOfTheLastSeconds;
pub use histogram_of_the_last_seconds::TimesOverTheLastSeconds;

use crate::core::context::{GpuTimeOfAPass, PassListGpuTimes};
use crate::core::media_clock::MediaClock;

/// How many names a node's passes are told apart by at once.
const PASS_NAMES_TOLD_APART: usize = 256;

/// What the passes go by whose names are past [`PASS_NAMES_TOLD_APART`].
const OTHER_PASSES: &str = "other passes";

/// How many frames of a node are added up at once: the graphics card may finish the last work of
/// one after others of the next, on another queue.
const FRAMES_ADDED_UP_AT_ONCE: usize = 4;

/// How long after the last of its work completed a frame is taken as whole, whether or not the
/// node drew others since.
const A_FRAME_IS_WHOLE_AFTER_NS: u64 = 500_000_000;

const NANOSECONDS_IN_A_SECOND: u64 = 1_000_000_000;

/// What `graph` shows of a node's time on the graphics card.
#[derive(Debug, Clone, PartialEq)]
pub struct GraphicsTimeOfANode {
    /// Of everything one frame of the node submitted.
    pub each_frame: TimesOverTheLastSeconds,
    /// Of each pass, by its name, in the order the node first ran each; those of one name in a
    /// frame are added together.
    pub passes: Vec<(String, TimesOverTheLastSeconds)>,
}

/// The graphics time of one frame of a node, some of whose work may still be running.
#[derive(Default)]
struct FrameBeingAddedUp {
    /// Its number among the node's frames; `None` for work submitted for none, which stands alone.
    number: Option<u64>,
    /// When the last of its work so far completed, on the machine's monotonic clock.
    last_completed_ns: u64,
    whole: Duration,
    passes: Vec<(String, Duration)>,
}

impl FrameBeingAddedUp {
    fn add(&mut self, whole: Duration, passes: &[GpuTimeOfAPass], now_ns: u64) {
        self.last_completed_ns = now_ns;
        self.whole += whole;
        for pass in passes {
            let name = pass.name_shown();
            match self.passes.iter_mut().find(|(held, _)| *held == name) {
                Some((_, time)) => *time += pass.time,
                None => self.passes.push((name.into_owned(), pass.time)),
            }
        }
    }
}

#[derive(Default)]
struct Measured {
    being_added_up: Vec<FrameBeingAddedUp>,
    each_frame: HistogramOfTheLastSeconds,
    passes: HashMap<String, HistogramOfAPass>,
    names_seen: u64,
    /// What completed in each of the last two seconds any did, the latest first, each beside its
    /// number from the clock's start.
    by_second: [(u64, Duration); 2],
}

struct HistogramOfAPass {
    /// Its place in the order the node first ran each pass.
    place: u64,
    times: HistogramOfTheLastSeconds,
}

impl Measured {
    fn add_to_its_second(&mut self, whole: Duration, now_ns: u64) {
        let second = now_ns / NANOSECONDS_IN_A_SECOND;
        if self.by_second[0].0 != second {
            self.by_second = [(second, Duration::ZERO), self.by_second[0]];
        }
        self.by_second[0].1 += whole;
    }

    /// Note each frame taken as whole at `now_ns`: those with nothing completed for a while, and
    /// the first of those past [`FRAMES_ADDED_UP_AT_ONCE`].
    fn note_the_frames_that_are_whole(&mut self, now_ns: u64) {
        self.being_added_up
            .sort_unstable_by_key(|frame| frame.number);
        let mut past_those_added_up_at_once = self
            .being_added_up
            .len()
            .saturating_sub(FRAMES_ADDED_UP_AT_ONCE);
        let whole: Vec<_> = self
            .being_added_up
            .extract_if(.., |frame| {
                let is_past = past_those_added_up_at_once > 0;
                past_those_added_up_at_once = past_those_added_up_at_once.saturating_sub(1);
                is_past
                    || now_ns.saturating_sub(frame.last_completed_ns) >= A_FRAME_IS_WHOLE_AFTER_NS
            })
            .collect();
        for frame in whole {
            self.note_a_whole_frame(frame);
        }
    }

    fn note_a_whole_frame(&mut self, frame: FrameBeingAddedUp) {
        let now_ns = frame.last_completed_ns;
        self.each_frame.add(frame.whole, now_ns);
        let mut past_the_names_told_apart: Option<Duration> = None;
        let mut has_let_go_of_names = false;
        for (name, time) in frame.passes {
            if let Some(pass) = self.passes.get_mut(&name) {
                pass.times.add(time, now_ns);
                continue;
            }
            if self.passes.len() >= PASS_NAMES_TOLD_APART && !has_let_go_of_names {
                has_let_go_of_names = true;
                self.passes.retain(|_, pass| pass.times.ran_lately(now_ns));
            }
            if self.passes.len() < PASS_NAMES_TOLD_APART {
                self.add_a_name(name).add(time, now_ns);
            } else {
                *past_the_names_told_apart.get_or_insert_default() += time;
            }
        }
        if let Some(time) = past_the_names_told_apart {
            self.add_a_name(OTHER_PASSES.to_owned()).add(time, now_ns);
        }
    }

    fn add_a_name(&mut self, name: String) -> &mut HistogramOfTheLastSeconds {
        let pass = self.passes.entry(name).or_insert_with(|| {
            self.names_seen += 1;
            HistogramOfAPass {
                place: self.names_seen,
                times: HistogramOfTheLastSeconds::default(),
            }
        });
        &mut pass.times
    }
}

/// A node's time on the graphics card over the last seconds, noted as its work completes.
#[derive(Default)]
pub struct GraphicsTimeMeasuredOfANode {
    measured: Mutex<Measured>,
}

impl std::fmt::Debug for GraphicsTimeMeasuredOfANode {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("GraphicsTimeMeasuredOfANode")
            .finish_non_exhaustive()
    }
}

impl GraphicsTimeMeasuredOfANode {
    /// Note the times of a completed list of passes the node submitted for its frame
    /// `frame_number`, or for none. One on a queue that tells no times is left out.
    pub(crate) fn note_a_completed_list(
        &self,
        frame_number: Option<u64>,
        gpu_times: &PassListGpuTimes,
    ) {
        self.note_a_completed_list_at(frame_number, gpu_times, MediaClock::now().as_nanos() as u64);
    }

    /// [`Self::note_a_completed_list`] at `now_ns` on the machine's monotonic clock.
    pub(crate) fn note_a_completed_list_at(
        &self,
        frame_number: Option<u64>,
        gpu_times: &PassListGpuTimes,
        now_ns: u64,
    ) {
        let Some(whole) = gpu_times.gpu_execution else {
            return;
        };
        let passes = gpu_times.gpu_time_of_each_pass.as_deref().unwrap_or(&[]);
        let mut measured = self.measured.lock();
        measured.add_to_its_second(whole, now_ns);
        measured.note_the_frames_that_are_whole(now_ns);
        if let Some(frame) = measured
            .being_added_up
            .iter_mut()
            .find(|frame| frame.number.is_some() && frame.number == frame_number)
        {
            frame.add(whole, passes, now_ns);
            return;
        }
        let mut frame = FrameBeingAddedUp {
            number: frame_number,
            ..Default::default()
        };
        frame.add(whole, passes, now_ns);
        if frame_number.is_none() {
            measured.note_a_whole_frame(frame);
            return;
        }
        measured.being_added_up.push(frame);
        measured.note_the_frames_that_are_whole(now_ns);
    }

    /// Let go of the frames still being added up: the node starts over, and numbers its frames
    /// from the first again.
    pub(crate) fn note_that_the_node_starts_over(&self) {
        self.measured.lock().being_added_up.clear();
    }

    /// How long the card took over the node's work that completed in the second that ended at
    /// `second_end_ns`, a whole second of the machine's monotonic clock; `None` where none did.
    pub(crate) fn in_the_second_that_ended_at(&self, second_end_ns: u64) -> Option<Duration> {
        let second = (second_end_ns / NANOSECONDS_IN_A_SECOND).checked_sub(1)?;
        let by_second = self.measured.lock().by_second;
        by_second
            .into_iter()
            .find(|&(held, took)| held == second && took > Duration::ZERO)
            .map(|(_, took)| took)
    }

    /// The node's time on the graphics card; `None` where it had no work there in the last ten
    /// seconds.
    pub fn graphics_time(&self) -> Option<GraphicsTimeOfANode> {
        self.graphics_time_at(MediaClock::now().as_nanos() as u64)
    }

    /// [`Self::graphics_time`] at `now_ns` on the machine's monotonic clock.
    pub(crate) fn graphics_time_at(&self, now_ns: u64) -> Option<GraphicsTimeOfANode> {
        let mut measured = self.measured.lock();
        measured.note_the_frames_that_are_whole(now_ns);
        let each_frame = measured.each_frame.told_at(now_ns)?;
        let mut passes: Vec<_> = measured
            .passes
            .iter()
            .filter_map(|(name, pass)| {
                Some((pass.place, name.clone(), pass.times.told_at(now_ns)?))
            })
            .collect();
        passes.sort_by_key(|(place, ..)| *place);
        Some(GraphicsTimeOfANode {
            each_frame,
            passes: passes
                .into_iter()
                .map(|(_, name, times)| (name, times))
                .collect(),
        })
    }
}

#[cfg(test)]
mod tests;
