// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A continuous node that declares no interval, while the frames of its project's beat source
//! drive the beat: it runs once on the newest tick the engine published, as soon as it is
//! published, never on one it ran on, and passes over the ticks it was too busy for, counting
//! them skipped rather than catching up.
//!
//! Its `dt` is the beat's period times the ticks since its previous run, so motion keeps an even
//! step whatever the jitter of the frames' captures; on a presenter's pictures, shown at its
//! display's rate, it is the time between the two. The tick's time is its frame's capture. Its
//! `newest` reads take no message written on a later tick than its run's, so a run that starts
//! late never mixes in the next frame.

use std::time::Duration;

use super::continuous_runs_on_what_feeds_them::RunsOnWhatFeedsThem;
use super::continuous_schedule::{TicksOfANodesRuns, WhatTheTickCounts};
use super::node_scheduling_loop::{
    CONTINUOUS_LOOP_CLOCK_RECHECK, ClockANodeSchedulingLoopPacesOn, NodeSchedulingLoopControl,
    NodeSchedulingLoopHost, send_each_kept_message_to_a_reader_it_missed,
};
use crate::core::context::{
    BeatTickPublishedAfter, ProjectBeatAsItIsDriven, ProjectBeatTick, ticks_passed_over_between,
};

/// Why a continuous loop on the ticks of device frames left them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WhyTheRunsOnDeviceFrameTicksEnded {
    Stopped,
    /// Device frames no longer drive the beat, or the clock moved behind the step barrier.
    WhatDrivesTheBeatChanged,
}

/// Run the continuous node `host` hosts on each tick of a device frame its clock publishes, for
/// as long as device frames drive the beat as `driven_as_it_began` found them, never on a tick at
/// or before `last_beat_tick_run`, from which it counts each run's `dt` and skips on, and which
/// it notes each tick it runs on.
pub(crate) fn run_continuous_scheduling_on_device_frame_ticks(
    host: &mut impl NodeSchedulingLoopHost,
    clock: &impl ClockANodeSchedulingLoopPacesOn,
    driven_as_it_began: ProjectBeatAsItIsDriven,
    last_beat_tick_run: &mut Option<ProjectBeatTick>,
) -> WhyTheRunsOnDeviceFrameTicksEnded {
    let mut ticks = TicksOfANodesRuns::on_the_beat_as_it_is_driven(
        WhatTheTickCounts::TheProjectsBeatDrivenByDeviceFrames,
        &driven_as_it_began,
    )
    .after_a_run_on(*last_beat_tick_run);
    let mut ticks_skipped_in_total: u64 = 0;
    let beat_period_ns = driven_as_it_began.beat.period_ns_rounded();
    let beat_period = Duration::from_nanos(u64::try_from(beat_period_ns).unwrap_or(0));
    let mut runs_on_what_feeds_them = RunsOnWhatFeedsThem::default();
    loop {
        if host.take_arrived_control() == NodeSchedulingLoopControl::Stop {
            return WhyTheRunsOnDeviceFrameTicksEnded::Stopped;
        }
        send_each_kept_message_to_a_reader_it_missed(host);
        let driven_now = clock.beat_as_it_is_driven();
        if clock.runs_behind_the_step_barrier()
            || !driven_now.is_driven_by_device_frames()
            || driven_now.epoch != driven_as_it_began.epoch
        {
            return WhyTheRunsOnDeviceFrameTicksEnded::WhatDrivesTheBeatChanged;
        }
        // The first tick published once a frame anchors the beat is the one before the anchor:
        // the timer's own tick, at the timer's time for it, on the board before the anchor's frame
        // is written. A node that had not run it yet runs it here, the run it would have had on
        // the timer, with no frame expected; the anchor's tick, and every later one, is published
        // only once its frame is written, so a failed anchor write leaves that timer tick the
        // last run before the timer takes the beat on.
        let tick = match host.wait_for_a_beat_tick_published_after(
            last_beat_tick_run.map(|last| last.index),
            CONTINUOUS_LOOP_CLOCK_RECHECK,
        ) {
            BeatTickPublishedAfter::Published(tick) => tick,
            BeatTickPublishedAfter::NoneYet => continue,
            BeatTickPublishedAfter::DeviceFramesNoLongerDriveTheBeat => {
                return WhyTheRunsOnDeviceFrameTicksEnded::WhatDrivesTheBeatChanged;
            }
        };
        // A stop that arrived while it waited is taken before the tick that woke it is run.
        if host.take_arrived_control_with_a_run_owed() == NodeSchedulingLoopControl::Stop {
            return WhyTheRunsOnDeviceFrameTicksEnded::Stopped;
        }
        let ticks_skipped = last_beat_tick_run.map_or(0, |last_beat_tick_run| {
            ticks_passed_over_between(last_beat_tick_run.index, tick.index)
        });
        if ticks_skipped > 0 {
            ticks_skipped_in_total = ticks_skipped_in_total.saturating_add(ticks_skipped);
            tracing::debug!(
                "a continuous run on the ticks of the beat source's frames went past \
                 {ticks_skipped} of them, which are skipped, not caught up \
                 ({ticks_skipped_in_total} skipped so far)"
            );
        }
        runs_on_what_feeds_them.run_once_its_links_brought(
            host,
            ticks.of_a_run_due(tick.index, tick.pace_ns, ticks_skipped),
            beat_period,
            // The tick is published once its frame arrived, as the next will be about a period on.
            beat_period,
        );
        *last_beat_tick_run = Some(tick);
    }
}
