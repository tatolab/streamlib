// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a gateway and a receive node show of the tracks they carry, live and in a recording: what
//! went by each second, what was lost, and how the connection to the relay does.

use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, Instant};

use crate::moq_track_receive::MoqReceivedTrackOutput;

#[cfg(test)]
mod tests;

/// How often a node's figures are shown.
const FIGURES_ARE_SHOWN_EVERY: Duration = Duration::from_secs(1);

const ROUND_TRIP_TIME: &str = "round trip time to the relay, ms";
const BYTES_SENT_TO_THE_RELAY: &str = "bytes sent to the relay a second";
const PACKETS_SENT_TO_THE_RELAY: &str = "packets sent to the relay";
const PACKETS_LOST_ON_THE_WAY: &str = "packets lost on the way to the relay";

const BYTES_RECEIVED: &str = "bytes received a second";
const OBJECTS_RECEIVED: &str = "objects received";
const GROUPS_LOST: &str = "groups lost";

/// Shows on a node that what a name names is a value now.
pub type MoqShowsAValue = Box<dyn FnMut(&str, f64) + Send>;

/// Values, each shown again only once it is another.
#[derive(Default)]
struct ValuesShownAsTheyChange {
    shown_last: HashMap<String, f64>,
}

impl ValuesShownAsTheyChange {
    fn show(&mut self, name: &str, value: f64, shows_a_value: &mut dyn FnMut(&str, f64)) {
        if self.shown_last.get(name) != Some(&value) {
            self.shown_last.insert(name.to_owned(), value);
            shows_a_value(name, value);
        }
    }
}

/// A connection's count, which starts again at zero with each connection, over all of them.
#[derive(Debug, Default)]
struct CountOverEveryConnection {
    total: u64,
    counted_last: u64,
}

impl CountOverEveryConnection {
    /// The next count is another connection's.
    fn the_connection_ended(&mut self) {
        self.counted_last = 0;
    }

    /// Take the newest count; how far the total moved.
    fn take(&mut self, counted: u64) -> u64 {
        let moved = counted.checked_sub(self.counted_last).unwrap_or(counted);
        self.counted_last = counted;
        self.total += moved;
        moved
    }
}

fn a_second(bytes: u64, elapsed: Duration) -> f64 {
    (bytes as f64 / elapsed.as_secs_f64().max(f64::EPSILON)).round()
}

/// What a gateway published of one track.
#[derive(Debug, Default)]
pub(crate) struct MoqPublishedTrackFigures {
    bytes_since_shown: u64,
    objects_published: u64,
    objects_not_published: u64,
}

impl MoqPublishedTrackFigures {
    /// An object of `byte_count` bytes was written at the relay's session, or was not.
    pub(crate) fn an_object_was_written(&mut self, byte_count: usize, was_published: bool) {
        if was_published {
            self.objects_published += 1;
            self.bytes_since_shown += byte_count as u64;
        } else {
            self.objects_not_published += 1;
        }
    }

    /// `object_count` objects never reached the gateway.
    pub(crate) fn objects_were_lost(&mut self, object_count: u64) {
        self.objects_not_published += object_count;
    }
}

/// The figures of a gateway, by track and of its connection.
pub(crate) struct MoqGatewayFigures {
    shows_a_value: MoqShowsAValue,
    values: ValuesShownAsTheyChange,
    shown_at: Instant,
    tracks: BTreeMap<String, MoqPublishedTrackFigures>,
    bytes_sent: CountOverEveryConnection,
    packets_sent: CountOverEveryConnection,
    packets_lost: CountOverEveryConnection,
}

impl MoqGatewayFigures {
    pub(crate) fn shown_by(shows_a_value: MoqShowsAValue, now: Instant) -> Self {
        Self {
            shows_a_value,
            values: ValuesShownAsTheyChange::default(),
            shown_at: now,
            tracks: BTreeMap::new(),
            bytes_sent: CountOverEveryConnection::default(),
            packets_sent: CountOverEveryConnection::default(),
            packets_lost: CountOverEveryConnection::default(),
        }
    }

    /// The figures of the track named `track`, begun at zero.
    pub(crate) fn of_the_track(&mut self, track: &str) -> &mut MoqPublishedTrackFigures {
        self.tracks.entry(track.to_owned()).or_default()
    }

    /// Whether they were last shown long enough before `now` to be shown again.
    pub(crate) fn are_due(&self, now: Instant) -> bool {
        now >= self.shown_at + FIGURES_ARE_SHOWN_EVERY
    }

    /// Show each figure that changed by `now`, `connection` being what the connection tells of
    /// itself, while there is one.
    pub(crate) fn show(&mut self, now: Instant, connection: Option<moq_net::session::Stats>) {
        let elapsed = now.saturating_duration_since(self.shown_at);
        self.shown_at = now;
        self.show_with_bytes_a_second(connection, |bytes| a_second(bytes, elapsed));
    }

    /// Show each figure as it ends: nothing goes out any more.
    pub(crate) fn show_the_last(&mut self, connection: Option<moq_net::session::Stats>) {
        self.show_with_bytes_a_second(connection, |_| 0.0);
    }

    /// The connection ended, or another takes its place, whose counts begin at zero.
    pub(crate) fn the_connection_ended(&mut self) {
        for count in [
            &mut self.bytes_sent,
            &mut self.packets_sent,
            &mut self.packets_lost,
        ] {
            count.the_connection_ended();
        }
    }

    fn show_with_bytes_a_second(
        &mut self,
        connection: Option<moq_net::session::Stats>,
        bytes_a_second: impl Fn(u64) -> f64,
    ) {
        if connection.is_none() {
            self.the_connection_ended();
        }
        let mut show =
            |name: &str, value: f64| self.values.show(name, value, &mut *self.shows_a_value);
        for (track, figures) in &mut self.tracks {
            let bytes = std::mem::take(&mut figures.bytes_since_shown);
            show(
                &format!("bytes published a second, {track}"),
                bytes_a_second(bytes),
            );
            show(
                &format!("objects published, {track}"),
                figures.objects_published as f64,
            );
            show(
                &format!("objects not published, {track}"),
                figures.objects_not_published as f64,
            );
        }
        let Some(connection) = connection else {
            if self.bytes_sent.total > 0 {
                show(BYTES_SENT_TO_THE_RELAY, 0.0);
            }
            return;
        };
        if let Some(round_trip_time) = connection.rtt {
            show(ROUND_TRIP_TIME, round_trip_time.as_secs_f64() * 1_000.0);
        }
        if let Some(bytes_sent) = connection.bytes_sent {
            let bytes = self.bytes_sent.take(bytes_sent);
            show(BYTES_SENT_TO_THE_RELAY, bytes_a_second(bytes));
        }
        for (count, counted, name) in [
            (
                &mut self.packets_sent,
                connection.packets_sent,
                PACKETS_SENT_TO_THE_RELAY,
            ),
            (
                &mut self.packets_lost,
                connection.packets_lost,
                PACKETS_LOST_ON_THE_WAY,
            ),
        ] {
            if let Some(counted) = counted {
                count.take(counted);
                show(name, count.total as f64);
            }
        }
    }
}

/// A receive node's output with what is written on it counted.
pub(crate) struct MoqReceivedTrackOutputThatIsCounted {
    output: Box<dyn MoqReceivedTrackOutput>,
    values: ValuesShownAsTheyChange,
    shown_at: Instant,
    bytes_since_shown: u64,
    objects_received: u64,
    groups_lost: u64,
}

impl MoqReceivedTrackOutputThatIsCounted {
    pub(crate) fn of(output: Box<dyn MoqReceivedTrackOutput>, now: Instant) -> Self {
        Self {
            output,
            values: ValuesShownAsTheyChange::default(),
            shown_at: now,
            bytes_since_shown: 0,
            objects_received: 0,
            groups_lost: 0,
        }
    }

    /// Show each figure that changed, once they were last shown long enough before `now`.
    pub(crate) fn show_when_due(&mut self, now: Instant) {
        if now >= self.shown_at + FIGURES_ARE_SHOWN_EVERY {
            self.show(now);
        }
    }

    fn show(&mut self, now: Instant) {
        let elapsed = now.saturating_duration_since(self.shown_at);
        self.shown_at = now;
        self.show_with_bytes_a_second(|bytes| a_second(bytes, elapsed));
    }

    /// Show each figure as it ends: nothing arrives any more.
    pub(crate) fn show_the_last(&mut self) {
        self.show_with_bytes_a_second(|_| 0.0);
    }

    fn show_with_bytes_a_second(&mut self, bytes_a_second: impl Fn(u64) -> f64) {
        let bytes = std::mem::take(&mut self.bytes_since_shown);
        for (name, value) in [
            (BYTES_RECEIVED, bytes_a_second(bytes)),
            (OBJECTS_RECEIVED, self.objects_received as f64),
            (GROUPS_LOST, self.groups_lost as f64),
        ] {
            let output = &mut self.output;
            self.values.show(name, value, &mut |name, value| {
                output.show_a_value(name, value)
            });
        }
    }
}

impl MoqReceivedTrackOutput for MoqReceivedTrackOutputThatIsCounted {
    fn write_object(&mut self, payload: &[u8], timestamp_ns: i64, starts_group: bool) -> bool {
        let is_written = self
            .output
            .write_object(payload, timestamp_ns, starts_group);
        if is_written {
            self.objects_received += 1;
            self.bytes_since_shown += payload.len() as u64;
        }
        is_written
    }

    fn declare_groups_given_up(&mut self, given_up_group_count: u64) {
        self.groups_lost += given_up_group_count;
        self.output.declare_groups_given_up(given_up_group_count);
    }

    fn set_packets_stream_facts_read_from_the_remote_catalog_entry(
        &mut self,
        packets_stream_facts: &serde_json::Value,
    ) {
        self.output
            .set_packets_stream_facts_read_from_the_remote_catalog_entry(packets_stream_facts);
    }

    fn show_a_value(&mut self, name: &str, value: f64) {
        self.output.show_a_value(name, value);
    }

    fn project_time_now_ns(&self) -> i64 {
        self.output.project_time_now_ns()
    }
}
