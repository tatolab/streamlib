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
    RequestToTheEngine,
};

use crate::python_node_link_data_access::WaitForTheEngine;

/// This helper's frame program channel, opened on its own iceoryx2 node.
pub(crate) struct HelperProcessFrameProgramChannel {
    channel: FrameProgramChannelOfTheHelper,
    /// The most a test has the next tick's answer waited on for, taken by it.
    #[cfg(test)]
    longest_wait_of_the_next_tick: parking_lot::Mutex<Option<Duration>>,
}

impl HelperProcessFrameProgramChannel {
    /// Open the channel the reply to a retained declaration named
    /// `service_names`, on `node`.
    pub(crate) fn opened_on(
        node: &Iceoryx2Node,
        service_names: FrameProgramChannelServiceNames,
    ) -> Result<Self, String> {
        node.open_frame_program_channel_of_the_helper(service_names)
            .map(|channel| Self {
                channel,
                #[cfg(test)]
                longest_wait_of_the_next_tick: parking_lot::Mutex::default(),
            })
            .map_err(|refusal| refusal.to_string())
    }

    /// The names this channel was opened by.
    pub(crate) fn service_names(&self) -> &FrameProgramChannelServiceNames {
        self.channel.service_names()
    }

    /// Run one tick: a delta, every field zero until `fill` writes it in the
    /// sample loaned for it, handed to the parent, and its answer, waited on
    /// for [`HOW_LONG_A_HELPER_WAITS_FOR_A_TICKS_ANSWER`] at most, in
    /// `async_task` where this thread runs one.
    pub(crate) fn run_a_tick(
        &self,
        async_task: Option<u64>,
        fill: impl FnOnce(&mut FrameProgramDelta),
    ) -> Result<FrameProgramTickAnswered, String> {
        let within = HOW_LONG_A_HELPER_WAITS_FOR_A_TICKS_ANSWER;
        #[cfg(test)]
        let within = self
            .longest_wait_of_the_next_tick
            .lock()
            .take()
            .unwrap_or(within);
        let Some(wait) = WaitForTheEngine::to_do("frame_program_tick", async_task) else {
            return self.run_a_tick_waiting_at_most(fill, within);
        };
        let mut request = None;
        let answered = self.run_a_tick_waiting_at_most(
            |delta| {
                fill(delta);
                let asked = self.as_a_request(delta);
                delta.number_as_a_request = asked.number();
                request = Some(asked);
            },
            within,
        );
        wait.finish(request, answered.is_err());
        answered
    }

    /// The tick `delta` asks for, known by this channel, which is one helper's, and its place among
    /// the ticks of its program.
    fn as_a_request(&self, delta: &FrameProgramDelta) -> RequestToTheEngine {
        let request_id = format!(
            "{}-{}-{}",
            self.service_names().delta,
            delta.program_id,
            delta.tick
        );
        RequestToTheEngine::known_by(&request_id, delta.arena_bytes_used as usize)
    }

    /// Have the next [`Self::run_a_tick`] wait for its answer for `within` at
    /// most.
    #[cfg(test)]
    pub(crate) fn wait_on_the_next_tick_at_most(&self, within: Duration) {
        *self.longest_wait_of_the_next_tick.lock() = Some(within);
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
