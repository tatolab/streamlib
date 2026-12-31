// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::{Arc, Mutex};

use super::*;

/// Every value a node showed, in order.
#[derive(Clone, Default)]
struct WhatANodeShowed(Arc<Mutex<Vec<(String, f64)>>>);

impl WhatANodeShowed {
    fn of(&self, name: &str) -> Vec<f64> {
        let shown = self.0.lock().unwrap();
        let of_the_name = shown.iter().filter(|(shown_name, _)| shown_name == name);
        of_the_name.map(|(_, value)| *value).collect()
    }

    fn shows_a_value(&self) -> MoqShowsAValue {
        let shown = Arc::clone(&self.0);
        Box::new(move |name, value| shown.lock().unwrap().push((name.to_owned(), value)))
    }
}

struct OutputRefusingWhatIsEmpty(WhatANodeShowed);

impl MoqReceivedTrackOutput for OutputRefusingWhatIsEmpty {
    fn write_object(&mut self, payload: &[u8], _timestamp_ns: i64, _starts_group: bool) -> bool {
        !payload.is_empty()
    }
    fn declare_groups_given_up(&mut self, _given_up_group_count: u64) {}
    fn set_packets_stream_facts_read_from_the_remote_catalog_entry(
        &mut self,
        _packets_stream_facts: &serde_json::Value,
    ) {
    }
    fn show_a_value(&mut self, name: &str, value: f64) {
        self.0.0.lock().unwrap().push((name.to_owned(), value));
    }
    fn project_time_now_ns(&self) -> i64 {
        0
    }
}

fn seconds(count: u64) -> Duration {
    Duration::from_secs(count)
}

fn a_connection_that_tells(
    bytes_sent: u64,
    packets_sent: u64,
    packets_lost: u64,
) -> Option<moq_net::session::Stats> {
    let mut stats = moq_net::session::Stats::default();
    stats.rtt = Some(Duration::from_micros(12_500));
    stats.bytes_sent = Some(bytes_sent);
    stats.packets_sent = Some(packets_sent);
    stats.packets_lost = Some(packets_lost);
    Some(stats)
}

#[test]
fn a_gateway_shows_what_it_published_of_each_track() {
    let (showed, began) = (WhatANodeShowed::default(), Instant::now());
    let mut figures = MoqGatewayFigures::shown_by(showed.shows_a_value(), began);
    let camera = figures.of_the_track("camera");
    camera.an_object_was_written(3_000, true);
    camera.an_object_was_written(1_000, true);
    camera.an_object_was_written(9_000, false);
    camera.objects_were_lost(2);
    figures.of_the_track("telemetry");
    assert!(!figures.are_due(began + Duration::from_millis(900)));
    assert!(figures.are_due(began + seconds(2)));
    figures.show(began + seconds(2), None);
    figures.show(began + seconds(3), None);

    let bytes_a_second = showed.of("bytes published a second, camera");
    assert_eq!(bytes_a_second, [2_000.0, 0.0]);
    assert_eq!(showed.of("objects published, camera"), [2.0]);
    assert_eq!(showed.of("objects not published, camera"), [3.0]);
    assert_eq!(showed.of("objects published, telemetry"), [0.0]);
    assert!(showed.of(ROUND_TRIP_TIME).is_empty(), "no connection yet");
}

#[test]
fn a_gateways_connection_counts_go_on_when_it_connects_again() {
    let (showed, began) = (WhatANodeShowed::default(), Instant::now());
    let mut figures = MoqGatewayFigures::shown_by(showed.shows_a_value(), began);
    figures.show(began + seconds(1), a_connection_that_tells(5_000, 50, 4));
    figures.show(began + seconds(2), None);
    figures.show(began + seconds(3), a_connection_that_tells(6_000, 60, 0));

    assert_eq!(showed.of(ROUND_TRIP_TIME), [12.5]);
    assert_eq!(showed.of(BYTES_SENT_TO_THE_RELAY), [5_000.0, 0.0, 6_000.0]);
    assert_eq!(showed.of(PACKETS_SENT_TO_THE_RELAY), [50.0, 110.0]);
    assert_eq!(showed.of(PACKETS_LOST_ON_THE_WAY), [4.0]);
}

#[test]
fn a_receive_node_shows_what_it_wrote_and_the_groups_it_lost() {
    let (showed, began) = (WhatANodeShowed::default(), Instant::now());
    let output = Box::new(OutputRefusingWhatIsEmpty(showed.clone()));
    let mut output = MoqReceivedTrackOutputThatIsCounted::of(output, began);
    assert!(output.write_object(&[0; 500], 0, true));
    assert!(!output.write_object(&[], 0, false));
    output.declare_groups_given_up(3);
    output.show_when_due(began + Duration::from_millis(500));
    assert!(showed.0.lock().unwrap().is_empty());
    output.show_when_due(began + seconds(1));
    output.show_when_due(began + seconds(2));
    assert!(output.write_object(&[0; 500], 0, true));
    output.show_the_last();

    assert_eq!(showed.of(BYTES_RECEIVED), [500.0, 0.0]);
    assert_eq!(showed.of(OBJECTS_RECEIVED), [1.0, 2.0]);
    assert_eq!(showed.of(GROUPS_LOST), [3.0]);
}
