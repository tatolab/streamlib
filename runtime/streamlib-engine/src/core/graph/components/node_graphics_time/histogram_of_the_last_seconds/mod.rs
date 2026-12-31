// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! How long something took each time over the last ten seconds, held as a count for each length of
//! time, in as many bytes however often it ran.

use std::time::Duration;

use streamlib_ipc_types::CountOfEachLengthOfTime;

/// How many seconds of times are told of.
const SECONDS_TOLD_OF: usize = 10;

const NANOSECONDS_A_SECOND: u64 = 1_000_000_000;

/// The times of one second of the machine's clock.
#[derive(Clone)]
struct TimesOfOneSecond {
    /// Which second, counted from the clock's start.
    second: u64,
    sum: Duration,
    count: u32,
    count_of_each_length: CountOfEachLengthOfTime,
}

impl TimesOfOneSecond {
    fn beginning(second: u64) -> Self {
        Self {
            second,
            sum: Duration::ZERO,
            count: 0,
            count_of_each_length: CountOfEachLengthOfTime::default(),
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
        held.count_of_each_length
            .count(u64::try_from(time.as_nanos()).unwrap_or(u64::MAX));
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
        let as_many_were_within = |percent| {
            Duration::from_nanos(CountOfEachLengthOfTime::nanoseconds_as_many_were_within(
                told_of().map(|held| &held.count_of_each_length),
                percent,
            ))
        };
        Some(TimesOverTheLastSeconds {
            average: averaged.sum / averaged.count,
            median: as_many_were_within(50),
            ninety_ninth_percentile: as_many_were_within(99),
        })
    }
}

#[cfg(test)]
mod tests;
