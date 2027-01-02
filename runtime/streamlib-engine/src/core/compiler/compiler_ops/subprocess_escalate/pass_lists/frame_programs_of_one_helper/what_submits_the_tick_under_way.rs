// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What has a helper's tick under way submitted, for the helper's other
//! requests: the tick holds its program and the buffers it draws from until
//! the rest of its compile is submitted with it, which may wait for other
//! nodes.

use std::sync::{Mutex, MutexGuard, PoisonError, TryLockError, Weak};
use std::time::Duration;

use crate::core::context::texture_pools_and_rings::surface_completion_timeline::HasAReservedWriteSubmitted;

/// How often a request looks again whether the tick let go of what it waits
/// for. A tick is submitted within a fraction of a millisecond of being asked
/// for, and a node makes several such requests in one frame, so a longer sleep
/// costs each frame most of its length for every one of them.
const LOOKS_AGAIN_EVERY: Duration = Duration::from_micros(50);

/// What submits the compile of the latest tick the helper's worker ran.
#[derive(Default)]
pub(super) struct WhatSubmitsTheTickUnderWay(Mutex<Option<Weak<dyn HasAReservedWriteSubmitted>>>);

impl WhatSubmitsTheTickUnderWay {
    pub(super) fn note(&self, submits_its_compile: Weak<dyn HasAReservedWriteSubmitted>) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(submits_its_compile);
    }

    fn have_it_submitted(&self) {
        let submits_its_compile = self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .and_then(Weak::upgrade);
        if let Some(submits_its_compile) = submits_its_compile {
            submits_its_compile.have_the_reserved_write_submitted_now();
        }
    }

    /// Lock `held_by_a_tick`, having the tick that holds it submitted without
    /// the members its compile waits for, and so each that takes it before
    /// this does. Recovers from poisoning, as every lock of it does.
    pub(super) fn lock_what_it_holds<'held, Held>(
        &self,
        held_by_a_tick: &'held Mutex<Held>,
    ) -> MutexGuard<'held, Held> {
        loop {
            match held_by_a_tick.try_lock() {
                Ok(held) => return held,
                Err(TryLockError::Poisoned(poisoned)) => return poisoned.into_inner(),
                Err(TryLockError::WouldBlock) => {}
            }
            self.have_it_submitted();
            std::thread::sleep(LOOKS_AGAIN_EVERY);
        }
    }
}
