// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The coordinator of a project whose clock names a node whose device frames drive its beat:
//! it publishes the tick each frame was written on as that node reports it, and hands the beat
//! to its timer when the node falls silent past the silence bound, until its frames come back. A
//! presenter's pictures are followed the same way, a viewer closed or hidden the usual silence.

use std::time::Duration;

use crate::core::context::{
    DeviceFrameCapturesOfABeatSource, DeviceFrameReport, DeviceFrameTick, DrivenBy,
    FramesOfABeatSource, ProjectClock,
};

#[cfg(test)]
mod tests;

/// How long a beat source has delivered nothing, past the bound it may.
#[derive(Debug, Clone, Copy)]
struct SilencePastItsBound {
    silent_for_ns: i64,
    silence_bound_ns: i64,
    last_tick_index: i64,
    frames: FramesOfABeatSource,
}

/// What the coordinator keeps of the frames its project's beat source delivered.
#[derive(Debug, Default)]
pub(super) struct FollowingTheBeatSource {
    captures: DeviceFrameCapturesOfABeatSource,
    reports: Vec<DeviceFrameReport>,
}

impl FollowingTheBeatSource {
    /// Publish the tick of each device frame `project_clock` was reported, waiting up to
    /// `longest_wait` for one, then hand the beat to its timer if its source has fallen silent.
    pub(super) fn follow_for_up_to(
        &mut self,
        project_clock: &ProjectClock,
        longest_wait: Duration,
    ) {
        self.publish_the_ticks_reported(project_clock, longest_wait);
        self.hand_the_beat_to_its_timer_if_its_source_fell_silent(project_clock);
    }

    fn publish_the_ticks_reported(&mut self, project_clock: &ProjectClock, longest_wait: Duration) {
        project_clock.take_the_device_frame_reports_waiting_up_to(longest_wait, &mut self.reports);
        for report in self.reports.drain(..) {
            if !project_clock.publish_the_tick_of_a_device_frame(report) {
                continue;
            }
            if matches!(report.frame_tick, DeviceFrameTick::AnchorsTheBeat(_)) {
                self.captures.forget();
            }
            self.captures
                .note_a_frame_captured_at(report.frame_tick.tick().pace_ns);
        }
    }

    /// How long past its silence bound the source has delivered nothing, `None` while it is
    /// within it or device frames do not drive the beat.
    fn silent_past_its_bound(&self, project_clock: &ProjectClock) -> Option<SilencePastItsBound> {
        let driven = project_clock.beat_as_it_is_driven();
        let DrivenBy::DeviceFrames { frames, newest, .. } = driven.driven_by else {
            return None;
        };
        let silent_for_ns = project_clock.pace_now_ns().saturating_sub(newest.pace_ns);
        let silence_bound_ns = self.captures.silence_bound_ns(driven.beat);
        (silent_for_ns > silence_bound_ns).then_some(SilencePastItsBound {
            silent_for_ns,
            silence_bound_ns,
            last_tick_index: newest.index,
            frames,
        })
    }

    fn hand_the_beat_to_its_timer_if_its_source_fell_silent(
        &mut self,
        project_clock: &ProjectClock,
    ) {
        if self.silent_past_its_bound(project_clock).is_none() {
            return;
        }
        let writes_held_off = project_clock.hold_off_device_frame_writes();
        self.publish_the_ticks_reported(project_clock, Duration::ZERO);
        let Some(silence) = self.silent_past_its_bound(project_clock) else {
            return;
        };
        if project_clock.hand_the_beat_to_its_timer_after_its_source_fell_silent(
            &writes_held_off,
            project_clock.pace_now_ns(),
        ) {
            self.captures.forget();
            if silence.frames == FramesOfABeatSource::ShownByAPresenter {
                tracing::info!(
                    "the presenter whose pictures drive the project's beat showed none for {} ms, \
                     so the beat's timer drives it from tick {} until a presenter reports again",
                    silence.silent_for_ns / 1_000_000,
                    silence.last_tick_index.saturating_add(1),
                );
                return;
            }
            tracing::warn!(
                "the node whose frames drive the project's beat delivered none for {} ms, past \
                 its silence bound of {} ms, so the beat's timer drives it from tick {} until its \
                 frames come back ({} time(s) so far)",
                silence.silent_for_ns / 1_000_000,
                silence.silence_bound_ns / 1_000_000,
                silence.last_tick_index.saturating_add(1),
                project_clock.published().beat_source_fallbacks
            );
        }
    }
}
