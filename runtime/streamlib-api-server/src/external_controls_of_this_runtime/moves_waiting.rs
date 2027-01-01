// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! How many moves wait to be applied, held to a number, so a sender faster than they are applied
//! fills no memory.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

const MOST_MOVES_WAITING: usize = 4096;
/// Releases are let in past the others, as one lost leaves its control pressed.
const MOST_MOVES_WAITING_FOR_A_RELEASE: usize = 4 * MOST_MOVES_WAITING;

/// How many moves wait to be applied.
#[derive(Debug, Default)]
pub(super) struct MovesWaiting {
    count: AtomicUsize,
    some_are_lost: AtomicBool,
}

impl MovesWaiting {
    /// Count one more move, to `position`; `false` when too many wait for it to join them.
    pub(super) fn let_one_in(&self, position: f64) -> bool {
        let most = if position <= 0.0 {
            MOST_MOVES_WAITING_FOR_A_RELEASE
        } else {
            MOST_MOVES_WAITING
        };
        let joins = self
            .count
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |count| {
                (count < most).then_some(count + 1)
            })
            .is_ok();
        if !joins && !self.some_are_lost.swap(true, Ordering::Relaxed) {
            tracing::warn!("controls move faster than they are applied, so some moves are lost");
        }
        joins
    }

    /// Count one move fewer, now that it is taken.
    pub(super) fn one_was_taken(&self) {
        if self.count.fetch_sub(1, Ordering::Relaxed) == 1 {
            self.some_are_lost.store(false, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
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
}
