// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! How long a node's runs took in each of the last seconds it ran in, in as many bytes however
//! often it runs.

use iceoryx2::prelude::*;

use super::messages_of_a_link::NANOSECONDS_IN_A_SECOND;

/// How many lengths of time each doubling is told apart in: one is within a sixteenth of the time
/// it stands for.
const LENGTHS_IN_A_DOUBLING: u32 = 8;

/// The shortest time told apart from those below it, a power of two: about a microsecond.
const SHORTEST_NS: u64 = 1 << 10;

/// The doublings told apart, up to about four seconds.
const DOUBLINGS: u32 = 22;

/// How many lengths of time a [`CountOfEachLengthOfTime`] tells apart.
const LENGTHS_TOLD_APART: usize = (DOUBLINGS * LENGTHS_IN_A_DOUBLING) as usize;

/// How many times something took each length of time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ZeroCopySend)]
#[type_name("CountOfEachLengthOfTime")]
#[repr(C)]
pub struct CountOfEachLengthOfTime {
    counts: [u16; LENGTHS_TOLD_APART],
}

impl Default for CountOfEachLengthOfTime {
    fn default() -> Self {
        Self {
            counts: [0; LENGTHS_TOLD_APART],
        }
    }
}

impl CountOfEachLengthOfTime {
    /// Count one more that took `ns` nanoseconds.
    pub fn count(&mut self, ns: u64) {
        let of_its_length = &mut self.counts[place_of_the_length(ns)];
        *of_its_length = of_its_length.saturating_add(1);
    }

    /// Count each time `other` counted.
    pub fn add(&mut self, other: &Self) {
        for (count, others) in self.counts.iter_mut().zip(&other.counts) {
            *count = count.saturating_add(*others);
        }
    }

    /// The nanoseconds `percent` in 100 of the times counted in all of `counted` were within; zero
    /// where none was.
    pub fn nanoseconds_as_many_were_within<'counted>(
        counted: impl IntoIterator<Item = &'counted Self>,
        percent: u64,
    ) -> u64 {
        let mut count_of_each_length = [0_u64; LENGTHS_TOLD_APART];
        for one in counted {
            for (total, count) in count_of_each_length.iter_mut().zip(&one.counts) {
                *total += u64::from(*count);
            }
        }
        let within = (count_of_each_length.iter().sum::<u64>() * percent).div_ceil(100);
        let mut counted_so_far = 0;
        let place = count_of_each_length.iter().position(|count| {
            counted_so_far += count;
            counted_so_far >= within && within > 0
        });
        place.map_or(0, middle_of_the_length_at)
    }
}

fn place_of_the_length(ns: u64) -> usize {
    if ns < SHORTEST_NS {
        return 0;
    }
    let doubling = ns.ilog2() - SHORTEST_NS.ilog2();
    let within_the_doubling =
        (ns >> (ns.ilog2() - LENGTHS_IN_A_DOUBLING.ilog2())) as u32 - LENGTHS_IN_A_DOUBLING;
    ((doubling * LENGTHS_IN_A_DOUBLING + within_the_doubling) as usize).min(LENGTHS_TOLD_APART - 1)
}

/// The middle of the times whose length is the one at `place`.
fn middle_of_the_length_at(place: usize) -> u64 {
    let place = place as u64;
    let lengths_in_a_doubling = u64::from(LENGTHS_IN_A_DOUBLING);
    let begins_the_doubling = SHORTEST_NS << (place / lengths_in_a_doubling);
    let apart = begins_the_doubling / lengths_in_a_doubling;
    begins_the_doubling + apart * (place % lengths_in_a_doubling) + apart / 2
}

/// One finished run of a node, as it is counted in the second it finished in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RunOfANodeToCount {
    /// When it finished, on the machine's monotonic clock.
    pub finished_at_monotonic_ns: u64,
    pub elapsed_ns: u64,
    /// The processor time its thread spent since what was counted before it; `None` where that is
    /// not measured.
    pub processor_time_ns: Option<u64>,
    /// The ticks skipped just before it.
    pub ticks_skipped: u64,
}

/// The runs of a node that finished in one whole second of the machine's monotonic clock.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ZeroCopySend)]
#[type_name("RunsOfANodeInOneSecond")]
#[repr(C)]
pub struct RunsOfANodeInOneSecond {
    /// Which second, counted from the clock's start.
    second: u64,
    /// How many finished; zero before any did, when the rest says nothing.
    pub runs: u64,
    pub longest_ns: u64,
    /// The processor time of those it was measured of.
    processor_time_ns: u64,
    /// How many runs the processor time was measured of.
    runs_processor_time_was_measured_of: u64,
    /// The ticks skipped before the runs.
    pub ticks_skipped: u64,
    /// How many took each length of time.
    pub count_of_each_length: CountOfEachLengthOfTime,
}

impl RunsOfANodeInOneSecond {
    /// The nanoseconds `percent` in 100 of the runs were within, to about a sixteenth; the longest
    /// run is exact.
    pub fn nanoseconds_as_many_were_within(&self, percent: u64) -> u64 {
        CountOfEachLengthOfTime::nanoseconds_as_many_were_within(
            [&self.count_of_each_length],
            percent,
        )
        .min(self.longest_ns)
    }

    /// The processor time of the runs; `None` where it was measured of none.
    pub fn processor_time_ns(&self) -> Option<u64> {
        (self.runs_processor_time_was_measured_of > 0).then_some(self.processor_time_ns)
    }

    fn count(&mut self, run: &RunOfANodeToCount) {
        self.runs += 1;
        self.longest_ns = self.longest_ns.max(run.elapsed_ns);
        if let Some(processor_time_ns) = run.processor_time_ns {
            self.processor_time_ns += processor_time_ns;
            self.runs_processor_time_was_measured_of += 1;
        }
        self.ticks_skipped += run.ticks_skipped;
        self.count_of_each_length.count(run.elapsed_ns);
    }
}

/// The runs of a node in each of the last two seconds one finished in, as whoever runs it writes
/// them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ZeroCopySend)]
#[type_name("RunsOfANodeBySecondBoardEntry")]
#[repr(C)]
pub struct RunsOfANodeBySecondBoardEntry {
    latest_second: RunsOfANodeInOneSecond,
    second_before: RunsOfANodeInOneSecond,
}

impl RunsOfANodeBySecondBoardEntry {
    /// Count `run`, which just finished.
    pub fn count(&mut self, run: &RunOfANodeToCount) {
        let second = run.finished_at_monotonic_ns / NANOSECONDS_IN_A_SECOND;
        if self.latest_second.runs == 0 || self.latest_second.second != second {
            let started = RunsOfANodeInOneSecond {
                second,
                ..RunsOfANodeInOneSecond::default()
            };
            self.second_before = std::mem::replace(&mut self.latest_second, started);
        }
        self.latest_second.count(run);
    }

    /// The runs that finished in the second that ended at `second_end_monotonic_ns`, a whole
    /// second of the machine's monotonic clock; `None` where none did, or runs finished in two
    /// later seconds since.
    pub fn in_the_second_that_ended_at(
        &self,
        second_end_monotonic_ns: u64,
    ) -> Option<&RunsOfANodeInOneSecond> {
        let second = (second_end_monotonic_ns / NANOSECONDS_IN_A_SECOND).checked_sub(1)?;
        [&self.latest_second, &self.second_before]
            .into_iter()
            .find(|held| held.runs > 0 && held.second == second)
    }
}
