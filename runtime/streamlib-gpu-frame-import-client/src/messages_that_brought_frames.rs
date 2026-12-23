// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The messages that brought an importer frames of GPU pools: when each was
//! written on the project's beat, and which is which where one frame is sent
//! twice.

use std::collections::VecDeque;

/// When, on the project's beat, the message that brought an importer a frame
/// was written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BeatOfTheMessageThatBroughtAFrame {
    /// The tick of the project's beat it was written on; `None` for one
    /// written on no tick.
    pub tick: Option<i64>,
    /// Whether a message bringing another frame of the same pool, over
    /// whichever link, was written on the tick before, as those of a node
    /// running every tick of the beat are.
    pub follows_the_tick_before: bool,
}

/// The message that last brought an importer the frame of one slot.
pub(crate) struct MessageThatBroughtAFrame {
    pub(crate) generation: u64,
    pub(crate) written: BeatOfTheMessageThatBroughtAFrame,
    /// Its place among the messages that brought this importer frames, from 1;
    /// `None` once this importer writes the frame itself.
    pub(crate) number: Option<u64>,
}

/// How many of the ticks a pool's frames were last brought from are kept: the
/// newest and the one before it for each of eight links, however far apart.
const TICKS_KEPT_OF_ONE_POOL: usize = 16;

/// The ticks the frames of one pool this importer was last brought were
/// written on, each once, in the order they were last brought. Two links may
/// bring the pool's frames at different ticks, so the last message alone says
/// nothing of the node's rate.
#[derive(Default)]
pub(crate) struct LatestTicksAFrameOfAPoolWasWrittenOn(VecDeque<i64>);

impl LatestTicksAFrameOfAPoolWasWrittenOn {
    pub(crate) fn note(&mut self, tick: i64) {
        self.0.retain(|noted| *noted != tick);
        if self.0.len() == TICKS_KEPT_OF_ONE_POOL {
            self.0.pop_front();
        }
        self.0.push_back(tick);
    }

    /// Whether a frame was written on the tick before `tick`.
    pub(crate) fn hold_the_tick_before(&self, tick: i64) -> bool {
        tick.checked_sub(1)
            .is_some_and(|the_tick_before| self.0.contains(&the_tick_before))
    }
}
