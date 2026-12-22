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
const LATEST_FRAMES_KEPT: usize = 9;

/// The place of the session's next frame among every frame its camera captured, delivered or
/// dropped.
#[derive(Debug, Default)]
pub(super) struct PlaceInTheCamerasSequence {
    last_delivered: Option<DeliveredFrame>,
    /// The latest frames' places and arrivals, the oldest first.
    latest_arrivals: VecDeque<ArrivedFrame>,
    /// The time from one frame to the next between each of the latest pairs delivered, the oldest
    /// first.
    latest_frame_intervals_ns: VecDeque<i64>,
    drops_told_of_since_the_last_delivered: u64,
}

#[derive(Debug, Clone, Copy)]
struct DeliveredFrame {
    place: u64,
    presentation_ns: Option<i64>,
}

#[derive(Debug, Clone, Copy)]
struct ArrivedFrame {
    place: u64,
    arrival_ns: i64,
}

impl PlaceInTheCamerasSequence {
    /// The place of the frame the session just delivered, presented at `presentation_ns` when it
    /// carries a time, and handed to the delegate at `arrival_ns`.
    pub(super) fn of_a_delivered_frame(
        &mut self,
        presentation_ns: Option<i64>,
        arrival_ns: i64,
    ) -> u64 {
        let drops_told_of = std::mem::take(&mut self.drops_told_of_since_the_last_delivered);
        let place = match self.last_delivered {
            None => drops_told_of,
            Some(last) => {
                let since_the_last_ns = presentation_ns
                    .zip(last.presentation_ns)
                    .map(|(presentation_ns, last_ns)| presentation_ns.saturating_sub(last_ns))
                    .filter(|since_the_last_ns| *since_the_last_ns > 0);
                let place_told_of = last.place + 1 + drops_told_of;
                let place = since_the_last_ns
                    .and_then(|since_ns| self.place_measured(last.place, since_ns, arrival_ns))
                    .map_or(place_told_of, |measured| measured.max(place_told_of));
                if let Some(since_the_last_ns) = since_the_last_ns {
                    let frames_since = i64::try_from(place - last.place).unwrap_or(i64::MAX);
                    keep_among_the_latest(
                        &mut self.latest_frame_intervals_ns,
                        since_the_last_ns / frames_since,
                    );
                }
                place
            }
        };
        keep_among_the_latest(
            &mut self.latest_arrivals,
            ArrivedFrame { place, arrival_ns },
        );
        self.last_delivered = Some(DeliveredFrame {
            place,
            presentation_ns,
        });
        place
    }

    /// Count a drop the session told of.
    pub(super) fn pass_over_a_drop(&mut self) {
        self.drops_told_of_since_the_last_delivered += 1;
    }

    /// The place `since_the_last_ns` of presentation time after `last_place`, and no further than
    /// the latest arrivals leave time for; `None` until enough frames tell the camera's interval.
    fn place_measured(
        &self,
        last_place: u64,
        since_the_last_ns: i64,
        arrival_ns: i64,
    ) -> Option<u64> {
        let interval_ns = self.median_frame_interval_ns()?;
        let presented_at = last_place + frames_nearest_to(since_the_last_ns, interval_ns);
        let furthest_there_was_time_for = self
            .latest_arrivals
            .iter()
            .map(|earlier| {
                let since_it_arrived_ns = arrival_ns.saturating_sub(earlier.arrival_ns);
                earlier.place + frames_nearest_to(since_it_arrived_ns, interval_ns)
            })
            .max()?;
        Some(presented_at.min(furthest_there_was_time_for))
    }

    /// The median of the latest frame intervals, which no one drop or slip moves; `None` before
    /// [`LATEST_FRAMES_KEPT`] of them.
    fn median_frame_interval_ns(&self) -> Option<i64> {
        if self.latest_frame_intervals_ns.len() < LATEST_FRAMES_KEPT {
            return None;
        }
        let mut shortest_first: Vec<i64> = self.latest_frame_intervals_ns.iter().copied().collect();
        shortest_first.sort_unstable();
        let median_ns = shortest_first[shortest_first.len() / 2];
        (median_ns > 0).then_some(median_ns)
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
