// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::ENCODES_IN_FLIGHT;
use super::encodes_in_flight::next_encode_slot_after;

#[test]
fn each_slot_is_taken_in_turn_and_each_encode_signals_the_next_value() {
    let mut last_encoded_value_submitted = 0;
    for index in 0..(ENCODES_IN_FLIGHT * 2 + 1) {
        let next = next_encode_slot_after(last_encoded_value_submitted, ENCODES_IN_FLIGHT);
        assert_eq!(next.slot_index, index % ENCODES_IN_FLIGHT);
        assert_eq!(next.encoded_value, index as u64 + 1);
        last_encoded_value_submitted = next.encoded_value;
    }
}
