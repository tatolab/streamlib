// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! How long something took each time over the last ten seconds, held as a count for each length of
//! time, in as many bytes however often it ran.

use std::time::Duration;

/// How many seconds of times are told of.
const SECONDS_TOLD_OF: usize = 10;

const NANOSECONDS_A_SECOND: u64 = 1_000_000_000;

/// How many lengths of time each doubling is told apart in: one is within a sixteenth of the time
/// it stands for.
const LENGTHS_IN_A_DOUBLING: u32 = 8;

/// The shortest time told apart from those below it, a power of two: about a microsecond.
const SHORTEST_NS: u64 = 1 << 10;

/// The doublings told apart, up to about four seconds.
const DOUBLINGS: u32 = 22;

const LENGTHS_TOLD_APART: usize = (DOUBLINGS * LENGTHS_IN_A_DOUBLING) as usize;

/// The times of one second of the machine's clock.
#[derive(Clone)]
struct TimesOfOneSecond {
    /// Which second, counted from the clock's start.
    second: u64,
    sum: Duration,
    count: u32,
    count_of_each_length: [u16; LENGTHS_TOLD_APART],
}

impl TimesOfOneSecond {
    fn beginning(second: u64) -> Self {
        Self {
            second,
            sum: Duration::ZERO,
            count: 0,
            count_of_each_length: [0; LENGTHS_TOLD_APART],
        }
    }
}

/// How long something took over the last seconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimesOverTheLastSeconds {
    /// The average over the newest second it ran in that is over, or, before one is, over the
    /// first.
    pub average: Duration,
    /// The time half of those of the last ten seconds were within.
    pub median: Duration,
    /// The time 99 in 100 of those of the last ten seconds were within.
    pub ninety_ninth_percentile: Duration,
}

/// The times something took over the last ten seconds.
#[derive(Default)]
pub(super) struct HistogramOfTheLastSeconds {
    /// The seconds it ran in, each in the place its number takes.
    seconds: [Option<Box<TimesOfOneSecond>>; SECONDS_TOLD_OF],
}

impl HistogramOfTheLastSeconds {
    /// Add that it took `time`, `now_ns` on the machine's monotonic clock. One older than the
    /// seconds held is left out.
    pub(super) fn add(&mut self, time: Duration, now_ns: u64) {
        let second = now_ns / NANOSECONDS_A_SECOND;
        let held = self.seconds[second as usize % SECONDS_TOLD_OF]
            .get_or_insert_with(|| Box::new(TimesOfOneSecond::beginning(second)));
        if held.second > second {
            return;
        }
        if held.second != second {
            **held = TimesOfOneSecond::beginning(second);
        }
        held.sum += time;
        held.count += 1;
        let of_its_length = &mut held.count_of_each_length[place_of_the_length(time)];
        *of_its_length = of_its_length.saturating_add(1);
    }

    /// Whether it ran in the last ten seconds, as of `now_ns`.
    pub(super) fn ran_lately(&self, now_ns: u64) -> bool {
        self.seconds_told_of(now_ns / NANOSECONDS_A_SECOND)
            .next()
            .is_some()
    }

    fn seconds_told_of(&self, now: u64) -> impl Iterator<Item = &TimesOfOneSecond> {
        self.seconds
            .iter()
            .flatten()
            .map(|held| &**held)
            .filter(move |held| {
                held.count > 0 && now.saturating_sub(held.second) < SECONDS_TOLD_OF as u64
            })
    }

    /// What it took over the last ten seconds, as of `now_ns`; `None` where it did not run in them.
    pub(super) fn told_at(&self, now_ns: u64) -> Option<TimesOverTheLastSeconds> {
        let now = now_ns / NANOSECONDS_A_SECOND;
        let told_of = || self.seconds_told_of(now);
        let averaged = told_of()
            .filter(|held| held.second < now)
            .max_by_key(|held| held.second)
            .or_else(|| told_of().next())?;
        let mut count_of_each_length = [0_u64; LENGTHS_TOLD_APART];
        for held in told_of() {
            for (total, of_the_second) in count_of_each_length
                .iter_mut()
                .zip(&held.count_of_each_length)
            {
                *total += u64::from(*of_the_second);
            }
        }
        Some(TimesOverTheLastSeconds {
            average: averaged.sum / averaged.count,
            median: the_time_as_many_were_within(&count_of_each_length, 50),
            ninety_ninth_percentile: the_time_as_many_were_within(&count_of_each_length, 99),
        })
    }
}

/// The place of `time` among the lengths told apart.
fn place_of_the_length(time: Duration) -> usize {
    let ns = u64::try_from(time.as_nanos()).unwrap_or(u64::MAX);
    if ns < SHORTEST_NS {
        return 0;
    }
    let doubling = ns.ilog2() - SHORTEST_NS.ilog2();
    let within_the_doubling =
        (ns >> (ns.ilog2() - LENGTHS_IN_A_DOUBLING.ilog2())) as u32 - LENGTHS_IN_A_DOUBLING;
    ((doubling * LENGTHS_IN_A_DOUBLING + within_the_doubling) as usize).min(LENGTHS_TOLD_APART - 1)
}

/// The middle of the times whose length is the one at `place`.
fn middle_of_the_length_at(place: usize) -> Duration {
    let place = place as u64;
    let lengths_in_a_doubling = u64::from(LENGTHS_IN_A_DOUBLING);
    let begins_the_doubling = SHORTEST_NS << (place / lengths_in_a_doubling);
    let apart = begins_the_doubling / lengths_in_a_doubling;
    Duration::from_nanos(begins_the_doubling + apart * (place % lengths_in_a_doubling) + apart / 2)
}

/// The time `percent` in 100 of the times counted in `count_of_each_length` were within.
fn the_time_as_many_were_within(
    count_of_each_length: &[u64; LENGTHS_TOLD_APART],
    percent: u64,
) -> Duration {
    let within = (count_of_each_length.iter().sum::<u64>() * percent).div_ceil(100);
    let mut counted = 0;
    let place = count_of_each_length.iter().position(|count| {
        counted += count;
        counted >= within
    });
    place.map_or(Duration::ZERO, middle_of_the_length_at)
}

#[cfg(test)]
mod tests;
