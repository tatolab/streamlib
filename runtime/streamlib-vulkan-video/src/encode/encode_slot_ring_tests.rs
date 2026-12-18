// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::ENCODES_IN_FLIGHT;
use super::encodes_in_flight::next_encode_slot_after;

#[test]
fn each_slot_is_taken_in_turn_and_waits_for_the_encode_it_held_before() {
    let mut last_encoded_value_submitted = 0;
    let mut handed = Vec::new();
    for _ in 0..(ENCODES_IN_FLIGHT * 2 + 1) {
        let next = next_encode_slot_after(last_encoded_value_submitted, ENCODES_IN_FLIGHT);
        last_encoded_value_submitted = next.encoded_value;
        handed.push(next);
    }
    for (index, next) in handed.iter().enumerate() {
        assert_eq!(next.slot_index, index % ENCODES_IN_FLIGHT);
        assert_eq!(next.encoded_value, index as u64 + 1);
        let previous_of_the_slot = index
            .checked_sub(ENCODES_IN_FLIGHT)
            .map_or(0, |previous| handed[previous].encoded_value);
        assert_eq!(
            next.previous_encoded_value_of_the_slot,
            previous_of_the_slot
        );
    }
}
