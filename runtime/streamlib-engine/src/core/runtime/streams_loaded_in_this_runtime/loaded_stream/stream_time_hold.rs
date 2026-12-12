// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The one switch that holds a loaded stream's time while every node keeps running.

use super::LoadedStreamInThisRuntime;
use crate::core::Result;
use crate::core::context::ProjectClock;

impl LoadedStreamInThisRuntime {
    /// Whether this stream's time is held.
    pub fn stream_time_is_held(&self) -> bool {
        *self.stream_time_held.lock()
    }

    /// Hold this stream's time where it stands when `held`, or carry it on from where it was
    /// held when not: the clock it runs on now takes it at once, and every clock it starts on
    /// later starts with it. Its nodes keep running either way and every edit still applies;
    /// only the stream time they read and stamp stands still.
    pub fn set_its_stream_time_held(&self, held: bool) {
        self.set_the_locked_switch(&mut self.stream_time_held.lock(), held);
    }

    /// As [`Self::set_its_stream_time_held`], once `record_it` has recorded `held`, the switch
    /// staying locked across both so the record and the clock always agree; refused, changing
    /// nothing, when `record_it` fails.
    pub(crate) fn set_its_stream_time_held_once_recorded(
        &self,
        held: bool,
        record_it: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        let mut stream_time_held = self.stream_time_held.lock();
        record_it()?;
        self.set_the_locked_switch(&mut stream_time_held, held);
        Ok(())
    }

    fn set_the_locked_switch(&self, stream_time_held: &mut bool, held: bool) {
        let was_held = std::mem::replace(stream_time_held, held);
        if let Some(runtime_context) = self.runtime_context.lock().clone() {
            if held {
                runtime_context.stream_clock.hold_where_it_stands();
            } else {
                runtime_context
                    .stream_clock
                    .carry_on_from_where_it_was_held();
            }
        }
        if was_held != held {
            tracing::info!(
                "the project `{}`'s time is {}",
                self.project_id(),
                if held {
                    "held while its nodes keep running"
                } else {
                    "running again from where it was held"
                }
            );
        }
    }

    /// Hold the stream time of `stream_clock`, the clock this stream starts on, when this
    /// stream's time is held; called once the clock is the one its runtime context holds, so
    /// a change of the switch meanwhile reaches it here or there.
    pub(super) fn hold_the_stream_time_of_the_clock_it_starts_on_when_held(
        &self,
        stream_clock: &ProjectClock,
    ) {
        let stream_time_held = self.stream_time_held.lock();
        if *stream_time_held {
            stream_clock.hold_where_it_stands();
        }
    }
}
