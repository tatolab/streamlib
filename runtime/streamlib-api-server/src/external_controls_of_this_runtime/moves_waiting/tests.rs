// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[test]
fn only_releases_join_past_the_most_moves_until_one_is_taken() {
    let waiting = MovesWaiting::default();
    assert!((0..MOST_MOVES_WAITING).all(|_| waiting.let_one_in(1.0)));
    assert!(!waiting.let_one_in(1.0));
    assert!(waiting.let_one_in(0.0));
    waiting.one_was_taken();
    waiting.one_was_taken();
    assert!(waiting.let_one_in(1.0));
}
