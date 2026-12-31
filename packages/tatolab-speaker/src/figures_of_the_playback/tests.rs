// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[test]
fn one_low_period_is_the_figure_of_its_second_and_not_of_the_next() {
    let lowest_each_second = LowestSoundWaitingEachSecond::of(40);
    let told: Vec<Option<u64>> = [30, 0, 30, 30, 30, 20, 30, 30]
        .map(|still_queued| lowest_each_second.after_a_period(10, still_queued))
        .to_vec();
    assert_eq!(
        told,
        [None, None, None, Some(0), None, None, None, Some(20)]
    );
}

#[test]
fn a_period_longer_than_a_second_tells_its_own_figure() {
    let lowest_each_second = LowestSoundWaitingEachSecond::of(40);
    assert_eq!(lowest_each_second.after_a_period(50, 7), Some(7));
    assert_eq!(lowest_each_second.after_a_period(50, 9), Some(9));
}
