// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What has a helper's tick under way submitted, for the helper's other
//! requests: the tick holds its program and the buffers it draws from until
//! the rest of its compile is submitted with it, which may wait for other
//! nodes.

use std::sync::{Mutex, MutexGuard, PoisonError, TryLockError, Weak};
use std::time::{Duration, Instant};

use crate::core::context::texture_pools_and_rings::surface_completion_timeline::HasAReservedWriteSubmitted;
use crate::vulkan::rhi::record_a_wait_for_a_lock;

/// How often a request looks again whether the tick let go of what it waits
/// for.
const LOOKS_AGAIN_EVERY: Duration = Duration::from_millis(1);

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
    /// this does. A recording shows the wait under `named`. Recovers from
    /// poisoning, as every lock of it does.
    pub(super) fn lock_what_it_holds<'held, Held>(
        &self,
        named: &'static str,
        held_by_a_tick: &'held Mutex<Held>,
    ) -> MutexGuard<'held, Held> {
        let mut waiting_since = None;
        loop {
            let held = match held_by_a_tick.try_lock() {
                Ok(held) => Some(held),
                Err(TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
                Err(TryLockError::WouldBlock) => None,
            };
            if let Some(held) = held {
                if let Some(waiting_since) = waiting_since {
                    record_a_wait_for_a_lock(named, waiting_since);
                }
                return held;
            }
            waiting_since.get_or_insert_with(Instant::now);
            self.have_it_submitted();
            std::thread::sleep(LOOKS_AGAIN_EVERY);
        }
    }
}
