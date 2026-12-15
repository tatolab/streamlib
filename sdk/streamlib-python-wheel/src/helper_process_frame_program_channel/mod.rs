// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The helper's side of the shared-memory channel its retained frame
//! programs hand each tick's delta to its parent through, opened by the
//! service names the declaration's reply carries.
//!
//! A tick loans a delta sample, fills it in place, publishes it and wakes
//! the parent, then waits a bounded while for the answer naming its program
//! and tick. One tick at a time: the channel's ports are held for the whole
//! round trip.

use std::time::Duration;

use streamlib::sdk::iceoryx2::{
    FrameProgramChannelOfTheHelper, FrameProgramChannelServiceNames, FrameProgramDelta,
    FrameProgramTickAnswered, HOW_LONG_A_HELPER_WAITS_FOR_A_TICKS_ANSWER, Iceoryx2Node,
};

/// This helper's frame program channel, opened on its own iceoryx2 node.
pub(crate) struct HelperProcessFrameProgramChannel {
    channel: FrameProgramChannelOfTheHelper,
}

impl HelperProcessFrameProgramChannel {
    /// Open the channel the reply to a retained declaration named
    /// `service_names`, on `node`.
    pub(crate) fn opened_on(
        node: &Iceoryx2Node,
        service_names: FrameProgramChannelServiceNames,
    ) -> Result<Self, String> {
        node.open_frame_program_channel_of_the_helper(service_names)
            .map(|channel| Self { channel })
            .map_err(|refusal| refusal.to_string())
    }

    /// The names this channel was opened by.
    pub(crate) fn service_names(&self) -> &FrameProgramChannelServiceNames {
        self.channel.service_names()
    }

    /// Run one tick: a delta, every field zero until `fill` writes it in the
    /// sample loaned for it, handed to the parent, and its answer, waited on
    /// for [`HOW_LONG_A_HELPER_WAITS_FOR_A_TICKS_ANSWER`] at most.
    pub(crate) fn run_a_tick(
        &self,
        fill: impl FnOnce(&mut FrameProgramDelta),
    ) -> Result<FrameProgramTickAnswered, String> {
        self.run_a_tick_waiting_at_most(fill, HOW_LONG_A_HELPER_WAITS_FOR_A_TICKS_ANSWER)
    }

    /// [`Self::run_a_tick`], its answer waited on for `within` at most.
    pub(crate) fn run_a_tick_waiting_at_most(
        &self,
        fill: impl FnOnce(&mut FrameProgramDelta),
        within: Duration,
    ) -> Result<FrameProgramTickAnswered, String> {
        self.channel
            .send_a_delta_and_wait_for_its_answer(fill, within)
            .map_err(|refusal| refusal.to_string())
    }
}

#[cfg(test)]
mod tests;
