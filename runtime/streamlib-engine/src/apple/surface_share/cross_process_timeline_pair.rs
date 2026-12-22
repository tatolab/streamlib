// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The engine's `produce_done` / `consume_done` timeline pair for one surface
//! a helper process shares, and how it orders on macOS.
//!
//! The pair crosses as two Metal shared events. When either end cannot carry
//! one — the export or the helper's import yields nothing — the same pair
//! orders host-side instead, decided at runtime: the frame's message is
//! released to the helper only once the engine's own GPU work of it is done,
//! and the helper reports its completion as a message the service turns into
//! a host signal.
//!
//! The engine never waits for either value on the thread that hands a frame
//! off: each is held on the [`HelperSignaledValueWatch`], which runs the
//! hand-off once the value is reached, or forces past a stalled consumer once
//! the bound has passed.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use parking_lot::{Mutex, RwLock};
use streamlib_surface_client::OwnedMachSendRight;

pub use crate::core::context::helper_signaled_value_watch::CROSS_PROCESS_TIMELINE_WAIT_BOUND;
use crate::core::context::helper_signaled_value_watch::{
    HelperSignaledValueSettled, HelperSignaledValueWatch,
};
use crate::core::context::texture_pools_and_rings::surface_completion_timeline::SurfaceCompletionTimeline;
use crate::core::rhi::pool_slot_key_of_surface_id;
use crate::core::{Error, Result};
use crate::vulkan::rhi::HostVulkanTimelineSemaphore;

/// How a helper's release of a frame was settled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConsumerReleaseOutcome {
    /// The helper signaled the value.
    Released,
    /// The helper did not signal within [`CROSS_PROCESS_TIMELINE_WAIT_BOUND`];
    /// the engine signaled the value itself, and the frame the helper held is
    /// stale.
    ForcedPastAStalledConsumer,
}

/// One surface's engine-owned timeline pair, and whether it orders host-side.
pub struct CrossProcessTimelinePair {
    /// `produce_done`, with the value the engine's latest submitted write of
    /// the surface signals on it.
    completion_timeline: Arc<SurfaceCompletionTimeline>,
    consume_done: Arc<HostVulkanTimelineSemaphore>,
    orders_host_side: AtomicBool,
    /// Serializes the engine's host signals of `consume_done`: the service
    /// thread (a helper's report) and the helper-signaled value watch's
    /// thread (forcing past a stall) each read the counter and then signal,
    /// and a host signal at or below the counter is invalid.
    consume_done_host_signal: Mutex<()>,
}

impl CrossProcessTimelinePair {
    /// A pair ordering through shared events until an export or an import
    /// refuses.
    pub fn new(
        produce_done: Arc<HostVulkanTimelineSemaphore>,
        consume_done: Arc<HostVulkanTimelineSemaphore>,
    ) -> Self {
        Self {
            completion_timeline: Arc::new(SurfaceCompletionTimeline::over(produce_done)),
            consume_done,
            orders_host_side: AtomicBool::new(false),
            consume_done_host_signal: Mutex::new(()),
        }
    }

    /// The timeline the engine's GPU work signals when a frame is produced.
    pub fn produce_done(&self) -> &Arc<HostVulkanTimelineSemaphore> {
        self.completion_timeline.timeline()
    }

    /// `produce_done` as the engine's batches writing the surface signal it.
    pub(crate) fn completion_timeline(&self) -> &Arc<SurfaceCompletionTimeline> {
        &self.completion_timeline
    }

    /// The timeline a helper signals when it has released a frame.
    pub fn consume_done(&self) -> &Arc<HostVulkanTimelineSemaphore> {
        &self.consume_done
    }

    /// Whether this pair orders host-side rather than through shared events.
    pub fn orders_host_side(&self) -> bool {
        self.orders_host_side.load(Ordering::Acquire)
    }

    /// Order host-side from now on. Never reverts: a helper that could not
    /// import stays unable to.
    pub fn fall_back_to_host_side_ordering(&self, reason: &str) {
        if !self.orders_host_side.swap(true, Ordering::AcqRel) {
            tracing::warn!(
                reason,
                "a cross-process timeline pair falls back to host-side ordering"
            );
        }
    }

    /// Append send rights to `produce_done`'s and `consume_done`'s shared
    /// events to a registration's ports, answering whether they went on — the
    /// value of its two `has_*_done_port` flags. When either will not export,
    /// nothing is appended and the pair falls back to host-side ordering.
    pub fn append_exported_send_rights_to(&self, ports: &mut Vec<OwnedMachSendRight>) -> bool {
        match self.exported_mach_send_rights_or_host_side_fallback() {
            Some((produce_done, consume_done)) => {
                ports.extend([produce_done, consume_done]);
                true
            }
            None => false,
        }
    }

    fn exported_mach_send_rights_or_host_side_fallback(
        &self,
    ) -> Option<(OwnedMachSendRight, OwnedMachSendRight)> {
        match self.exported_mach_send_rights() {
            Ok(send_rights) => Some(send_rights),
            Err(refusal) => {
                self.fall_back_to_host_side_ordering(&refusal.to_string());
                None
            }
        }
    }

    /// Send rights to `produce_done`'s and `consume_done`'s shared events, or
    /// the reason either will not export — with no fallback, for a registrant
    /// that cannot cross without the pair.
    pub fn exported_mach_send_rights(&self) -> Result<(OwnedMachSendRight, OwnedMachSendRight)> {
        self.produce_done()
            .export_metal_shared_event_mach_send_right()
            .and_then(|produce_done| {
                self.consume_done
                    .export_metal_shared_event_mach_send_right()
                    .map(|consume_done| (produce_done, consume_done))
            })
    }

    /// Run `hand_off` once the frame whose GPU work signals `produce_done` at
    /// `value` may go to a helper. Through shared events the helper waits on
    /// the timeline itself, and `hand_off` runs at once on this thread;
    /// host-side, it runs on `watch`'s thread once that work is done, or with
    /// the refusal when it is not done within the bound. Returns at once.
    pub fn hand_off_once_production_completes(
        &self,
        watch: &HelperSignaledValueWatch,
        value: u64,
        hand_off: impl FnOnce(Result<()>) + Send + 'static,
    ) {
        if !self.orders_host_side() {
            hand_off(Ok(()));
            return;
        }
        self.run_once_produce_done_reaches(watch, value, hand_off);
    }

    /// Run `produced` on `watch`'s thread once `produce_done` reaches `value`,
    /// or with the refusal when it does not within the bound, however the pair
    /// orders: for a reader told no value it could wait for itself. Returns at
    /// once.
    pub(crate) fn run_once_produce_done_reaches(
        &self,
        watch: &HelperSignaledValueWatch,
        value: u64,
        produced: impl FnOnce(Result<()>) + Send + 'static,
    ) {
        watch.settle_once_reached_or_past_the_bound(
            Arc::clone(self.produce_done()),
            value,
            CROSS_PROCESS_TIMELINE_WAIT_BOUND,
            move |settled| {
                produced(match settled {
                    HelperSignaledValueSettled::Reached => Ok(()),
                    HelperSignaledValueSettled::PastItsBound { value_reached } => {
                        Err(Error::GpuError(format!(
                            "the engine's production of a frame did not complete within \
                             {CROSS_PROCESS_TIMELINE_WAIT_BOUND:?}: produce_done reached \
                             {value_reached} of {value}"
                        )))
                    }
                    HelperSignaledValueSettled::CounterUnreadable(refusal) => Err(refusal),
                })
            },
        );
    }

    /// Run `released` once a helper releases the frame it signals
    /// `consume_done` at `value` for, on `watch`'s thread; a helper that has
    /// not within [`CROSS_PROCESS_TIMELINE_WAIT_BOUND`] is forced past, the
    /// engine signaling the value itself. Returns at once. The engine's only
    /// wait on a helper's value on macOS, and never a device-side one.
    pub fn release_once_the_consumer_does_or_force_past_the_bound(
        self: &Arc<Self>,
        watch: &HelperSignaledValueWatch,
        value: u64,
        released: impl FnOnce(Result<ConsumerReleaseOutcome>) + Send + 'static,
    ) {
        let pair = Arc::clone(self);
        watch.settle_once_reached_or_past_the_bound(
            Arc::clone(&self.consume_done),
            value,
            CROSS_PROCESS_TIMELINE_WAIT_BOUND,
            move |settled| {
                released(match settled {
                    HelperSignaledValueSettled::Reached => Ok(ConsumerReleaseOutcome::Released),
                    HelperSignaledValueSettled::PastItsBound { .. } => {
                        pair.force_past_a_consumer_stalled_at(value)
                    }
                    HelperSignaledValueSettled::CounterUnreadable(refusal) => Err(refusal),
                })
            },
        );
    }

    /// Signal `consume_done` to `value` past a helper that did not release
    /// the frame within the bound. A device that no longer answers its
    /// counter is the engine's own failure, and is returned as that rather
    /// than blamed on a stalled helper.
    fn force_past_a_consumer_stalled_at(&self, value: u64) -> Result<ConsumerReleaseOutcome> {
        let Some(reached) = self.advance_consume_done_to_at_least(value)? else {
            return Ok(ConsumerReleaseOutcome::Released);
        };
        tracing::warn!(
            value,
            reached,
            bound_ms = CROSS_PROCESS_TIMELINE_WAIT_BOUND.as_millis() as u64,
            "a helper did not release a frame within the bound; the engine signaled \
             consume_done itself and the frame is stale"
        );
        Ok(ConsumerReleaseOutcome::ForcedPastAStalledConsumer)
    }

    /// A helper's host-side report that it released the frame at `value`.
    /// A value the counter already reached — the engine forced it past a
    /// stall — is not signaled again; a value past what the engine has
    /// produced is refused, since no frame can be released before it exists.
    pub fn record_consumer_release_reported_over_the_channel(&self, value: u64) -> Result<()> {
        let produced = self.produce_done().current_value()?;
        if value > produced {
            return Err(Error::Configuration(format!(
                "a release reported at {value} is past the {produced} frames produced"
            )));
        }
        self.advance_consume_done_to_at_least(value).map(|_| ())
    }

    /// Host-signal `consume_done` to `value` unless it already reached it,
    /// answering the value it stood at when it had not.
    fn advance_consume_done_to_at_least(&self, value: u64) -> Result<Option<u64>> {
        let _one_host_signaller = self.consume_done_host_signal.lock();
        let reached = self.consume_done.current_value()?;
        if reached >= value {
            return Ok(None);
        }
        match self.consume_done.signal_host(value) {
            Ok(()) => Ok(Some(reached)),
            // The helper's own device-side signal can land between the read
            // and this signal.
            Err(_) if self.consume_done.current_value()? >= value => Ok(None),
            Err(refused) => Err(refused),
        }
    }
}

/// The engine's timeline pairs by surface id, shared between the surface
/// store that registers them and the Mach service that answers helpers'
/// requests against them, and the one watch every wait on any of them is
/// registered with.
pub struct CrossProcessTimelinePairsBySurface {
    pairs: RwLock<HashMap<String, Arc<CrossProcessTimelinePair>>>,
    helper_signaled_value_watch: HelperSignaledValueWatch,
}

impl CrossProcessTimelinePairsBySurface {
    /// No pairs yet, with their watch started.
    pub(super) fn with_their_watch_started() -> Result<Self> {
        Ok(Self {
            pairs: RwLock::default(),
            helper_signaled_value_watch: HelperSignaledValueWatch::start(
                "surface-share-timeline-pair-watch",
            )?,
        })
    }

    /// The watch a wait on any of these pairs is registered with.
    pub fn helper_signaled_value_watch(&self) -> &HelperSignaledValueWatch {
        &self.helper_signaled_value_watch
    }

    /// Record `pair` as `surface_id`'s, replacing any earlier one.
    pub fn insert(&self, surface_id: &str, pair: Arc<CrossProcessTimelinePair>) {
        self.pairs
            .write()
            .insert(pool_slot_key_of_surface_id(surface_id).to_string(), pair);
    }

    /// The pair behind `surface_id`; a published frame id resolves through
    /// its pool slot.
    pub fn pair_of(&self, surface_id: &str) -> Option<Arc<CrossProcessTimelinePair>> {
        self.pairs
            .read()
            .get(pool_slot_key_of_surface_id(surface_id))
            .cloned()
    }

    /// Stop the watch, releasing every wait it holds unsettled, and forget
    /// every pair, destroying the engine semaphores no other owner holds. The
    /// runtime calls this at stop, while its device still exists.
    pub fn stop_their_watch_and_forget_every_pair(&self) {
        self.helper_signaled_value_watch.stop();
        self.pairs.write().clear();
    }

    /// Forget `surface_id`'s pair.
    pub fn remove(&self, surface_id: &str) {
        self.pairs
            .write()
            .remove(pool_slot_key_of_surface_id(surface_id));
    }

    /// The pair behind `surface_id`, or the refusal a helper's report gets.
    pub fn pair_or_refusal(&self, surface_id: &str) -> Result<Arc<CrossProcessTimelinePair>> {
        self.pair_of(surface_id).ok_or_else(|| {
            Error::Configuration(format!(
                "surface '{surface_id}' has no engine timeline pair to report against"
            ))
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    use super::*;
    use crate::vulkan::rhi::HostVulkanDevice;

    fn a_pair(device: &HostVulkanDevice) -> Arc<CrossProcessTimelinePair> {
        Arc::new(CrossProcessTimelinePair::new(
            Arc::new(HostVulkanTimelineSemaphore::new_exportable(device.device(), 0).unwrap()),
            Arc::new(HostVulkanTimelineSemaphore::new_exportable(device.device(), 0).unwrap()),
        ))
    }

    /// Hold the release of the frame at `value`, answering a receiver of how
    /// it was settled.
    fn release_of(
        pair: &Arc<CrossProcessTimelinePair>,
        watch: &HelperSignaledValueWatch,
        value: u64,
    ) -> mpsc::Receiver<Result<ConsumerReleaseOutcome>> {
        let (released, release) = mpsc::channel();
        pair.release_once_the_consumer_does_or_force_past_the_bound(watch, value, move |outcome| {
            let _ = released.send(outcome);
        });
        release
    }

    #[cfg_attr(
        not(feature = "hardware-tests"),
        ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
    )]
    #[test]
    fn a_stalled_consumer_is_forced_past_off_the_callers_thread_and_a_late_report_is_harmless() {
        let device = HostVulkanDevice::new().expect("the rig must produce a Vulkan device");
        let watch = HelperSignaledValueWatch::start("pair-stall").expect("the watch starts");
        let pair = a_pair(&device);
        pair.produce_done()
            .signal_host(1)
            .expect("produce one frame");

        let started = Instant::now();
        let release = release_of(&pair, &watch, 1);
        let returned_after = started.elapsed();
        let outcome = release
            .recv()
            .expect("the watch settles the release")
            .expect("forced past");
        let settled_after = started.elapsed();

        assert!(
            returned_after < Duration::from_millis(50),
            "{returned_after:?}"
        );
        assert_eq!(outcome, ConsumerReleaseOutcome::ForcedPastAStalledConsumer);
        assert!(settled_after >= CROSS_PROCESS_TIMELINE_WAIT_BOUND);
        assert!(settled_after < Duration::from_secs(4), "{settled_after:?}");
        assert_eq!(pair.consume_done().current_value().unwrap(), 1);
        pair.record_consumer_release_reported_over_the_channel(1)
            .expect("a late report of a forced value is not an error");
        assert_eq!(pair.consume_done().current_value().unwrap(), 1);
    }

    #[cfg_attr(
        not(feature = "hardware-tests"),
        ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
    )]
    #[test]
    fn a_reported_release_settles_the_release_without_forcing() {
        let device = HostVulkanDevice::new().expect("the rig must produce a Vulkan device");
        let watch = HelperSignaledValueWatch::start("pair-report").expect("the watch starts");
        let pair = a_pair(&device);
        pair.produce_done()
            .signal_host(3)
            .expect("produce three frames");
        let release = release_of(&pair, &watch, 3);

        pair.record_consumer_release_reported_over_the_channel(3)
            .expect("the report signals");

        assert_eq!(
            release
                .recv_timeout(Duration::from_secs(1))
                .expect("settled well within the bound")
                .expect("released"),
            ConsumerReleaseOutcome::Released
        );
    }

    #[cfg_attr(
        not(feature = "hardware-tests"),
        ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
    )]
    #[test]
    fn a_host_side_hand_off_runs_once_production_completes_and_a_shared_event_one_at_once() {
        let device = HostVulkanDevice::new().expect("the rig must produce a Vulkan device");
        let watch = HelperSignaledValueWatch::start("pair-hand-off").expect("the watch starts");
        let through_shared_events = a_pair(&device);
        let (handed_off, hand_off) = mpsc::channel();
        through_shared_events.hand_off_once_production_completes(&watch, 1, move |outcome| {
            let _ = handed_off.send(outcome);
        });
        hand_off
            .try_recv()
            .expect("through shared events the hand-off runs on the caller's thread")
            .expect("handed off");

        let host_side = a_pair(&device);
        host_side.fall_back_to_host_side_ordering("a test orders host-side");
        let (handed_off, hand_off) = mpsc::channel();
        host_side.hand_off_once_production_completes(&watch, 1, move |outcome| {
            let _ = handed_off.send(outcome);
        });
        assert!(
            hand_off.recv_timeout(Duration::from_millis(50)).is_err(),
            "a frame whose production has not completed is not handed off"
        );
        host_side
            .produce_done()
            .signal_host(1)
            .expect("production completes");
        hand_off
            .recv_timeout(Duration::from_secs(1))
            .expect("handed off once production completes")
            .expect("handed off");
    }

    #[cfg_attr(
        not(feature = "hardware-tests"),
        ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
    )]
    #[test]
    fn a_release_reported_past_what_was_produced_is_refused_and_moves_nothing() {
        let device = HostVulkanDevice::new().expect("the rig must produce a Vulkan device");
        let pair = a_pair(&device);
        pair.produce_done()
            .signal_host(2)
            .expect("produce two frames");

        let refusal = pair
            .record_consumer_release_reported_over_the_channel(u64::MAX)
            .expect_err("no frame past the second exists to release");
        assert!(
            refusal.to_string().contains("past the 2 frames produced"),
            "{refusal}"
        );
        assert_eq!(pair.consume_done().current_value().unwrap(), 0);
    }

    #[cfg_attr(
        not(feature = "hardware-tests"),
        ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
    )]
    #[test]
    fn a_timeline_that_will_not_export_falls_the_pair_back_to_host_side() {
        let device = HostVulkanDevice::new().expect("the rig must produce a Vulkan device");
        let exportable = a_pair(&device);
        let mut ports = Vec::new();
        assert!(exportable.append_exported_send_rights_to(&mut ports));
        assert_eq!(ports.len(), 2);
        assert!(!exportable.orders_host_side());

        let unexportable = CrossProcessTimelinePair::new(
            Arc::new(HostVulkanTimelineSemaphore::new(device.device(), 0).unwrap()),
            Arc::new(HostVulkanTimelineSemaphore::new(device.device(), 0).unwrap()),
        );
        let mut ports = Vec::new();
        assert!(!unexportable.append_exported_send_rights_to(&mut ports));
        assert!(ports.is_empty());
        assert!(unexportable.orders_host_side());
    }
}
