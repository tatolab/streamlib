// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The one switch that holds a loaded stream's time while every node keeps running.

use super::LoadedStreamInThisRuntime;
use crate::core::context::StreamClock;

impl LoadedStreamInThisRuntime {
    /// Whether this stream's time is held.
    pub fn stream_time_is_held(&self) -> bool {
        *self.stream_time_held.lock()
    }

    /// Hold this stream's time where it stands when `held`, or carry it on from where it was
    /// held when not: the clock it runs on now takes it at once, and every clock it starts on
    /// later starts with it. Its nodes keep running either way and every edit still applies;
    /// only the stream time they read and stamp stands still.
    pub fn hold_its_stream_time(&self, held: bool) {
        let mut stream_time_held = self.stream_time_held.lock();
        *stream_time_held = held;
        if let Some(runtime_context) = self.runtime_context.lock().clone() {
            if held {
                runtime_context.stream_clock.hold_where_it_stands();
            } else {
                runtime_context
                    .stream_clock
                    .carry_on_from_where_it_was_held();
            }
        }
        tracing::info!(
            "the stream `{}`'s time is {}",
            self.stream_id(),
            if held {
                "held while its nodes keep running"
            } else {
                "running again from where it was held"
            }
        );
    }

    /// Hold the stream time of `stream_clock`, the clock this stream starts on, when this
    /// stream's time is held; called once the clock is the one its runtime context holds, so
    /// a change of the switch meanwhile reaches it here or there.
    pub(super) fn hold_the_stream_time_of_the_clock_it_starts_on_when_held(
        &self,
        stream_clock: &StreamClock,
    ) {
        let stream_time_held = self.stream_time_held.lock();
        if *stream_time_held {
            stream_clock.hold_where_it_stands();
        }
    }
}
