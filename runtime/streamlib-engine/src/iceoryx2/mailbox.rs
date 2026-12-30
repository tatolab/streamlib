// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Per-port mailbox using crossbeam ArrayQueue for thread-safe access.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crossbeam_queue::ArrayQueue;

use super::channel_name::InboundLinkName;
use super::input_port_message_payload::InputPortMessagePayload;
use super::loss_counters::InboundLinkDroppedBagCounter;
use super::read_mode::ReadMode;
use super::{DataChannelPayloadDescriptor, DataChannelSampleUserHeader};
use crate::core::performance_recording::RecordedMessageAtAnInput;

/// A per-frame measure a port may install so it can ask what its mailbox holds
/// without consuming any of it.
///
/// `ArrayQueue` admits no peek — pushing and popping is the whole of its API —
/// so a port that needs to reason about queued content takes the measure once,
/// as the frame arrives, and the mailbox keeps the running total across every
/// push, pop and eviction. Only the audio window contract's readiness gate
/// installs one; a port without one pays nothing.
pub type PortMailboxQueuedFrameMeasure =
    Arc<dyn Fn(&DataChannelPayloadDescriptor) -> u64 + Send + Sync>;

/// A notice a port may install to explain a loss the per-link count cannot.
///
/// Signaled once per evicted frame — it is handed nothing, because the count
/// already names the link — and it runs at the eviction site, under whatever
/// lock the pushing caller holds, so a notice does cheap work or defers it.
/// How often it actually speaks is its own business. A port without one pays
/// nothing.
pub type PortMailboxEvictionNotice = Arc<dyn Fn() + Send + Sync>;

/// One queued frame and the inbound link it arrived on.
///
/// The tag rides the entry rather than the port so a port fanning in N links
/// attributes an eviction to the link whose bag was lost, not to the link whose
/// push made room.
struct PortMailboxQueuedFrame {
    payload: InputPortMessagePayload,
    channel_user_header: DataChannelSampleUserHeader,
    dropped_bag_counter: Option<InboundLinkDroppedBagCounter>,
    /// The link's messages lost before reaching the mailbox, as the count stood
    /// when this frame was queued.
    lost_before_reaching_the_mailbox_when_queued: u64,
    /// The link this frame arrived on, so a read can name it.
    inbound_link_name: Option<InboundLinkName>,
    /// This frame's share of [`PortMailbox::queued_frame_measure_total`], taken
    /// when it was pushed. Zero on a mailbox with no measure installed.
    measure: u64,
    /// The messages it carries the values of, as a recording follows them: one, or one for each
    /// member of a bundle; none sent while no recording was under way.
    recorded: Vec<Arc<RecordedMessageAtAnInput>>,
}

impl PortMailboxQueuedFrame {
    /// Count this frame as lost against the link it came in on.
    fn record_eviction(self) {
        if let Some(counter) = self.dropped_bag_counter {
            counter.record_one_bag_evicted_from_the_mailbox();
        }
    }

    /// Count this frame as passed over by a port that may pass bags over.
    fn record_eviction_as_passed_over(self) {
        if let Some(counter) = self.dropped_bag_counter {
            counter.record_one_bag_passed_over_on_eviction();
        }
    }

    /// Hand this frame to a reader, noting on its link's count what was lost
    /// ahead of it, and count it read.
    fn taken_by_a_reader(self) -> PortMailboxDeliveredBag {
        if let Some(counter) = &self.dropped_bag_counter {
            counter.count_one_read(self.channel_user_header.timestamp_ns);
        }
        self.taken_off_the_mailbox()
    }

    /// Count this frame as passed over by a read that took a newer one.
    fn passed_over_for_a_newer_one(self) {
        if let Some(counter) = &self.dropped_bag_counter {
            counter.count_one_passed_over();
        }
        self.taken_off_the_mailbox();
    }

    fn taken_off_the_mailbox(self) -> PortMailboxDeliveredBag {
        if let Some(counter) = &self.dropped_bag_counter {
            counter.note_a_bag_taken_off_the_mailbox(
                self.lost_before_reaching_the_mailbox_when_queued,
            );
        }
        PortMailboxDeliveredBag {
            payload: self.payload,
            channel_user_header: self.channel_user_header,
            inbound_link_name: self.inbound_link_name,
            dropped_bag_counter: self.dropped_bag_counter,
            recorded: self.recorded,
        }
    }
}

/// One frame handed to a reader, with the inbound link it arrived on.
pub struct PortMailboxDeliveredBag {
    /// The sample's payload area, or the bytes copied out of it.
    pub payload: InputPortMessagePayload,
    /// The user header the sample carried.
    pub channel_user_header: DataChannelSampleUserHeader,
    /// The link it arrived on.
    pub inbound_link_name: Option<InboundLinkName>,
    /// The dropped-bag count of the link it arrived on, which has noted this
    /// bag as taken.
    pub dropped_bag_counter: Option<InboundLinkDroppedBagCounter>,
    /// The messages it carries the values of, as a recording follows them, still to be recorded as
    /// read.
    pub(crate) recorded: Vec<Arc<RecordedMessageAtAnInput>>,
}

/// Per-port mailbox with configurable history depth.
///
/// Stores each frame's payload — the channel sample itself, or a copy for a
/// windowed port — with the user header it carried. Uses a crossbeam ArrayQueue internally for lock-free, thread-safe access.
/// Multiple threads can push and pop concurrently (MPMC); the queue stays
/// sound, but a link's losses land on the right bag only while its owner
/// serializes every push and pop.
pub struct PortMailbox {
    queue: ArrayQueue<PortMailboxQueuedFrame>,
    capacity: usize,
    /// The read mode of the port this mailbox serves, which decides both which
    /// bag a read takes and whether an eviction is counted.
    read_mode: ReadMode,
    measure: Option<PortMailboxQueuedFrameMeasure>,
    queued_frame_measure_total: AtomicU64,
    eviction_notice: Option<PortMailboxEvictionNotice>,
    /// How many entries have left oldest first: taken by [`Self::pop`], or
    /// evicted to make room.
    left_oldest_first: AtomicU64,
}

impl PortMailbox {
    /// Create a new mailbox with the given history depth, for a port read in
    /// `read_mode`.
    pub fn new(history: usize, read_mode: ReadMode) -> Self {
        let capacity = history.max(1);
        Self {
            queue: ArrayQueue::new(capacity),
            capacity,
            read_mode,
            measure: None,
            queued_frame_measure_total: AtomicU64::new(0),
            eviction_notice: None,
            left_oldest_first: AtomicU64::new(0),
        }
    }

    /// Keep a running total of `measure` over every frame held, so this
    /// mailbox's port can read what is queued without popping it.
    #[must_use]
    pub fn measuring_every_queued_frame_with(
        mut self,
        measure: PortMailboxQueuedFrameMeasure,
    ) -> Self {
        self.measure = Some(measure);
        self
    }

    /// Signal `notice` once for every bag evicted, so a port whose loss has a
    /// reason states it rather than leaving a reader to infer one from the
    /// count alone.
    #[must_use]
    pub fn reporting_every_eviction_to(mut self, notice: PortMailboxEvictionNotice) -> Self {
        self.eviction_notice = Some(notice);
        self
    }

    /// The installed measure summed over every frame currently queued; zero on
    /// a mailbox with no measure.
    pub fn queued_frame_measure_total(&self) -> u64 {
        self.queued_frame_measure_total.load(Ordering::Relaxed)
    }

    /// Saturating, because the push adds to the total only after the queue
    /// accepted the frame: a pop landing in between would otherwise wrap the
    /// total to near `u64::MAX`, and every consumer of it reads the total as an
    /// upper bound on what is queued. Under-reporting is the direction that
    /// costs nothing — a reader waits for one more bag.
    fn take_out_of_the_total(&self, frame: &PortMailboxQueuedFrame) {
        if frame.measure != 0 {
            let _ = self.queued_frame_measure_total.try_update(
                Ordering::Relaxed,
                Ordering::Relaxed,
                |total| Some(total.saturating_sub(frame.measure)),
            );
        }
    }

    /// Push a frame that arrived on `dropped_bag_counter`'s inbound link under
    /// `channel_user_header`.
    ///
    /// If the mailbox is full, the oldest entry is evicted to make room and, on
    /// an `ordered` port, counted against the link *it* arrived on.
    /// Thread-safe: can be called from any thread.
    pub(crate) fn push_frame_from_inbound_link(
        &self,
        payload: InputPortMessagePayload,
        channel_user_header: DataChannelSampleUserHeader,
        dropped_bag_counter: &InboundLinkDroppedBagCounter,
        inbound_link_name: &InboundLinkName,
        recorded: Vec<Arc<RecordedMessageAtAnInput>>,
    ) {
        let measure = self.measure_of(&channel_user_header.payload_descriptor);
        self.push_frame(PortMailboxQueuedFrame {
            payload,
            channel_user_header,
            lost_before_reaching_the_mailbox_when_queued: dropped_bag_counter
                .lost_before_reaching_the_mailbox(),
            dropped_bag_counter: Some(dropped_bag_counter.clone()),
            inbound_link_name: Some(inbound_link_name.clone()),
            measure,
            recorded,
        });
    }

    fn measure_of(&self, payload_descriptor: &DataChannelPayloadDescriptor) -> u64 {
        self.measure
            .as_ref()
            .map(|measure| measure(payload_descriptor))
            .unwrap_or(0)
    }

    fn push_frame(&self, mut frame: PortMailboxQueuedFrame) {
        // `ArrayQueue::push` hands the frame back only when the queue is full,
        // so this is the one eviction site: try, evict oldest, retry.
        loop {
            let measure = frame.measure;
            match self.queue.push(frame) {
                Ok(()) => {
                    if measure != 0 {
                        self.queued_frame_measure_total
                            .fetch_add(measure, Ordering::Relaxed);
                    }
                    return;
                }
                Err(rejected) => {
                    frame = rejected;
                    if let Some(evicted) = self.queue.pop() {
                        self.left_oldest_first.fetch_add(1, Ordering::AcqRel);
                        self.take_out_of_the_total(&evicted);
                        if self.read_mode.a_bag_passed_over_is_lost() {
                            evicted.record_eviction();
                        } else {
                            evicted.record_eviction_as_passed_over();
                        }
                        if let Some(notice) = &self.eviction_notice {
                            notice();
                        }
                    }
                }
            }
        }
    }

    /// Pop the oldest entry whole, keeping the running total straight.
    ///
    /// The one place a frame leaves the queue by being read: every reader goes
    /// through this so the measure total cannot drift from what is queued. The
    /// eviction inside [`Self::push_frame`] is the only other exit, and it is
    /// not a read.
    fn pop_frame(&self) -> Option<PortMailboxQueuedFrame> {
        self.queue.pop().inspect(|frame| {
            self.take_out_of_the_total(frame);
        })
    }

    /// Pop the oldest entry from the mailbox (FIFO), with the link it arrived on.
    ///
    /// Thread-safe: can be called from any thread.
    pub fn pop(&self) -> Option<PortMailboxDeliveredBag> {
        self.pop_frame().map(|frame| {
            self.left_oldest_first.fetch_add(1, Ordering::AcqRel);
            frame.taken_by_a_reader()
        })
    }

    /// How many entries have left so far oldest first: taken by [`Self::pop`],
    /// or evicted to make room for a newer one.
    pub(crate) fn how_many_left_oldest_first(&self) -> u64 {
        self.left_oldest_first.load(Ordering::Acquire)
    }

    /// Drain buffer and return only the newest entry.
    ///
    /// The bags passed over are the `newest` read policy working, not loss at
    /// the port, and are counted as passed over.
    ///
    /// Thread-safe: can be called from any thread.
    pub fn pop_latest(&self) -> Option<PortMailboxDeliveredBag> {
        let mut latest: Option<PortMailboxQueuedFrame> = None;
        while let Some(frame) = self.pop_frame() {
            if let Some(passed_over) = latest.replace(frame) {
                passed_over.passed_over_for_a_newer_one();
            }
        }
        latest.map(PortMailboxQueuedFrame::taken_by_a_reader)
    }

    /// Drain the buffer and return the newest entry written on tick
    /// `newest_beat_tick` of the project's beat or an earlier one, or on none;
    /// entries written on a later tick stay queued, in their order, for a later
    /// read.
    ///
    /// As with [`Self::pop_latest`], the entries passed over are counted as that.
    /// It takes the mailbox exclusively, so no push lands between its pops and
    /// its pushes back and reorders what stays.
    pub(crate) fn pop_latest_written_on_a_beat_tick_at_most(
        &mut self,
        newest_beat_tick: i64,
    ) -> Option<PortMailboxDeliveredBag> {
        let mut latest: Option<PortMailboxQueuedFrame> = None;
        let mut written_on_a_later_tick = Vec::new();
        while let Some(frame) = self.pop_frame() {
            if frame
                .channel_user_header
                .beat_tick()
                .is_some_and(|beat_tick| beat_tick > newest_beat_tick)
            {
                written_on_a_later_tick.push(frame);
            } else if let Some(passed_over) = latest.replace(frame) {
                passed_over.passed_over_for_a_newer_one();
            }
        }
        for frame in written_on_a_later_tick {
            self.push_frame(frame);
        }
        latest.map(PortMailboxQueuedFrame::taken_by_a_reader)
    }

    /// Whether [`Self::pop_latest_written_on_a_beat_tick_at_most`] would take a frame off it: one
    /// queued that was written on `newest_beat_tick`, on an earlier tick, or on none. Every frame
    /// stays queued, in its order; called under the port map lock, as every push and pop is.
    pub(crate) fn holds_a_frame_written_on_a_beat_tick_at_most(
        &self,
        newest_beat_tick: i64,
    ) -> bool {
        let mut queued = Vec::with_capacity(self.queue.len());
        while let Some(frame) = self.queue.pop() {
            queued.push(frame);
        }
        let holds_one = queued.iter().any(|frame| {
            frame
                .channel_user_header
                .beat_tick()
                .is_none_or(|beat_tick| beat_tick <= newest_beat_tick)
        });
        for frame in queued {
            if let Err(frame) = self.queue.push(frame) {
                self.take_out_of_the_total(&frame);
                self.push_frame(frame);
            }
        }
        holds_one
    }

    /// The read mode of the port this mailbox serves.
    pub fn read_mode(&self) -> ReadMode {
        self.read_mode
    }

    /// Check if the mailbox is empty.
    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    /// Get the number of entries currently in the mailbox.
    pub fn len(&self) -> usize {
        self.queue.len()
    }

    /// Get the configured capacity (history depth).
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Drain all entries from the mailbox, each payload copied out.
    ///
    /// Thread-safe: can be called from any thread.
    pub fn drain(&self) -> impl Iterator<Item = Vec<u8>> + '_ {
        std::iter::from_fn(move || self.pop().map(|bag| bag.payload.to_vec()))
    }

    /// Hand every queued frame over to the mailbox replacing this one, oldest
    /// first, each re-measured by the replacement's own measure.
    ///
    /// A port whose window contract settles at `setup()` is re-sized from that
    /// contract, and `ArrayQueue` has a fixed capacity — so the replacement is
    /// a new queue and the frames already in flight have to move into it. They
    /// move rather than being dropped because a bag lost here would be lost
    /// where nothing counts it: eviction is charged to the link a frame arrived
    /// on, and a frame discarded by the swap arrived on a link that is still
    /// wired and still delivering. Each frame keeps the inbound link it came in
    /// on, so a later eviction is still charged to the right one, and any that
    /// overrun the replacement's depth are evicted and counted by it exactly as
    /// a burst would be.
    pub fn hand_every_queued_frame_over_to(&self, replacement: &PortMailbox) {
        while let Some(frame) = self.pop_frame() {
            let measure = replacement.measure_of(&frame.channel_user_header.payload_descriptor);
            replacement.push_frame(PortMailboxQueuedFrame { measure, ..frame });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::iceoryx2::loss_counters::DroppedBagCountsByInboundLink;

    /// The name a test that is not itself about naming pushes under.
    fn any_inbound_link_name() -> InboundLinkName {
        InboundLinkName::from("psource/out")
    }

    /// The payload alone, for the assertions that care only which bag survived.
    fn payload_of(bag: Option<PortMailboxDeliveredBag>) -> Option<Vec<u8>> {
        bag.map(|bag| bag.payload.to_vec())
    }

    /// Push `payload` as owned bytes under a header stamping its length.
    fn push_owned_bytes(
        mailbox: &PortMailbox,
        payload: Vec<u8>,
        dropped_bag_counter: &InboundLinkDroppedBagCounter,
        inbound_link_name: &InboundLinkName,
    ) {
        let channel_user_header = DataChannelSampleUserHeader::new(
            0,
            payload.len() as u32,
            crate::iceoryx2::MessageGroupBoundary::StartsGroup,
            crate::iceoryx2::DataChannelPayloadDescriptor::bytes(),
        );
        mailbox.push_frame_from_inbound_link(
            InputPortMessagePayload::OwnedBytes(payload),
            channel_user_header,
            dropped_bag_counter,
            inbound_link_name,
            Vec::new(),
        );
    }

    #[test]
    fn an_eviction_is_counted_against_the_link_whose_bag_was_lost() {
        let counts = DroppedBagCountsByInboundLink::default();
        let from_first_link = counts.counter_for_inbound_link("L-a");
        let from_second_link = counts.counter_for_inbound_link("L-b");
        let first_link_name = InboundLinkName::from("pfirst/out");
        let second_link_name = InboundLinkName::from("psecond/out");
        let mailbox = PortMailbox::new(1, ReadMode::ReadNextInOrder);

        push_owned_bytes(&mailbox, vec![1], &from_first_link, &first_link_name);
        push_owned_bytes(&mailbox, vec![2], &from_second_link, &second_link_name);

        assert_eq!(
            from_first_link.dropped_bag_count(),
            1,
            "the evicted bag was the first link's, so the first link must carry the loss"
        );
        assert_eq!(
            from_second_link.dropped_bag_count(),
            0,
            "the link that made room lost nothing and must not be charged for it"
        );
        assert_eq!(payload_of(mailbox.pop()), Some(vec![2]));
    }

    #[test]
    fn a_mailbox_with_room_counts_nothing() {
        let counts = DroppedBagCountsByInboundLink::default();
        let counter = counts.counter_for_inbound_link("L-roomy");
        let mailbox = PortMailbox::new(4, ReadMode::ReadNextInOrder);

        for byte in 0..4u8 {
            push_owned_bytes(&mailbox, vec![byte], &counter, &any_inbound_link_name());
        }

        assert_eq!(counter.dropped_bag_count(), 0);
        assert_eq!(mailbox.len(), 4);
    }

    /// The hand-over moves frames, it does not re-attribute them: a bag that
    /// arrived on one link is still that link's if the replacement evicts it,
    /// and order is unchanged.
    #[test]
    fn a_hand_over_keeps_each_frames_inbound_link_and_its_order() {
        let counts = DroppedBagCountsByInboundLink::default();
        let from_first_link = counts.counter_for_inbound_link("L-a");
        let from_second_link = counts.counter_for_inbound_link("L-b");
        let first_link_name = InboundLinkName::from("pfirst/out");
        let second_link_name = InboundLinkName::from("psecond/out");
        let settling = PortMailbox::new(4, ReadMode::ReadNextInOrder);
        push_owned_bytes(&settling, vec![1], &from_first_link, &first_link_name);
        push_owned_bytes(&settling, vec![2], &from_first_link, &first_link_name);
        push_owned_bytes(&settling, vec![3], &from_second_link, &second_link_name);

        let replacement = PortMailbox::new(1, ReadMode::ReadNextInOrder);
        settling.hand_every_queued_frame_over_to(&replacement);

        assert!(settling.is_empty(), "every frame moved");
        let survivor = replacement.pop().expect("the newest frame survives");
        assert_eq!(
            survivor.payload,
            vec![3],
            "the newest survives a shallower replacement, as under any other burst"
        );
        assert_eq!(
            survivor.inbound_link_name,
            Some(second_link_name),
            "a frame that moved mailboxes still names the link it arrived on"
        );
        assert_eq!(
            from_first_link.dropped_bag_count(),
            2,
            "both evicted bags were the first link's, and a swap does not launder them"
        );
        assert_eq!(from_second_link.dropped_bag_count(), 0);
    }

    /// A frame that arrived before the contract settled carries no measure —
    /// there was none to take. The replacement re-measures each on the way in,
    /// so the readiness gate counts what is really queued.
    #[test]
    fn a_hand_over_re_measures_every_frame_by_the_replacements_own_measure() {
        let counts = DroppedBagCountsByInboundLink::default();
        let counter = counts.counter_for_inbound_link("L-unmeasured");
        let settling = PortMailbox::new(4, ReadMode::ReadNextInOrder);
        for byte in 0..3u8 {
            push_owned_bytes(&settling, vec![byte], &counter, &any_inbound_link_name());
        }
        assert_eq!(
            settling.queued_frame_measure_total(),
            0,
            "a mailbox with no measure totals nothing"
        );

        let replacement = PortMailbox::new(4, ReadMode::ReadNextInOrder)
            .measuring_every_queued_frame_with(Arc::new(
                |_payload_descriptor: &DataChannelPayloadDescriptor| 10,
            ));
        settling.hand_every_queued_frame_over_to(&replacement);

        assert_eq!(
            replacement.queued_frame_measure_total(),
            30,
            "three one-byte frames, each measured at ten by the replacement's own measure"
        );
    }

    #[test]
    fn every_bag_a_sustained_overrun_evicts_is_counted() {
        let counts = DroppedBagCountsByInboundLink::default();
        let counter = counts.counter_for_inbound_link("L-overrun");
        let mailbox = PortMailbox::new(2, ReadMode::ReadNextInOrder);

        for byte in 0..10u8 {
            push_owned_bytes(&mailbox, vec![byte], &counter, &any_inbound_link_name());
        }
        let delivered = mailbox.drain().count() as u64;

        assert_eq!(delivered, 2);
        assert_eq!(
            counter.dropped_bag_count(),
            10 - delivered,
            "published minus delivered must be exactly what the counter reports"
        );
    }

    #[test]
    fn passing_over_bags_to_reach_the_newest_is_not_a_drop_at_the_port() {
        let counts = DroppedBagCountsByInboundLink::default();
        let counter = counts.counter_for_inbound_link("L-newest");
        let mailbox = PortMailbox::new(4, ReadMode::SkipToLatest);

        for byte in 0..10u8 {
            push_owned_bytes(&mailbox, vec![byte], &counter, &any_inbound_link_name());
        }

        assert_eq!(payload_of(mailbox.pop_latest()), Some(vec![9]));
        assert_eq!(
            counter.dropped_bag_count(),
            0,
            "ten bags into a depth-four `newest` mailbox evict six, and passing over them to \
             reach the newest is the profile working, never loss"
        );
    }

    /// The mailbox's whole part in explaining a loss: it says nothing itself,
    /// it signals the port's notice once for each bag it evicts, and never for
    /// one it had room for.
    #[test]
    fn an_installed_notice_is_signaled_for_every_evicted_bag_and_never_with_room() {
        let counts = DroppedBagCountsByInboundLink::default();
        let counter = counts.counter_for_inbound_link("L-noticed");
        let evictions_heard = Arc::new(AtomicU64::new(0));
        let heard_by_the_notice = Arc::clone(&evictions_heard);
        let mailbox = PortMailbox::new(2, ReadMode::ReadNextInOrder).reporting_every_eviction_to(
            Arc::new(move || {
                heard_by_the_notice.fetch_add(1, Ordering::Relaxed);
            }),
        );

        for byte in 0..2u8 {
            push_owned_bytes(&mailbox, vec![byte], &counter, &any_inbound_link_name());
        }
        assert_eq!(
            evictions_heard.load(Ordering::Relaxed),
            0,
            "a mailbox with room evicts nothing, so there is nothing to explain"
        );

        for byte in 2..6u8 {
            push_owned_bytes(&mailbox, vec![byte], &counter, &any_inbound_link_name());
        }
        assert_eq!(
            counter.dropped_bag_count(),
            4,
            "four bags past a depth of two are four evictions"
        );
        assert_eq!(
            evictions_heard.load(Ordering::Relaxed),
            counter.dropped_bag_count(),
            "the notice must hear exactly the bags the inbound link was charged for"
        );
    }

    /// A run on tick 5 of the beat reads the newest bag of tick 5 or before;
    /// the bag of tick 6, which a faster upstream already wrote, waits in the
    /// mailbox for the run on tick 6.
    #[test]
    fn a_run_on_a_tick_reads_no_bag_written_on_a_later_tick() {
        let counts = DroppedBagCountsByInboundLink::default();
        let counter = counts.counter_for_inbound_link("L-capped");
        let mut mailbox = PortMailbox::new(4, ReadMode::SkipToLatest);
        for (payload, beat_tick) in [(4u8, Some(4)), (5, Some(5)), (6, Some(6)), (0, None)] {
            mailbox.push_frame_from_inbound_link(
                InputPortMessagePayload::OwnedBytes(vec![payload]),
                DataChannelSampleUserHeader::new(
                    0,
                    1,
                    crate::iceoryx2::MessageGroupBoundary::StartsGroup,
                    crate::iceoryx2::DataChannelPayloadDescriptor::bytes(),
                )
                .written_on_the_beat_tick(beat_tick.map(|index| {
                    streamlib_ipc_types::BeatTickAMessageWasWrittenOn { index, pace_ns: 0 }
                })),
                &counter,
                &any_inbound_link_name(),
                Vec::new(),
            );
        }

        assert_eq!(
            payload_of(mailbox.pop_latest_written_on_a_beat_tick_at_most(5)),
            Some(vec![0]),
            "the newest bag no run on a later tick wrote"
        );
        assert_eq!(mailbox.len(), 1, "the bag of tick 6 waits");
        assert_eq!(
            payload_of(mailbox.pop_latest_written_on_a_beat_tick_at_most(5)),
            None
        );
        assert_eq!(
            payload_of(mailbox.pop_latest_written_on_a_beat_tick_at_most(6)),
            Some(vec![6])
        );
        assert_eq!(counter.dropped_bag_count(), 0);
    }
}
