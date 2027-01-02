// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[test]
fn both_ends_of_a_request_work_out_the_same_number_and_two_requests_have_two() {
    let asked = RequestToTheEngine::known_by("native-7-1", 300);
    assert_eq!(asked.number(), number_of_the_request("native-7-1"));
    assert_ne!(asked.number(), number_of_the_request("native-7-2"));
    assert_eq!(asked.bytes, 300);
}
