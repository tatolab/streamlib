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
    /// The place of the frame the session just delivered, presented at `presentation_ns` if it
    /// carries a time, and handed to the delegate at `arrival_ns`.
    pub(super) fn of_a_delivered_frame(
        &mut self,
        presentation_ns: Option<i64>,
        arrival_ns: i64,
    ) -> u64 {
        let mut place = self.next_frame;
        if let (Some(presentation_ns), Some(last)) =
            (presentation_ns, self.last_with_a_presentation_time)
        {
            let since_the_last_ns = presentation_ns.saturating_sub(last.at_ns);
            if since_the_last_ns > 0 {
                let frames_told_of = i64::try_from(place - last.place).unwrap_or(i64::MAX);
                keep_among_the_latest(
                    &mut self.latest_gaps_ns,
                    since_the_last_ns / frames_told_of,
                );
                if let Some(interval_ns) = self.frame_interval_ns() {
                    let presented_at =
                        last.place + frames_nearest_to(since_the_last_ns, interval_ns);
                    let furthest = self.furthest_there_was_time_for(arrival_ns, interval_ns);
                    place = place.max(presented_at.min(furthest));
                }
            }
        }
        if let Some(at_ns) = presentation_ns {
            self.last_with_a_presentation_time = Some(PlacedAt { place, at_ns });
        }
        keep_among_the_latest(
            &mut self.latest_arrivals,
            PlacedAt {
                place,
                at_ns: arrival_ns,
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

    /// The camera's frame interval: the mean of the latest gaps within half of a short one among
    /// them, which leaves out those drops stretched, though one frame in three is dropped, and
    /// those a slip shortened. `None` before [`LATEST_FRAMES_KEPT`] gaps are known.
    fn frame_interval_ns(&self) -> Option<i64> {
        if self.latest_gaps_ns.len() < LATEST_FRAMES_KEPT {
            return None;
        }
        let mut shortest_first: Vec<i64> = self.latest_gaps_ns.iter().copied().collect();
        shortest_first.sort_unstable();
        let short_ns = shortest_first[LATEST_FRAMES_KEPT / 3];
        shortest_first.retain(|gap_ns| gap_ns.abs_diff(short_ns) <= short_ns.unsigned_abs() / 2);
        let gaps_kept = i64::try_from(shortest_first.len()).ok()?;
        Some(shortest_first.iter().sum::<i64>() / gaps_kept).filter(|mean_ns| *mean_ns > 0)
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
