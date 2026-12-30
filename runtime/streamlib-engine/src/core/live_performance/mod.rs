// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What an open project did in each of the last seconds, measured once for every client watching
//! it.

mod wires_of_one_second;

pub(crate) use wires_of_one_second::WiresOfOneSecond;

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use streamlib_runtime_client_contract::local_api_wire_contract::{
    LivePerformanceMeasuredOnTheWire, LivePerformanceOfOneSecondOnTheWire, MeasuredWiresOnTheWire,
};

use crate::core::context::ProjectClock;
use crate::core::media_clock::MediaClock;
use crate::core::runtime::LoadedProjectTag;

const SECONDS_KEPT: usize = 60;

const NANOSECONDS_IN_A_SECOND: u64 = 1_000_000_000;

/// The end of the whole second of the machine's monotonic clock last ended by `monotonic_ns`.
pub(crate) fn the_end_of_the_second_last_ended_by(monotonic_ns: u64) -> u64 {
    monotonic_ns - monotonic_ns % NANOSECONDS_IN_A_SECOND
}

/// How long until the machine's monotonic clock ends the whole second it is in.
pub(crate) fn until_the_second_ends() -> Duration {
    let now_ns = MediaClock::now().as_nanos() as u64;
    Duration::from_nanos(NANOSECONDS_IN_A_SECOND - now_ns % NANOSECONDS_IN_A_SECOND)
}

/// The last second and list of wires a viewer was sent, of the project as it was loaded then.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LivePerformanceLastSent {
    project_tag: LoadedProjectTag,
    second: u64,
    wire_list: u64,
}

/// What a loaded project did in each of its last seconds.
#[derive(Default)]
pub(crate) struct LivePerformanceOfOneProject {
    measured: Mutex<MeasuredSoFar>,
    /// How far its project time ran behind its pace as the last second was measured, which a hold
    /// that ended since moved.
    project_ns_behind_the_pace: Mutex<Option<i64>>,
}

#[derive(Default)]
struct MeasuredSoFar {
    /// How many seconds were measured; the last of `seconds` is numbered this.
    seconds_measured: u64,
    seconds: VecDeque<Arc<LivePerformanceOfOneSecondOnTheWire>>,
    /// Every list one of `seconds` names, the latest last.
    wire_lists: VecDeque<Arc<MeasuredWiresOnTheWire>>,
}

impl LivePerformanceOfOneProject {
    /// `project_clock`, where the content read in the second that just ended aged on it: `None`
    /// where it steps, runs at another speed than the machine's clock, or was held in that second.
    pub(crate) fn clock_content_aged_on<'clock>(
        &self,
        project_clock: &'clock ProjectClock,
    ) -> Option<&'clock ProjectClock> {
        let behind = project_clock.published().project_ns_behind_the_pace;
        let was_behind = self.project_ns_behind_the_pace.lock().replace(behind);
        (project_clock.spec_is_real()
            && !project_clock.is_held()
            && was_behind.is_none_or(|was_behind| was_behind == behind))
        .then_some(project_clock)
    }

    /// Keep a second measured at `measured_at_monotonic_ns`, letting go of the oldest past a
    /// minute.
    pub(crate) fn keep(&self, measured_at_monotonic_ns: u64, wires: WiresOfOneSecond) {
        let mut measured = self.measured.lock();
        let WiresOfOneSecond { listed, mut counts } = wires;
        let the_last_list = measured.wire_lists.back();
        counts.wire_list = match the_last_list {
            Some(list) if listed.lists_the_same_as(list) => list.wire_list,
            list => list.map_or(0, |list| list.wire_list) + 1,
        };
        if the_last_list.is_none_or(|list| list.wire_list != counts.wire_list) {
            measured
                .wire_lists
                .push_back(Arc::new(listed.numbered(counts.wire_list)));
        }
        measured
            .seconds
            .push_back(Arc::new(LivePerformanceOfOneSecondOnTheWire {
                measured_at_us: measured_at_monotonic_ns / 1_000,
                wires: counts,
            }));
        measured.seconds_measured += 1;
        while measured.seconds.len() > SECONDS_KEPT {
            measured.seconds.pop_front();
        }
        if let Some(the_oldest_named) = measured.seconds.front().map(|one| one.wires.wire_list) {
            measured
                .wire_lists
                .retain(|list| list.wire_list >= the_oldest_named);
        }
    }

    /// Every second kept that a viewer last sent `last_sent` was not sent, of the project
    /// `project_id` loaded as `project_tag`, beside what it is then last sent; `None` where there
    /// is none.
    pub(crate) fn measured_since(
        &self,
        last_sent: Option<LivePerformanceLastSent>,
        project_id: &str,
        project_tag: LoadedProjectTag,
    ) -> Option<(LivePerformanceMeasuredOnTheWire, LivePerformanceLastSent)> {
        let last_sent = last_sent.filter(|last_sent| last_sent.project_tag == project_tag);
        let (seconds, wire_lists, now_last_sent) = {
            let measured = self.measured.lock();
            let not_sent = measured
                .seconds_measured
                .saturating_sub(last_sent.map_or(0, |last_sent| last_sent.second))
                .min(measured.seconds.len() as u64) as usize;
            let seconds: Vec<_> = measured
                .seconds
                .range(measured.seconds.len() - not_sent..)
                .cloned()
                .collect();
            let the_oldest_named = seconds.first()?.wires.wire_list;
            let the_last_list_sent = last_sent.map_or(0, |last_sent| last_sent.wire_list);
            let wire_lists: Vec<_> = measured
                .wire_lists
                .iter()
                .filter(|list| {
                    list.wire_list > the_last_list_sent && list.wire_list >= the_oldest_named
                })
                .cloned()
                .collect();
            let now_last_sent = LivePerformanceLastSent {
                project_tag,
                second: measured.seconds_measured,
                wire_list: measured.wire_lists.back()?.wire_list,
            };
            (seconds, wire_lists, now_last_sent)
        };
        Some((
            LivePerformanceMeasuredOnTheWire {
                project_id: project_id.to_owned(),
                starts_over: last_sent.is_none(),
                wire_lists: wire_lists.into_iter().map(Arc::unwrap_or_clone).collect(),
                seconds: seconds.into_iter().map(Arc::unwrap_or_clone).collect(),
            },
            now_last_sent,
        ))
    }
}

#[cfg(test)]
mod tests;
