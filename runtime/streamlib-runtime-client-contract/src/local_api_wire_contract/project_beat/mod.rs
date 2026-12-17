// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A project's beat: the one frame loop every continuous node of the project
//! follows, at an exact rational rate, as its real clock names it.
//!
//! Ticks are counted on the project's pace time from its zero, so every node
//! of the project, in this process or in a helper, reads the same tick at the
//! same moment with no thread sending "go": tick `k` falls at
//! `k × 1 s × per_seconds / frames`, never at a sum of rounded periods, so the
//! beat never drifts from its rate.

use serde::{Deserialize, Serialize};

#[cfg(test)]
mod tests;

const NANOSECONDS_PER_SECOND: i128 = 1_000_000_000;

/// An exact rate of `frames` ticks every `per_seconds` seconds, such as 60/1
/// or 60000/1001; the graph document writes it `{"frames": 60000, "per_seconds": 1001}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[serde(try_from = "ProjectBeatOnTheWire")]
pub struct ProjectBeat {
    frames: u32,
    per_seconds: u32,
}

/// A beat as it is read, before a zero is refused.
#[derive(Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
struct ProjectBeatOnTheWire {
    /// Ticks every `per_seconds` seconds; at least one.
    #[cfg_attr(feature = "json-schema", schemars(range(min = 1)))]
    frames: u32,
    /// Seconds `frames` ticks take; at least one.
    #[cfg_attr(feature = "json-schema", schemars(range(min = 1)))]
    per_seconds: u32,
}

impl TryFrom<ProjectBeatOnTheWire> for ProjectBeat {
    type Error = String;

    fn try_from(read: ProjectBeatOnTheWire) -> Result<Self, Self::Error> {
        Self::new(read.frames, read.per_seconds).ok_or_else(|| {
            format!(
                "a beat of {} frames every {} seconds names a zero; both are at least one",
                read.frames, read.per_seconds
            )
        })
    }
}

impl Default for ProjectBeat {
    /// A project's beat when it names none: 60 ticks a second.
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// One tick of a beat a node runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProjectBeatTick {
    /// The tick's place on the beat, counted from pace time zero.
    pub index: i64,
    /// The pace time the tick falls at, in nanoseconds.
    pub pace_ns: i64,
}

impl ProjectBeat {
    /// 60 ticks a second.
    pub const DEFAULT: Self = Self {
        frames: 60,
        per_seconds: 1,
    };

    /// `frames` ticks every `per_seconds` seconds; `None` when either is zero.
    pub const fn new(frames: u32, per_seconds: u32) -> Option<Self> {
        if frames == 0 || per_seconds == 0 {
            None
        } else {
            Some(Self {
                frames,
                per_seconds,
            })
        }
    }

    /// Whether this is [`Self::DEFAULT`], 60/1.
    pub fn is_the_default(&self) -> bool {
        *self == Self::DEFAULT
    }

    /// Ticks every [`Self::per_seconds`] seconds.
    pub const fn frames(&self) -> u32 {
        self.frames
    }

    /// Seconds [`Self::frames`] ticks take.
    pub const fn per_seconds(&self) -> u32 {
        self.per_seconds
    }

    /// The time between two ticks, in nanoseconds, rounded to the nearest:
    /// for reading, never for placing a tick.
    pub fn period_ns_rounded(&self) -> i64 {
        let numerator = NANOSECONDS_PER_SECOND * i128::from(self.per_seconds);
        let frames = i128::from(self.frames);
        ((numerator + frames / 2) / frames) as i64
    }

    /// The pace time tick `index` falls at: the first nanosecond at or after
    /// its exact moment.
    pub fn pace_ns_of_tick(&self, index: i64) -> i64 {
        let exact_numerator =
            i128::from(index) * NANOSECONDS_PER_SECOND * i128::from(self.per_seconds);
        let frames = i128::from(self.frames);
        let rounded_up = exact_numerator.div_euclid(frames)
            + i128::from(exact_numerator.rem_euclid(frames) != 0);
        rounded_up.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64
    }

    /// The last tick that has fallen by pace time `pace_ns`.
    pub fn tick_at(&self, pace_ns: i64) -> ProjectBeatTick {
        let index = (i128::from(pace_ns) * i128::from(self.frames))
            .div_euclid(NANOSECONDS_PER_SECOND * i128::from(self.per_seconds));
        let index = index.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64;
        self.tick(index)
    }

    /// The tick to run after `ran`, once the run ended at pace time
    /// `pace_now_ns`: the next tick, or the last one fallen by now when the run
    /// went past the next, so no tick runs twice and none is caught up. The
    /// second value counts the ticks skipped between the two.
    pub fn tick_after(&self, ran: ProjectBeatTick, pace_now_ns: i64) -> (ProjectBeatTick, u64) {
        let next_index = ran
            .index
            .saturating_add(1)
            .max(self.tick_at(pace_now_ns).index);
        let skipped = next_index.saturating_sub(ran.index).saturating_sub(1);
        (self.tick(next_index), skipped.max(0) as u64)
    }

    fn tick(&self, index: i64) -> ProjectBeatTick {
        ProjectBeatTick {
            index,
            pace_ns: self.pace_ns_of_tick(index),
        }
    }
}
