// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The one thread on which the engine waits for a timeline value another
//! process signals, so no node's thread ever does.
//!
//! A frame handed to a helper process, or taken back from one, turns on a
//! value the helper's own work signals: the engine's production of the frame
//! completing, or the helper releasing it. A thread that blocks on such a
//! value is at the helper's mercy, and a frame path that blocks on it stalls
//! every node on the beat behind one slow consumer. So the caller registers
//! the value here and returns at once; this watch settles it — reached, or
//! past its bound — on its own thread, and runs what the caller left to run
//! then: releasing the frame's message to the helper once its production is
//! done, or forcing past a consumer that never released it.

use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::{Condvar, Mutex};

use crate::core::{Error, Result};

#[cfg(test)]
mod tests;

/// Upper bound on any engine wait for a value a helper process signals.
///
/// IOGPU kills a committed command buffer whose wait on a shared event is not
/// satisfied within about 5 s, and MoltenVK then marks the `VkDevice` lost for
/// good; a Vulkan submit's wait has no timeout at all, so a dead helper would
/// park the queue. So the engine never puts a device-side wait on a helper's
/// value; the watch holds it at most this long, and past it the engine goes
/// on without the helper.
pub const CROSS_PROCESS_TIMELINE_WAIT_BOUND: Duration = Duration::from_secs(2);

/// How often the watch reads the counters of the values it holds. A value is
/// settled at most this long after it is reached, and a bound is overrun by at
/// most this much.
const READ_EVERY_HELD_VALUE_EVERY: Duration = Duration::from_micros(500);

/// A timeline whose counter the watch reads. Reading must not block.
pub trait TimelineTheWatchReads: Send + Sync {
    /// The value the timeline has reached.
    fn value_reached(&self) -> Result<u64>;
}

impl TimelineTheWatchReads for crate::vulkan::rhi::HostVulkanTimelineSemaphore {
    fn value_reached(&self) -> Result<u64> {
        self.current_value()
    }
}

/// How a value the watch held was settled.
#[derive(Debug)]
pub enum HelperSignaledValueSettled {
    /// The timeline reached the value within its bound.
    Reached,
    /// The bound passed with the timeline short of the value.
    PastItsBound {
        /// What the timeline had reached when the bound passed.
        value_reached: u64,
    },
    /// The timeline's counter could not be read.
    CounterUnreadable(Error),
}

/// What runs once a held value is settled, on the watch's thread. It must not
/// block: every value the watch holds waits behind it.
type SettledHandOff = Box<dyn FnOnce(HelperSignaledValueSettled) + Send>;

struct HeldValue {
    timeline: Arc<dyn TimelineTheWatchReads>,
    value: u64,
    bound_passes_at: Instant,
    run_once_settled: SettledHandOff,
}

#[derive(Default)]
struct ValuesTheWatchHolds {
    held: Vec<HeldValue>,
    stopping: bool,
}

#[derive(Default)]
struct SharedWithTheWatchThread {
    values: Mutex<ValuesTheWatchHolds>,
    a_value_was_added_or_the_watch_stops: Condvar,
}

/// The watch's thread and the values it holds. Dropping it stops the thread;
/// a value still held then is never settled, and what it would have run is
/// dropped unrun.
pub struct HelperSignaledValueWatch {
    shared: Arc<SharedWithTheWatchThread>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl HelperSignaledValueWatch {
    /// Start the watch's thread, named `thread_name`.
    pub fn start(thread_name: &str) -> Result<Self> {
        let shared = Arc::new(SharedWithTheWatchThread::default());
        let thread = std::thread::Builder::new()
            .name(thread_name.to_string())
            .spawn({
                let shared = Arc::clone(&shared);
                move || settle_held_values_until_stopped(&shared)
            })
            .map_err(|refusal| {
                Error::Runtime(format!(
                    "the helper-signaled value watch '{thread_name}' could not start its \
                     thread: {refusal}"
                ))
            })?;
        Ok(Self {
            shared,
            thread: Some(thread),
        })
    }

    /// Hold `value` on `timeline` until it is reached or `bound` has passed,
    /// then run `run_once_settled` with how it was settled, on the watch's
    /// thread. Returns at once, whatever the timeline does.
    pub fn settle_once_reached_or_past_the_bound(
        &self,
        timeline: Arc<dyn TimelineTheWatchReads>,
        value: u64,
        bound: Duration,
        run_once_settled: impl FnOnce(HelperSignaledValueSettled) + Send + 'static,
    ) {
        let held = HeldValue {
            timeline,
            value,
            bound_passes_at: Instant::now() + bound,
            run_once_settled: Box::new(run_once_settled),
        };
        self.shared.values.lock().held.push(held);
        self.shared
            .a_value_was_added_or_the_watch_stops
            .notify_one();
    }

    /// How many values the watch holds.
    #[cfg(test)]
    pub(crate) fn held_value_count(&self) -> usize {
        self.shared.values.lock().held.len()
    }
}

impl Drop for HelperSignaledValueWatch {
    fn drop(&mut self) {
        self.shared.values.lock().stopping = true;
        self.shared
            .a_value_was_added_or_the_watch_stops
            .notify_one();
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            tracing::error!("the helper-signaled value watch's thread panicked");
        }
    }
}

fn settle_held_values_until_stopped(shared: &SharedWithTheWatchThread) {
    let mut values = shared.values.lock();
    loop {
        if values.stopping {
            return;
        }
        if values.held.is_empty() {
            shared
                .a_value_was_added_or_the_watch_stops
                .wait(&mut values);
            continue;
        }
        let now = Instant::now();
        let mut settled = Vec::new();
        let mut index = 0;
        while index < values.held.len() {
            match settlement_of(&values.held[index], now) {
                Some(settlement) => settled.push((values.held.swap_remove(index), settlement)),
                None => index += 1,
            }
        }
        if !settled.is_empty() {
            // What a settlement runs may register further values, so it runs
            // with the lock released.
            drop(values);
            for (held, settlement) in settled {
                run_the_settled_hand_off(held.run_once_settled, settlement);
            }
            values = shared.values.lock();
            continue;
        }
        let until_the_earliest_bound = values
            .held
            .iter()
            .map(|held| held.bound_passes_at.saturating_duration_since(now))
            .min()
            .unwrap_or_default();
        shared.a_value_was_added_or_the_watch_stops.wait_for(
            &mut values,
            READ_EVERY_HELD_VALUE_EVERY.min(until_the_earliest_bound),
        );
    }
}

/// How `held` is settled as of `now`, or `None` while it is still held.
fn settlement_of(held: &HeldValue, now: Instant) -> Option<HelperSignaledValueSettled> {
    match held.timeline.value_reached() {
        Ok(value_reached) if value_reached >= held.value => {
            Some(HelperSignaledValueSettled::Reached)
        }
        Ok(value_reached) if now >= held.bound_passes_at => {
            Some(HelperSignaledValueSettled::PastItsBound { value_reached })
        }
        Ok(_) => None,
        Err(unreadable) => Some(HelperSignaledValueSettled::CounterUnreadable(unreadable)),
    }
}

/// Run what a settled value hands off. One that panics is logged and the
/// watch goes on settling the rest.
fn run_the_settled_hand_off(
    run_once_settled: SettledHandOff,
    settlement: HelperSignaledValueSettled,
) {
    let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        run_once_settled(settlement)
    }));
    if ran.is_err() {
        tracing::error!(
            "what a settled helper-signaled value handed off panicked; the watch goes on"
        );
    }
}
