// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The pool slots whose texture a resolver is acquiring back from the
//! external queue family after a checkout holder released it, so a second
//! resolver of the slot waits for the layout the acquire publishes rather
//! than reading the one before it.

use std::collections::HashSet;

use crate::core::Result;

/// The pool slots an acquire back is running for, and the signal each one
/// finishing raises.
#[derive(Default)]
pub(super) struct TexturesAcquiredBackInFlight {
    pool_slots_being_acquired_back: parking_lot::Mutex<HashSet<String>>,
    an_acquire_back_finished: parking_lot::Condvar,
}

/// An acquire back of one pool slot this resolver is running; a resolver of
/// the slot waits until it is dropped.
pub(super) struct AcquireBackOfAPoolSlotRunning<'in_flight> {
    in_flight: &'in_flight TexturesAcquiredBackInFlight,
    pool_slot_key: String,
}

impl TexturesAcquiredBackInFlight {
    /// Wait until no acquire back of `pool_slot_key` runs, then
    /// `take_the_release`: the release it answers is this resolver's to
    /// acquire back, the slot marked running until the answered guard is
    /// dropped. `None` when there is no release to take, once any acquire
    /// back of the slot that was running has finished and published its
    /// layout.
    pub(super) fn take_a_release_once_no_acquire_back_of_the_slot_runs<Release>(
        &self,
        pool_slot_key: &str,
        take_the_release: impl FnOnce() -> Result<Option<Release>>,
    ) -> Result<Option<(Release, AcquireBackOfAPoolSlotRunning<'_>)>> {
        let mut being_acquired_back = self.pool_slots_being_acquired_back.lock();
        while being_acquired_back.contains(pool_slot_key) {
            self.an_acquire_back_finished.wait(&mut being_acquired_back);
        }
        let Some(release) = take_the_release()? else {
            return Ok(None);
        };
        being_acquired_back.insert(pool_slot_key.to_string());
        Ok(Some((
            release,
            AcquireBackOfAPoolSlotRunning {
                in_flight: self,
                pool_slot_key: pool_slot_key.to_string(),
            },
        )))
    }
}

impl Drop for AcquireBackOfAPoolSlotRunning<'_> {
    fn drop(&mut self) {
        self.in_flight
            .pool_slots_being_acquired_back
            .lock()
            .remove(&self.pool_slot_key);
        self.in_flight.an_acquire_back_finished.notify_all();
    }
}
