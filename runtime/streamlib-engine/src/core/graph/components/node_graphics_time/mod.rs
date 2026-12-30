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
const PASS_NAMES_TOLD_APART: usize = 64;

/// What the passes go by whose names are past [`PASS_NAMES_TOLD_APART`].
const OTHER_PASSES: &str = "other passes";

/// How many frames of a node are added up at once: the graphics card may finish the last work of
/// one after the first of the next, on another queue.
const FRAMES_ADDED_UP_AT_ONCE: usize = 2;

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
    whole: Duration,
    passes: Vec<(String, Duration)>,
}

impl FrameBeingAddedUp {
    fn add(&mut self, whole: Duration, passes: &[GpuTimeOfAPass]) {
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
}

struct HistogramOfAPass {
    /// Its place in the order the node first ran each pass.
    place: u64,
    times: HistogramOfTheLastSeconds,
}

impl Measured {
    fn note_a_whole_frame(&mut self, frame: FrameBeingAddedUp, now_ns: u64) {
        self.each_frame.add(frame.whole, now_ns);
        let mut past_the_names_told_apart: Option<Duration> = None;
        for (name, time) in frame.passes {
            if let Some(pass) = self.passes.get_mut(&name) {
                pass.times.add(time, now_ns);
                continue;
            }
            if self.passes.len() >= PASS_NAMES_TOLD_APART {
                self.passes
                    .retain(|_, pass| pass.times.told_at(now_ns).is_some());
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
        if let Some(frame) = measured
            .being_added_up
            .iter_mut()
            .find(|frame| frame.number.is_some() && frame.number == frame_number)
        {
            frame.add(whole, passes);
            return;
        }
        let mut frame = FrameBeingAddedUp {
            number: frame_number,
            ..Default::default()
        };
        frame.add(whole, passes);
        if frame_number.is_none() {
            measured.note_a_whole_frame(frame, now_ns);
            return;
        }
        measured.being_added_up.push(frame);
        if measured.being_added_up.len() > FRAMES_ADDED_UP_AT_ONCE {
            let oldest = measured
                .being_added_up
                .iter()
                .enumerate()
                .min_by_key(|(_, frame)| frame.number);
            if let Some((place, _)) = oldest {
                let oldest = measured.being_added_up.swap_remove(place);
                measured.note_a_whole_frame(oldest, now_ns);
            }
        }
    }

    /// Let go of the frames still being added up: the node starts over, and numbers its frames
    /// from the first again.
    pub(crate) fn note_that_the_node_starts_over(&self) {
        self.measured.lock().being_added_up.clear();
    }

    /// The node's time on the graphics card; `None` where it had no work there in the last ten
    /// seconds.
    pub fn graphics_time(&self) -> Option<GraphicsTimeOfANode> {
        self.graphics_time_at(MediaClock::now().as_nanos() as u64)
    }

    /// [`Self::graphics_time`] at `now_ns` on the machine's monotonic clock.
    pub(crate) fn graphics_time_at(&self, now_ns: u64) -> Option<GraphicsTimeOfANode> {
        let measured = self.measured.lock();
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
