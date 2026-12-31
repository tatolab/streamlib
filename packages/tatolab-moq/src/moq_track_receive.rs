// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A receive node's thread: it asks its gateway for a track every second and
//! writes what the gateway reads onto the node's `content` output, each object
//! re-based onto the project's clock.

use std::time::{Duration, Instant};

use iceoryx2::port::listener::Listener;
use iceoryx2::port::notifier::Notifier;
use iceoryx2::prelude::ipc_threadsafe;

use crate::error::{MoqModuleError, Result};
use crate::moq_catalog::{
    packets_stream_facts_read_from_hang_catalog_entry,
    the_track_carries_its_timestamp_in_the_hang_legacy_container,
};
use crate::moq_figures::MoqReceivedTrackOutputThatIsCounted;
use crate::moq_hang_legacy_container::read_hang_legacy_container_media_frame;
use crate::moq_node_ipc::{
    MoqGatewayControlMessage, MoqNodeIpc, MoqNodeSlicePublisher, MoqNodeSliceSubscriber,
    MoqReceivedContentSampleKind, MoqTrackContentReceivedFromTheGatewayHeader, publish_slice,
};
use crate::moq_node_thread::MoqNodeThread;

/// How often a running receive node asks its gateway for its track again.
pub const A_RECEIVE_REQUEST_IS_SENT_AGAIN_EVERY: Duration = Duration::from_secs(1);

/// The longest the receive waits for its gateway's wake before it checks for a
/// stop and whether its request is due again.
const THE_RECEIVE_WAKES_AT_LEAST_EVERY: Duration = Duration::from_millis(50);

/// The most samples a pass writes before it sends its request again or sees
/// a stop.
const CONTENT_SAMPLES_A_PASS_WRITES: usize = 64;

/// How long a receive of the same node this one takes over from has to end.
const A_RECEIVE_BEFORE_ENDS_WITHIN: Duration = Duration::from_secs(2);

/// What a receive node's thread holds while it reads.
struct MoqTrackReceiveOpened {
    _ipc: MoqNodeIpc,
    control: MoqNodeSlicePublisher<()>,
    gateway_wake: Notifier<ipc_threadsafe::Service>,
    content: MoqNodeSliceSubscriber<MoqTrackContentReceivedFromTheGatewayHeader>,
    wake: Listener<ipc_threadsafe::Service>,
    request: Vec<u8>,
}

impl MoqTrackReceiveOpened {
    /// Open what asks `asked`'s gateway for its track and what that gateway writes it on.
    fn open(ipc: MoqNodeIpc, asked: &MoqTrackReceiveAsked) -> Result<Self> {
        let control = ipc.gateway_control_publisher(&asked.gateway_node)?;
        let gateway_wake = ipc.notifier(&ipc.service_names.gateway_wake(&asked.gateway_node))?;
        let content = ipc.receive_content_subscriber(&asked.receive_node)?;
        let wake = ipc.listener(&ipc.service_names.receive_wake(&asked.receive_node))?;
        let request = serde_json::to_vec(&MoqGatewayControlMessage::TrackReceiveRequested {
            receive_node: asked.receive_node.clone(),
            broadcast: asked.broadcast.clone(),
            track: asked.track.clone(),
            max_age_milliseconds: u64::try_from(asked.max_age.as_millis()).unwrap_or(u64::MAX),
        })
        .map_err(|refusal| MoqModuleError::Refused {
            what: format!("the receive request does not serialize: {refusal}"),
        })?;
        Ok(Self {
            _ipc: ipc,
            control,
            gateway_wake,
            content,
            wake,
            request,
        })
    }
}

/// What a receive node's `content` output carries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MoqReceivedTrackContent {
    /// Packets units coded as the codec named; empty for a plain byte stream.
    Packets { codec: String },
    /// A module's named type, each object the bytes its class packs.
    Named,
}

/// Where a receive node writes what its gateway reads.
pub trait MoqReceivedTrackOutput: Send {
    /// Write one object stamped `timestamp_ns` on the project's clock; whether
    /// it was written.
    fn write_object(&mut self, payload: &[u8], timestamp_ns: i64, starts_group: bool) -> bool;
    /// Count `given_up_group_count` groups lost before the next write.
    fn declare_groups_given_up(&mut self, given_up_group_count: u64);
    /// State the Packets stream facts the track's remote hang entry states,
    /// as one JSON object of `PacketsStreamFacts`' fields.
    fn set_packets_stream_facts_read_from_the_remote_catalog_entry(
        &mut self,
        packets_stream_facts: &serde_json::Value,
    );
    /// Show on the node that what `name` names is `value` now.
    fn show_a_value(&mut self, name: &str, value: f64);
    /// The project's clock now, in nanoseconds.
    fn project_time_now_ns(&self) -> i64;
}

/// What a receive node asks its gateway for.
#[derive(Debug, Clone)]
pub struct MoqTrackReceiveAsked {
    pub receive_node: String,
    pub gateway_node: String,
    pub broadcast: String,
    pub track: String,
    pub max_age: Duration,
}

/// The receive node's running thread.
pub struct MoqTrackReceiveThread {
    thread: MoqNodeThread,
}

impl MoqTrackReceiveThread {
    /// Ask for `asked` on `ipc` and write what arrives to `output`. A receive of
    /// the same node this process runs already is stopped first, so one asking
    /// for another track takes its content and wake services from it.
    pub fn spawn(
        ipc: MoqNodeIpc,
        asked: MoqTrackReceiveAsked,
        output: Box<dyn MoqReceivedTrackOutput>,
    ) -> Result<Self> {
        let holding = ipc.service_names.receive_content(&asked.receive_node);
        let thread = MoqNodeThread::spawn_holding(
            &holding,
            "moq-track-receive",
            A_RECEIVE_BEFORE_ENDS_WITHIN,
            || MoqTrackReceiveOpened::open(ipc, &asked),
            move |opened, stop_signal| {
                let mut writing = MoqReceivedContentWriting::default();
                let mut request_last_sent_at: Option<Instant> = None;
                let mut output = MoqReceivedTrackOutputThatIsCounted::of(output, Instant::now());
                while !stop_signal.is_requested() {
                    let now = Instant::now();
                    if request_last_sent_at.is_none_or(|sent_at| {
                        now >= sent_at + A_RECEIVE_REQUEST_IS_SENT_AGAIN_EVERY
                    }) {
                        match publish_slice(&opened.control, (), &opened.request) {
                            Ok(()) => {
                                let _ = opened.gateway_wake.notify();
                            }
                            Err(refusal) => {
                                tracing::debug!(
                                    "MoqTrackReceive: the request was not sent: {refusal}"
                                )
                            }
                        }
                        request_last_sent_at = Some(now);
                    }
                    let mut content_is_left_to_write = true;
                    for _ in 0..CONTENT_SAMPLES_A_PASS_WRITES {
                        match opened.content.receive() {
                            Ok(Some(sample)) => writing.write_the_sample(
                                *sample.user_header(),
                                sample.payload(),
                                &mut output,
                            ),
                            Ok(None) => {
                                content_is_left_to_write = false;
                                break;
                            }
                            Err(refusal) => {
                                tracing::debug!(
                                    "MoqTrackReceive: content did not read: {refusal:?}"
                                );
                                content_is_left_to_write = false;
                                break;
                            }
                        }
                    }
                    output.show_when_due(now);
                    if !content_is_left_to_write {
                        let _ = opened
                            .wake
                            .timed_wait(|_| {}, THE_RECEIVE_WAKES_AT_LEAST_EVERY);
                    }
                }
                output.show(Instant::now());
            },
        )?;
        Ok(Self { thread })
    }

    /// Stop the thread and wait up to `timeout` for it; whether it ended.
    pub fn stop_and_join(&mut self, timeout: Duration) -> bool {
        self.thread.stop_and_join(timeout)
    }
}

/// The writing of what a gateway sent onto the output, carried across samples.
#[derive(Debug)]
pub struct MoqReceivedContentWriting {
    header_of_the_sample_before: Option<MoqTrackContentReceivedFromTheGatewayHeader>,
    timestamps_ride_the_hang_legacy_container: bool,
    track_timestamp_rebasing: TrackTimestampRebasedOntoTheProjectClock,
    waiting_for_a_group_start: bool,
}

impl Default for MoqReceivedContentWriting {
    fn default() -> Self {
        Self {
            header_of_the_sample_before: None,
            timestamps_ride_the_hang_legacy_container: false,
            track_timestamp_rebasing: TrackTimestampRebasedOntoTheProjectClock::default(),
            waiting_for_a_group_start: true,
        }
    }
}

impl MoqReceivedContentWriting {
    /// How many groups samples overwritten unread before `header` cost: each group they opened or
    /// gave up, and the one being read, whose end may be among them. `None` where none was.
    fn groups_lost_with_the_samples_overwritten_before(
        &self,
        header: &MoqTrackContentReceivedFromTheGatewayHeader,
    ) -> Option<u64> {
        let before = self.header_of_the_sample_before?;
        if header.sequence_number <= before.sequence_number + 1 {
            return None;
        }
        let groups_this_sample_tells_of = header.groups_given_up + u64::from(header.starts_group);
        let groups_nobody_told_of = header
            .groups_opened_or_given_up_so_far
            .saturating_sub(before.groups_opened_or_given_up_so_far)
            .saturating_sub(groups_this_sample_tells_of);
        Some(groups_nobody_told_of + u64::from(!self.waiting_for_a_group_start))
    }

    /// Write one sample the gateway sent.
    pub fn write_the_sample(
        &mut self,
        header: MoqTrackContentReceivedFromTheGatewayHeader,
        payload: &[u8],
        output: &mut dyn MoqReceivedTrackOutput,
    ) {
        if let Some(groups_lost) = self.groups_lost_with_the_samples_overwritten_before(&header) {
            if groups_lost > 0 {
                output.declare_groups_given_up(groups_lost);
            }
            self.waiting_for_a_group_start = true;
        }
        self.header_of_the_sample_before = Some(header);
        match header.kind {
            kind if kind == MoqReceivedContentSampleKind::CatalogEntry as u32 => {
                let section_and_entry = serde_json::from_slice::<serde_json::Value>(payload).ok();
                self.timestamps_ride_the_hang_legacy_container =
                    the_track_carries_its_timestamp_in_the_hang_legacy_container(
                        section_and_entry.as_ref(),
                    );
                if let Some(packets_stream_facts) = section_and_entry
                    .as_ref()
                    .and_then(packets_stream_facts_read_from_hang_catalog_entry)
                {
                    output.set_packets_stream_facts_read_from_the_remote_catalog_entry(
                        &packets_stream_facts,
                    );
                }
            }
            kind if kind == MoqReceivedContentSampleKind::GroupsGivenUp as u32 => {
                output.declare_groups_given_up(header.groups_given_up);
            }
            kind if kind == MoqReceivedContentSampleKind::TheGroupBeingReadEndedEarly as u32 => {
                if !self.waiting_for_a_group_start {
                    output.declare_groups_given_up(1);
                    self.waiting_for_a_group_start = true;
                }
            }
            kind if kind == MoqReceivedContentSampleKind::Object as u32 => {
                let starts_group = header.starts_group != 0;
                if self.waiting_for_a_group_start && !starts_group {
                    return;
                }
                self.waiting_for_a_group_start = false;
                let (track_timestamp_ns, unit_payload) =
                    if self.timestamps_ride_the_hang_legacy_container {
                        match read_hang_legacy_container_media_frame(payload) {
                            Ok(media_frame) => (
                                Some(i128::from(media_frame.timestamp_microseconds) * 1_000),
                                media_frame.codec_payload_bytes,
                            ),
                            Err(refusal) => {
                                tracing::debug!("MoqTrackReceive: {refusal}");
                                output.declare_groups_given_up(1);
                                self.waiting_for_a_group_start = true;
                                return;
                            }
                        }
                    } else {
                        (
                            (header.object_timestamp_ns != 0)
                                .then(|| i128::from(header.object_timestamp_ns)),
                            payload,
                        )
                    };
                let timestamp_ns = self
                    .track_timestamp_rebasing
                    .stamp_on_the_project_clock(track_timestamp_ns, output.project_time_now_ns());
                if !output.write_object(unit_payload, timestamp_ns, starts_group) {
                    output.declare_groups_given_up(1);
                    self.waiting_for_a_group_start = true;
                }
            }
            _ => {}
        }
    }
}

/// How far a re-based stamp may fall behind the object's arrival before the
/// track is taken to have jumped and the offset is taken again.
const A_REBASED_STAMP_FALLS_BEHIND_ARRIVAL_BY_AT_MOST: Duration = Duration::from_secs(1);

/// How far a re-based stamp may run ahead of the object's arrival; the group a
/// joining reader is handed in one burst is written at its arrival.
const A_REBASED_STAMP_RUNS_AHEAD_OF_ARRIVAL_BY_AT_MOST: Duration = Duration::from_millis(100);

/// How far a track's timestamp may step back, a reordered frame, before the
/// track is taken to have restarted.
const A_TRACKS_TIMESTAMP_STEPS_BACK_BY_AT_MOST: Duration = Duration::from_millis(250);

/// A track's own timestamps restated on the project's clock: each plus one
/// offset taken at the first object, lowered when an object arrives earlier
/// than it allows, so the track's spacing survives arrival jitter.
#[derive(Debug, Default)]
pub struct TrackTimestampRebasedOntoTheProjectClock {
    offset_ns: Option<i128>,
    latest_track_timestamp_ns: Option<i128>,
}

impl TrackTimestampRebasedOntoTheProjectClock {
    /// The stamp of an object stamped `track_timestamp_ns` by its writer and
    /// arriving at `arrival_ns`; an object carrying no timestamp is stamped at
    /// arrival.
    pub fn stamp_on_the_project_clock(
        &mut self,
        track_timestamp_ns: Option<i128>,
        arrival_ns: i64,
    ) -> i64 {
        let Some(track_timestamp_ns) = track_timestamp_ns else {
            return arrival_ns;
        };
        let arrival_ns_wide = i128::from(arrival_ns);
        let the_track_stepped_back = self.latest_track_timestamp_ns.is_some_and(|latest| {
            latest - track_timestamp_ns
                > A_TRACKS_TIMESTAMP_STEPS_BACK_BY_AT_MOST.as_nanos() as i128
        });
        let largest_lead_over_arrival_ns =
            A_REBASED_STAMP_RUNS_AHEAD_OF_ARRIVAL_BY_AT_MOST.as_nanos() as i128;
        let the_rebased_stamp_falls_too_far_behind = |offset_ns: i128| {
            arrival_ns_wide - (track_timestamp_ns + offset_ns)
                > A_REBASED_STAMP_FALLS_BEHIND_ARRIVAL_BY_AT_MOST.as_nanos() as i128
        };
        let offset_ns = match self.offset_ns {
            Some(offset_ns)
                if !the_track_stepped_back
                    && !the_rebased_stamp_falls_too_far_behind(offset_ns) =>
            {
                offset_ns.min(arrival_ns_wide + largest_lead_over_arrival_ns - track_timestamp_ns)
            }
            _ => arrival_ns_wide - track_timestamp_ns,
        };
        self.offset_ns = Some(offset_ns);
        self.latest_track_timestamp_ns = Some(
            self.latest_track_timestamp_ns
                .filter(|_| !the_track_stepped_back)
                .map_or(track_timestamp_ns, |latest| latest.max(track_timestamp_ns)),
        );
        i64::try_from(track_timestamp_ns + offset_ns).unwrap_or(arrival_ns)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct ReceivedObjectsWritten {
        objects: Vec<(Vec<u8>, i64, bool)>,
        groups_given_up: u64,
    }

    impl MoqReceivedTrackOutput for ReceivedObjectsWritten {
        fn write_object(&mut self, payload: &[u8], timestamp_ns: i64, starts_group: bool) -> bool {
            self.objects
                .push((payload.to_vec(), timestamp_ns, starts_group));
            true
        }
        fn declare_groups_given_up(&mut self, given_up_group_count: u64) {
            self.groups_given_up += given_up_group_count;
        }
        fn set_packets_stream_facts_read_from_the_remote_catalog_entry(
            &mut self,
            _packets_stream_facts: &serde_json::Value,
        ) {
        }
        fn show_a_value(&mut self, _name: &str, _value: f64) {}
        fn project_time_now_ns(&self) -> i64 {
            9_000_000_000
        }
    }

    fn received_sample_header(
        sequence_number: u64,
        kind: MoqReceivedContentSampleKind,
    ) -> MoqTrackContentReceivedFromTheGatewayHeader {
        MoqTrackContentReceivedFromTheGatewayHeader {
            sequence_number,
            groups_given_up: 0,
            groups_opened_or_given_up_so_far: 0,
            object_timestamp_ns: 0,
            kind: kind as u32,
            starts_group: 1,
        }
    }

    #[test]
    fn an_object_of_a_legacy_container_track_is_written_as_the_bare_unit_at_the_containers_stamp() {
        let mut writing = MoqReceivedContentWriting::default();
        let mut output = ReceivedObjectsWritten::default();
        let catalog_entry = serde_json::json!({
            "section": "video",
            "entry": {"codec": "avc1.64001f", "codedWidth": 1280, "codedHeight": 720},
        });
        writing.write_the_sample(
            received_sample_header(0, MoqReceivedContentSampleKind::CatalogEntry),
            catalog_entry.to_string().as_bytes(),
            &mut output,
        );
        let access_unit = [0x00, 0x00, 0x00, 0x01, 0x65, 0x88];
        let mut media_frame_bytes = Vec::new();
        crate::moq_hang_legacy_container::write_hang_legacy_container_media_frame(
            &mut media_frame_bytes,
            33_000_000,
            &access_unit,
        )
        .unwrap();
        writing.write_the_sample(
            received_sample_header(1, MoqReceivedContentSampleKind::Object),
            &media_frame_bytes,
            &mut output,
        );
        assert_eq!(
            output.objects,
            vec![(access_unit.to_vec(), 9_000_000_000, true)]
        );
    }

    #[test]
    fn an_object_ending_inside_the_containers_varint_gives_up_its_group() {
        let mut writing = MoqReceivedContentWriting::default();
        let mut output = ReceivedObjectsWritten::default();
        let catalog_entry = serde_json::json!({"section": "audio", "entry": {"codec": "opus", "sampleRate": 48000, "numberOfChannels": 2}});
        writing.write_the_sample(
            received_sample_header(0, MoqReceivedContentSampleKind::CatalogEntry),
            catalog_entry.to_string().as_bytes(),
            &mut output,
        );
        writing.write_the_sample(
            received_sample_header(1, MoqReceivedContentSampleKind::Object),
            &[0x80, 0x01],
            &mut output,
        );
        assert!(output.objects.is_empty());
        assert_eq!(output.groups_given_up, 1);
    }

    /// Write one bare object onto `output`, `groups_so_far` into the read.
    fn write_an_object(
        writing: &mut MoqReceivedContentWriting,
        output: &mut ReceivedObjectsWritten,
        sequence_number: u64,
        groups_so_far: u64,
        starts_group: bool,
    ) {
        writing.write_the_sample(
            MoqTrackContentReceivedFromTheGatewayHeader {
                groups_opened_or_given_up_so_far: groups_so_far,
                starts_group: u32::from(starts_group),
                ..received_sample_header(sequence_number, MoqReceivedContentSampleKind::Object)
            },
            b"object",
            output,
        );
    }

    #[test]
    fn the_groups_a_gateway_gave_up_are_declared() {
        let mut writing = MoqReceivedContentWriting::default();
        let mut output = ReceivedObjectsWritten::default();
        writing.write_the_sample(
            MoqTrackContentReceivedFromTheGatewayHeader {
                groups_given_up: 3,
                groups_opened_or_given_up_so_far: 3,
                starts_group: 0,
                ..received_sample_header(0, MoqReceivedContentSampleKind::GroupsGivenUp)
            },
            &[],
            &mut output,
        );
        assert_eq!(output.groups_given_up, 3);
    }

    /// Mental-revert: declare one group for each run of samples overwritten, and a receive that
    /// fell five groups behind says it lost one.
    #[test]
    fn a_receive_that_falls_behind_declares_every_group_it_missed_once() {
        let mut writing = MoqReceivedContentWriting::default();
        let mut output = ReceivedObjectsWritten::default();
        write_an_object(&mut writing, &mut output, 0, 1, true);
        write_an_object(&mut writing, &mut output, 40, 6, true);
        assert_eq!(
            output.groups_given_up, 5,
            "the one being read and the four missed whole"
        );

        write_an_object(&mut writing, &mut output, 44, 6, false);
        assert_eq!(output.groups_given_up, 6, "the group being read is cut");
        write_an_object(&mut writing, &mut output, 47, 6, false);
        writing.write_the_sample(
            MoqTrackContentReceivedFromTheGatewayHeader {
                groups_opened_or_given_up_so_far: 6,
                starts_group: 0,
                ..received_sample_header(
                    48,
                    MoqReceivedContentSampleKind::TheGroupBeingReadEndedEarly,
                )
            },
            &[],
            &mut output,
        );
        assert_eq!(output.groups_given_up, 6, "and was already declared");

        write_an_object(&mut writing, &mut output, 60, 9, false);
        assert_eq!(
            output.groups_given_up, 9,
            "a group whose start was overwritten is lost with the two before it"
        );
        assert_eq!(output.objects.len(), 2);
    }

    #[test]
    fn a_receive_started_again_part_way_through_a_read_declares_nothing_lost() {
        let mut writing = MoqReceivedContentWriting::default();
        let mut output = ReceivedObjectsWritten::default();
        write_an_object(&mut writing, &mut output, 900, 30, false);
        write_an_object(&mut writing, &mut output, 901, 31, true);
        assert_eq!(output.groups_given_up, 0);
        assert_eq!(output.objects.len(), 1);
    }

    #[test]
    fn the_track_keeps_its_spacing_and_a_restart_re_anchors_it() {
        let mut rebasing = TrackTimestampRebasedOntoTheProjectClock::default();
        assert_eq!(
            rebasing.stamp_on_the_project_clock(Some(1_000_000_000), 5_000_000_000),
            5_000_000_000
        );
        assert_eq!(
            rebasing.stamp_on_the_project_clock(Some(1_033_000_000), 5_045_000_000),
            5_033_000_000
        );
        assert_eq!(
            rebasing.stamp_on_the_project_clock(Some(0), 6_000_000_000),
            6_000_000_000
        );
        assert_eq!(rebasing.stamp_on_the_project_clock(None, 7), 7);
    }
}
