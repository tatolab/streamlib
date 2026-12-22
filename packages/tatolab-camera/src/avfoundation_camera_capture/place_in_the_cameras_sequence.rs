// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Which frame of the camera's own sequence each one delivered is. AVFoundation numbers no frame,
//! and does not always tell its delegate of one it drops, so the frames between two delivered are
//! measured by their presentation times. Their arrivals bound the measure, so a presentation time
//! that slips ahead passes over no frame: a camera can capture no more frames than there was time
//! for since an earlier one arrived.

use std::collections::VecDeque;

/// How many of the latest frames the camera's frame interval, and the time there was to capture
/// in, are read off.
pub(super) const LATEST_FRAMES_KEPT: usize = 9;

/// A frame as the session hands it to the delegate.
#[derive(Debug, Clone, Copy)]
pub(super) struct DeliveredCameraFrame {
    /// When it was presented, if it carries a time.
    pub(super) presentation_ns: Option<i64>,
    /// How long the camera says it lasts, if it does.
    pub(super) stated_duration_ns: Option<i64>,
    /// When it was handed to the delegate.
    pub(super) arrival_ns: i64,
}

/// The place of the session's next frame among every frame its camera captured, delivered or
/// dropped.
#[derive(Debug, Default)]
pub(super) struct PlaceInTheCamerasSequence {
    next_frame: u64,
    last_with_a_presentation_time: Option<PlacedAt>,
    /// The latest frames' arrivals, the oldest first.
    latest_arrivals: VecDeque<PlacedAt>,
    /// The time from one delivered frame to the next, the drops told of between them taken out but
    /// not those measured, so a camera that slows is followed; the oldest first.
    latest_gaps_ns: VecDeque<i64>,
}

/// The frame of `place`, at `at_ns`.
#[derive(Debug, Clone, Copy)]
struct PlacedAt {
    place: u64,
    at_ns: i64,
}

impl PlaceInTheCamerasSequence {
    /// The place of `frame`, which the session just delivered.
    pub(super) fn of_a_delivered_frame(&mut self, frame: DeliveredCameraFrame) -> u64 {
        let mut place = self.next_frame;
        if let (Some(presentation_ns), Some(last)) =
            (frame.presentation_ns, self.last_with_a_presentation_time)
        {
            let since_the_last_ns = presentation_ns.saturating_sub(last.at_ns);
            if since_the_last_ns > 0 {
                let frames_told_of = i64::try_from(place - last.place).unwrap_or(i64::MAX);
                keep_among_the_latest(
                    &mut self.latest_gaps_ns,
                    since_the_last_ns / frames_told_of,
                );
                if let Some(interval_ns) = self.frame_interval_ns(frame.stated_duration_ns) {
                    let presented_at =
                        last.place + frames_nearest_to(since_the_last_ns, interval_ns);
                    let furthest = self.furthest_there_was_time_for(frame.arrival_ns, interval_ns);
                    place = place.max(presented_at.min(furthest));
                }
            }
        }
        if let Some(at_ns) = frame.presentation_ns {
            self.last_with_a_presentation_time = Some(PlacedAt { place, at_ns });
        }
        keep_among_the_latest(
            &mut self.latest_arrivals,
            PlacedAt {
                place,
                at_ns: frame.arrival_ns,
            },
        );
        self.next_frame = place + 1;
        place
    }

    /// Pass over a frame the session says it dropped.
    pub(super) fn pass_over_a_drop(&mut self) {
        self.next_frame += 1;
    }

    /// The furthest place a frame arriving at `arrival_ns` can have, by the time since each of the
    /// latest arrived.
    fn furthest_there_was_time_for(&self, arrival_ns: i64, interval_ns: i64) -> u64 {
        self.latest_arrivals
            .iter()
            .map(|earlier| {
                let since_it_arrived_ns = arrival_ns.saturating_sub(earlier.at_ns);
                earlier.place + frames_nearest_to(since_it_arrived_ns, interval_ns)
            })
            .max()
            .unwrap_or(0)
    }

    /// The camera's frame interval: the duration it states, unless none of the latest gaps is as
    /// short, as when it slowed and states its nominal one still; then the median of those gaps,
    /// which no one drop or slip moves. `None` while neither is known.
    fn frame_interval_ns(&self, stated_duration_ns: Option<i64>) -> Option<i64> {
        let all_gaps_are_known = self.latest_gaps_ns.len() == LATEST_FRAMES_KEPT;
        let stated_and_kept_to = stated_duration_ns.filter(|stated_ns| {
            *stated_ns > 0
                && (!all_gaps_are_known
                    || self
                        .latest_gaps_ns
                        .iter()
                        .any(|gap_ns| frames_nearest_to(*gap_ns, *stated_ns) <= 1))
        });
        stated_and_kept_to.or_else(|| {
            if !all_gaps_are_known {
                return None;
            }
            let mut shortest_first: Vec<i64> = self.latest_gaps_ns.iter().copied().collect();
            shortest_first.sort_unstable();
            Some(shortest_first[LATEST_FRAMES_KEPT / 2]).filter(|median_ns| *median_ns > 0)
        })
    }
}

/// The whole number of `interval_ns` nearest to `elapsed_ns`; none for a negative time.
fn frames_nearest_to(elapsed_ns: i64, interval_ns: i64) -> u64 {
    u64::try_from(elapsed_ns.saturating_add(interval_ns / 2) / interval_ns).unwrap_or(0)
}

fn keep_among_the_latest<Kept>(latest: &mut VecDeque<Kept>, newest: Kept) {
    if latest.len() == LATEST_FRAMES_KEPT {
        latest.pop_front();
    }
    latest.push_back(newest);
}
