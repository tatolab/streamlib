// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The one thread on which the engine waits for a timeline value that turns
//! on a helper process, so no node's thread ever does.
//!
//! A frame handed to a helper waits on the engine's production of it when the
//! helper cannot wait on the GPU itself, and a frame taken back waits on the
//! helper releasing it. Blocking a node's thread on either puts every node on
//! the beat behind one slow consumer. So the caller registers the value here
//! and returns at once; the watch settles it — reached, or past its bound —
//! on its own thread, and runs what the caller left to run then.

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
pub(crate) trait TimelineTheWatchReads: Send + Sync {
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
pub(crate) enum HelperSignaledValueSettled {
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

/// The watch's thread and the values it holds; stop or drop it before the
/// device whose timelines it holds, since each held value keeps its timeline
/// alive.
pub struct HelperSignaledValueWatch {
    shared: Arc<SharedWithTheWatchThread>,
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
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
            thread: Mutex::new(Some(thread)),
        })
    }

    /// Hold `value` on `timeline` until it is reached or `bound` has passed,
    /// then run `run_once_settled` with how it was settled, on the watch's
    /// thread. Returns at once, whatever the timeline does. A stopped watch
    /// holds nothing: `run_once_settled` is dropped unrun.
    pub(crate) fn settle_once_reached_or_past_the_bound(
        &self,
        timeline: Arc<impl TimelineTheWatchReads + 'static>,
        value: u64,
        bound: Duration,
        run_once_settled: impl FnOnce(HelperSignaledValueSettled) + Send + 'static,
    ) {
        let held = HeldValue {
            timeline: timeline as Arc<dyn TimelineTheWatchReads>,
            value,
            bound_passes_at: Instant::now() + bound,
            run_once_settled: Box::new(run_once_settled),
        };
        {
            let mut values = self.shared.values.lock();
            if values.stopping {
                drop(values);
                drop(held);
                return;
            }
            values.held.push(held);
        }
        self.shared
            .a_value_was_added_or_the_watch_stops
            .notify_one();
    }

    /// Stop the thread and release every value still held, never settled, with
    /// what it would have run dropped unrun. A settled hand-off may stop the
    /// watch from the watch's own thread, which then ends once that hand-off
    /// returns. Idempotent.
    pub(crate) fn stop(&self) {
        self.shared.values.lock().stopping = true;
        self.shared
            .a_value_was_added_or_the_watch_stops
            .notify_one();
        let thread = self.thread.lock().take();
        if let Some(thread) = thread {
            // Stopped by one of its own hand-offs, the thread cannot join
            // itself; it stops once that hand-off returns.
            let stopped_on_the_watch_thread = thread.thread().id() == std::thread::current().id();
            if !stopped_on_the_watch_thread && thread.join().is_err() {
                tracing::error!("the helper-signaled value watch's thread panicked");
            }
        }
        // Released here rather than whenever the last reference to what the
        // thread shares goes, so no held timeline outlives the watch.
        let released_unsettled = std::mem::take(&mut self.shared.values.lock().held);
        drop(released_unsettled);
    }
}

impl Drop for HelperSignaledValueWatch {
    fn drop(&mut self) {
        self.stop();
    }
}

fn settle_held_values_until_stopped(shared: &SharedWithTheWatchThread) {
    let mut values = shared.values.lock();
    loop {
        if values.stopping {
            // A hand-off that stopped the watch ran while the values still held
            // were out of the watch's hands, so the stop released none of them.
            let released_unsettled = std::mem::take(&mut values.held);
            drop(values);
            drop(released_unsettled);
            return;
        }
        if values.held.is_empty() {
            shared
                .a_value_was_added_or_the_watch_stops
                .wait(&mut values);
            continue;
        }
        // The counters are read, and what a settlement runs is run, with the
        // lock released: a caller registering a value never waits on either,
        // and a settlement may register further values.
        let mut still_held = std::mem::take(&mut values.held);
        drop(values);
        let now = Instant::now();
        let mut settled = Vec::new();
        let mut index = 0;
        while index < still_held.len() {
            match settlement_of(&still_held[index], now) {
                Some(settlement) => settled.push((still_held.swap_remove(index), settlement)),
                None => index += 1,
            }
        }
        let a_value_was_settled = !settled.is_empty();
        for (held, settlement) in settled {
            run_the_settled_hand_off(held.run_once_settled, settlement);
        }
        values = shared.values.lock();
        values.held.append(&mut still_held);
        if a_value_was_settled {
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
