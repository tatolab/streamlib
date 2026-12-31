// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What `WhipPublisher` and `WhepPlayer` show of their connection, live and in a recording: what
//! each stream sent or received each second, what was lost, and how long a round trip takes. One
//! of these outlives every session its node opens, so a new session starts no count again.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;

use tatolab_module_sdk::ModuleHost;
use tokio::time::Instant;
use webrtc::peer_connection::RTCPeerConnection;
use webrtc::stats::StatsReportType;

use crate::webrtc_peer_connection::TrackMedium;

#[cfg(test)]
mod tests;

/// How often a connection's figures are read and shown.
const FIGURES_ARE_SHOWN_EVERY: Duration = Duration::from_secs(1);

/// How long a session that closes waits for its last figures, out of the few seconds its node has
/// to stop.
const THE_LAST_FIGURES_ARE_READ_WITHIN: Duration = Duration::from_millis(250);

/// A jump in sequence numbers past this is a sender numbering afresh, not packets lost
/// (RFC 3550 appendix A.1's `MAX_DROPOUT`).
const A_JUMP_THAT_IS_NO_LOSS: u16 = 3000;

const ROUND_TRIP_TIME: &str = "round trip time, ms";

struct NamesOfASentStream {
    bytes_a_second: &'static str,
    packets: &'static str,
    /// Only video is asked for again: no other codec is offered with `nack`.
    packets_asked_for_again: Option<&'static str>,
    packets_lost: &'static str,
}

struct NamesOfAReceivedStream {
    bytes_a_second: &'static str,
    packets: &'static str,
    packets_lost: &'static str,
    dropped: &'static str,
}

const fn names_of_a_sent_stream(medium: TrackMedium) -> NamesOfASentStream {
    match medium {
        TrackMedium::Video => NamesOfASentStream {
            bytes_a_second: "video bytes sent a second",
            packets: "video packets sent",
            packets_asked_for_again: Some("video packets the receiver asked for again"),
            packets_lost: "video packets the receiver lost",
        },
        TrackMedium::Audio => NamesOfASentStream {
            bytes_a_second: "audio bytes sent a second",
            packets: "audio packets sent",
            packets_asked_for_again: None,
            packets_lost: "audio packets the receiver lost",
        },
    }
}

const fn names_of_a_received_stream(medium: TrackMedium) -> NamesOfAReceivedStream {
    match medium {
        TrackMedium::Video => NamesOfAReceivedStream {
            bytes_a_second: "video bytes received a second",
            packets: "video packets received",
            packets_lost: "video packets lost",
            dropped: "pictures dropped, their queue full",
        },
        TrackMedium::Audio => NamesOfAReceivedStream {
            bytes_a_second: "audio bytes received a second",
            packets: "audio packets received",
            packets_lost: "audio packets lost",
            dropped: "audio packets dropped, their queue full",
        },
    }
}

/// Shows that what a name names is a value now.
type ShowsAValue = Box<dyn Fn(&str, f64) + Send + Sync>;

/// A node's values, each shown again only once it is another.
struct ValuesShownAsTheyChange {
    shows_a_value: ShowsAValue,
    shown_last: HashMap<&'static str, f64>,
}

impl ValuesShownAsTheyChange {
    fn on(shows_a_value: ShowsAValue) -> Self {
        Self {
            shows_a_value,
            shown_last: HashMap::new(),
        }
    }

    fn show(&mut self, name: &'static str, value: f64) {
        if self.shown_last.insert(name, value) != Some(value) {
            (self.shows_a_value)(name, value);
        }
    }
}

fn shown_on(module_host: ModuleHost) -> ShowsAValue {
    Box::new(move |name, value| module_host.report_value(name, value))
}

/// The packets a receiver's report says were lost. The report's 24 bits are signed, below zero
/// once more packets arrived than were sent, and this library reads them unsigned.
fn packets_lost_in_a_report(reported: i64) -> u64 {
    if (0..1 << 23).contains(&reported) {
        reported.unsigned_abs()
    } else {
        0
    }
}

fn a_second(bytes: u64, elapsed: Duration) -> f64 {
    (bytes as f64 / elapsed.as_secs_f64().max(f64::EPSILON)).round()
}

/// What one session sent on one track so far, and what its receiver said of it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct SentOnATrack {
    bytes: u64,
    packets: u64,
    packets_asked_for_again: u64,
    packets_lost: u64,
}

impl SentOnATrack {
    /// What to count from up to `now`: `self`, or nothing where the library counts afresh, as it
    /// does for a stream it heard nothing of for a minute.
    fn or_nothing_if_counted_afresh_by(self, now: Self) -> Self {
        let counted_afresh = now.packets < self.packets
            || now.bytes < self.bytes
            || now.packets_asked_for_again < self.packets_asked_for_again;
        if counted_afresh {
            Self::default()
        } else {
            self
        }
    }

    /// These totals once a session that had sent `before` has sent `now`. The packets lost may
    /// fall: one that comes late is no longer lost.
    fn moved_on(self, before: Self, now: Self) -> Self {
        Self {
            bytes: self.bytes + now.bytes - before.bytes,
            packets: self.packets + now.packets - before.packets,
            packets_asked_for_again: self.packets_asked_for_again + now.packets_asked_for_again
                - before.packets_asked_for_again,
            packets_lost: self.packets_lost + now.packets_lost - before.packets_lost,
        }
    }
}

/// What one session sent so far.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct SentInASession {
    video: SentOnATrack,
    audio: SentOnATrack,
    round_trip_time_milliseconds: Option<f64>,
}

impl SentInASession {
    async fn read_from(peer_connection: &RTCPeerConnection) -> Self {
        let mut sent = Self::default();
        for figure in peer_connection.get_stats().await.reports.into_values() {
            match figure {
                StatsReportType::OutboundRTP(stream) => {
                    if let Some(track) = sent.track_of_kind(&stream.kind) {
                        track.bytes += stream.bytes_sent;
                        track.packets += stream.packets_sent;
                        track.packets_asked_for_again += stream.nack_count;
                    }
                }
                StatsReportType::RemoteInboundRTP(stream) => {
                    if let Some(track) = sent.track_of_kind(&stream.kind) {
                        track.packets_lost += packets_lost_in_a_report(stream.packets_lost);
                    }
                    // This library's round trip time is in milliseconds, where the W3C's is in
                    // seconds.
                    sent.round_trip_time_milliseconds = sent
                        .round_trip_time_milliseconds
                        .into_iter()
                        .chain(stream.round_trip_time)
                        .reduce(f64::max);
                }
                _ => {}
            }
        }
        sent
    }

    fn track_of_kind(&mut self, kind: &str) -> Option<&mut SentOnATrack> {
        match kind {
            "video" => Some(&mut self.video),
            "audio" => Some(&mut self.audio),
            _ => None,
        }
    }

    fn track(&self, medium: TrackMedium) -> SentOnATrack {
        match medium {
            TrackMedium::Video => self.video,
            TrackMedium::Audio => self.audio,
        }
    }
}

/// The figures of a `WhipPublisher`, over every session it opens.
pub(crate) struct FiguresOfAPublisher(Mutex<PublishedInEverySession>);

struct PublishedInEverySession {
    values: ValuesShownAsTheyChange,
    video: SentOnATrack,
    audio: SentOnATrack,
    open_sessions: usize,
}

impl FiguresOfAPublisher {
    pub(crate) fn shown_on(module_host: ModuleHost) -> Self {
        Self::shown_by(shown_on(module_host))
    }

    fn shown_by(shows_a_value: ShowsAValue) -> Self {
        Self(Mutex::new(PublishedInEverySession {
            values: ValuesShownAsTheyChange::on(shows_a_value),
            video: SentOnATrack::default(),
            audio: SentOnATrack::default(),
            open_sessions: 0,
        }))
    }

    /// Show what a session sent on each of `mediums` between two readings `elapsed` apart.
    fn a_session_moved_on(
        &self,
        mediums: &[TrackMedium],
        before: &SentInASession,
        now: &SentInASession,
        elapsed: Duration,
    ) {
        let mut published = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let PublishedInEverySession {
            values,
            video,
            audio,
            ..
        } = &mut *published;
        for &medium in mediums {
            let total = match medium {
                TrackMedium::Video => &mut *video,
                TrackMedium::Audio => &mut *audio,
            };
            let now = now.track(medium);
            let before = before.track(medium).or_nothing_if_counted_afresh_by(now);
            *total = total.moved_on(before, now);
            let names = names_of_a_sent_stream(medium);
            values.show(
                names.bytes_a_second,
                a_second(now.bytes - before.bytes, elapsed),
            );
            values.show(names.packets, total.packets as f64);
            if let Some(packets_asked_for_again) = names.packets_asked_for_again {
                values.show(
                    packets_asked_for_again,
                    total.packets_asked_for_again as f64,
                );
            }
            values.show(names.packets_lost, total.packets_lost as f64);
        }
        if let Some(milliseconds) = now.round_trip_time_milliseconds {
            values.show(ROUND_TRIP_TIME, milliseconds);
        }
    }

    /// A session opened on `mediums`: show each figure from zero, unless another session's stand.
    fn a_session_began(&self, mediums: &[TrackMedium]) {
        let is_the_only_one = {
            let mut published = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            published.open_sessions += 1;
            published.open_sessions == 1
        };
        if is_the_only_one {
            let nothing_sent = SentInASession::default();
            self.a_session_moved_on(mediums, &nothing_sent, &nothing_sent, Duration::ZERO);
        }
    }

    /// A session on `mediums` ended: nothing goes out on them any more, unless another session is
    /// open.
    fn a_session_ended(&self, mediums: &[TrackMedium]) {
        let mut published = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        published.open_sessions = published.open_sessions.saturating_sub(1);
        if published.open_sessions > 0 {
            return;
        }
        for &medium in mediums {
            published
                .values
                .show(names_of_a_sent_stream(medium).bytes_a_second, 0.0);
        }
    }
}

/// One session's figures as they were last read, and where they are shown.
struct ReadingsOfASession {
    figures: Arc<FiguresOfAPublisher>,
    peer_connection: Weak<RTCPeerConnection>,
    mediums: Vec<TrackMedium>,
    before: SentInASession,
    read_at: Instant,
}

impl ReadingsOfASession {
    /// Read what the session sent and show it; whether the session is still there.
    async fn read_and_show(&mut self) -> bool {
        let Some(peer_connection) = self.peer_connection.upgrade() else {
            return false;
        };
        let sent = SentInASession::read_from(&peer_connection).await;
        self.figures
            .a_session_moved_on(&self.mediums, &self.before, &sent, self.read_at.elapsed());
        self.before = sent;
        self.read_at = Instant::now();
        true
    }
}

/// A session's figures being read and shown until this is dropped.
pub(crate) struct ShowingWhatASessionSends {
    showing: tokio::task::JoinHandle<()>,
    figures: Arc<FiguresOfAPublisher>,
    mediums: Vec<TrackMedium>,
    readings: Arc<tokio::sync::Mutex<ReadingsOfASession>>,
}

impl ShowingWhatASessionSends {
    /// Show `mediums` of `peer_connection` in `figures`, from zero, each second.
    pub(crate) fn begin(
        figures: Arc<FiguresOfAPublisher>,
        peer_connection: Weak<RTCPeerConnection>,
        mediums: Vec<TrackMedium>,
    ) -> Self {
        figures.a_session_began(&mediums);
        let readings = Arc::new(tokio::sync::Mutex::new(ReadingsOfASession {
            figures: Arc::clone(&figures),
            peer_connection,
            mediums: mediums.clone(),
            before: SentInASession::default(),
            read_at: Instant::now(),
        }));
        let showing = tokio::spawn({
            let readings = Arc::clone(&readings);
            async move {
                loop {
                    tokio::time::sleep(FIGURES_ARE_SHOWN_EVERY).await;
                    if !readings.lock().await.read_and_show().await {
                        return;
                    }
                }
            }
        });
        Self {
            showing,
            figures,
            mediums,
            readings,
        }
    }

    /// Show what the session sent in the end, if the connection tells it soon.
    pub(crate) async fn show_the_last(&self) {
        self.showing.abort();
        let _ = tokio::time::timeout(THE_LAST_FIGURES_ARE_READ_WITHIN, async {
            self.readings.lock().await.read_and_show().await
        })
        .await;
    }
}

impl Drop for ShowingWhatASessionSends {
    fn drop(&mut self) {
        self.showing.abort();
        self.figures.a_session_ended(&self.mediums);
    }
}

/// The sequence numbers of one track, which tell how many packets were sent on it.
#[derive(Debug, Default)]
pub(crate) struct SequenceNumbersOfATrack {
    highest_sequence_number: Option<u16>,
}

impl SequenceNumbersOfATrack {
    /// The packets sent since the highest before `sequence_number`: none for one that comes late.
    fn packets_sent_up_to(&mut self, sequence_number: u16) -> u64 {
        let ahead = match self.highest_sequence_number {
            Some(highest) => sequence_number.wrapping_sub(highest),
            None => 1,
        };
        if ahead == 0 || ahead > u16::MAX - A_JUMP_THAT_IS_NO_LOSS {
            return 0;
        }
        self.highest_sequence_number = Some(sequence_number);
        if ahead < A_JUMP_THAT_IS_NO_LOSS {
            u64::from(ahead)
        } else {
            1
        }
    }
}

/// What arrived on a `WhepPlayer`'s tracks of one medium, over every session it opens.
#[derive(Debug, Default)]
pub(crate) struct ReceivedOnATrack {
    is_being_read: AtomicBool,
    bytes: AtomicU64,
    packets: AtomicU64,
    packets_sent: AtomicU64,
    dropped: AtomicU64,
}

impl ReceivedOnATrack {
    /// A track of the medium is read from now on.
    pub(crate) fn a_track_arrived(&self) {
        self.is_being_read.store(true, Ordering::Relaxed);
    }

    /// A packet of `byte_count` bytes arrived on the track `sequence_numbers` follows.
    pub(crate) fn a_packet_arrived(
        &self,
        sequence_numbers: &mut SequenceNumbersOfATrack,
        sequence_number: u16,
        byte_count: usize,
    ) {
        self.packets.fetch_add(1, Ordering::Relaxed);
        let packets_sent = sequence_numbers.packets_sent_up_to(sequence_number);
        self.packets_sent.fetch_add(packets_sent, Ordering::Release);
        self.bytes.fetch_add(byte_count as u64, Ordering::Relaxed);
    }

    /// A picture or a packet of sound found its queue full.
    pub(crate) fn dropped_one(&self) {
        self.dropped.fetch_add(1, Ordering::Relaxed);
    }
}

/// What arrived on a `WhepPlayer`'s tracks, over every session it opens.
#[derive(Debug, Default)]
pub(crate) struct ReceivedByAPlayer {
    video: ReceivedOnATrack,
    audio: ReceivedOnATrack,
}

impl ReceivedByAPlayer {
    pub(crate) fn track(&self, medium: TrackMedium) -> &ReceivedOnATrack {
        match medium {
            TrackMedium::Video => &self.video,
            TrackMedium::Audio => &self.audio,
        }
    }
}

/// The figures of a `WhepPlayer`, as they were last shown.
struct FiguresOfAPlayer {
    received: Arc<ReceivedByAPlayer>,
    values: ValuesShownAsTheyChange,
    bytes_before: [u64; 2],
    shown_at: Instant,
}

impl FiguresOfAPlayer {
    fn of(received: Arc<ReceivedByAPlayer>, shows_a_value: ShowsAValue) -> Self {
        Self {
            received,
            values: ValuesShownAsTheyChange::on(shows_a_value),
            bytes_before: [0; 2],
            shown_at: Instant::now(),
        }
    }

    /// Show each figure of each medium that arrived by `now`.
    fn show(&mut self, now: Instant) {
        let elapsed = now.saturating_duration_since(self.shown_at);
        self.shown_at = now;
        self.show_with_bytes_a_second(|bytes| a_second(bytes, elapsed));
    }

    /// Show each figure as it ends: nothing arrives any more.
    fn show_the_last(&mut self) {
        self.show_with_bytes_a_second(|_| 0.0);
    }

    fn show_with_bytes_a_second(&mut self, bytes_a_second: impl Fn(u64) -> f64) {
        let mediums = [TrackMedium::Video, TrackMedium::Audio];
        for (medium, bytes_before) in mediums.into_iter().zip(&mut self.bytes_before) {
            let track = self.received.track(medium);
            if !track.is_being_read.load(Ordering::Relaxed) {
                continue;
            }
            let names = names_of_a_received_stream(medium);
            let bytes = track.bytes.load(Ordering::Relaxed);
            // Read first, so a packet arriving meanwhile is not taken for a lost one.
            let packets_sent = track.packets_sent.load(Ordering::Acquire);
            let packets = track.packets.load(Ordering::Relaxed);
            self.values
                .show(names.bytes_a_second, bytes_a_second(bytes - *bytes_before));
            self.values.show(names.packets, packets as f64);
            self.values.show(
                names.packets_lost,
                packets_sent.saturating_sub(packets) as f64,
            );
            self.values
                .show(names.dropped, track.dropped.load(Ordering::Relaxed) as f64);
            *bytes_before = bytes;
        }
    }
}

/// A player's figures being shown until this is dropped, the last of them as it is.
pub(crate) struct ShowingWhatAPlayerReceives {
    showing: tokio::task::JoinHandle<()>,
    figures: Arc<Mutex<FiguresOfAPlayer>>,
}

impl ShowingWhatAPlayerReceives {
    /// Show `received` on the node of `module_host` each second, on `runtime`.
    pub(crate) fn begin(
        runtime: &tokio::runtime::Runtime,
        received: Arc<ReceivedByAPlayer>,
        module_host: ModuleHost,
    ) -> Self {
        let figures = Arc::new(Mutex::new(FiguresOfAPlayer::of(
            received,
            shown_on(module_host),
        )));
        let showing = runtime.spawn({
            let figures = Arc::clone(&figures);
            async move {
                loop {
                    tokio::time::sleep(FIGURES_ARE_SHOWN_EVERY).await;
                    figures
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .show(Instant::now());
                }
            }
        });
        Self { showing, figures }
    }
}

impl Drop for ShowingWhatAPlayerReceives {
    fn drop(&mut self) {
        self.showing.abort();
        self.figures
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .show_the_last();
    }
}
