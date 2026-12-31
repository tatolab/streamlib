// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use bytes::Bytes;
use tokio::sync::mpsc;

use super::*;
use crate::h264_test_bitstreams::constrained_baseline_320x180_sequence_parameter_set;
use crate::lossy_path_for_tests::LossyPath;
use crate::received_media_assembly::OpusPacketAssembler;
use crate::whep_session::{ReceivedMedia, try_forward_to_the_reading_thread};
use crate::whip_publish_loopback::{
    PICTURE_PARAMETER_SET, a_relay_receiving_over, an_idr_slice_larger_than_one_packet, annex_b,
};
use crate::whip_session::{PublishedMediaSet, WhipPublishingSession};

/// Every value a node showed, in order.
#[derive(Clone, Default)]
struct WhatANodeShowed(Arc<Mutex<Vec<(String, f64)>>>);

impl WhatANodeShowed {
    fn shows_a_value(&self) -> ShowsAValue {
        let shown = Arc::clone(&self.0);
        Box::new(move |name, value| shown.lock().unwrap().push((name.to_owned(), value)))
    }

    fn of(&self, name: &str) -> Vec<f64> {
        let shown = self.0.lock().unwrap();
        let of_the_name = shown.iter().filter(|(shown_name, _)| shown_name == name);
        of_the_name.map(|(_, value)| *value).collect()
    }
}

fn lost_among(sequence_numbers: &[u16]) -> u64 {
    let received = ReceivedOnATrack::default();
    let mut numbering = SequenceNumbersOfATrack::default();
    for &sequence_number in sequence_numbers {
        received.a_packet_arrived(&mut numbering, sequence_number, 10);
    }
    received.packets_sent.load(Ordering::Relaxed) - received.packets.load(Ordering::Relaxed)
}

#[test]
fn a_packet_is_lost_until_it_comes_late() {
    assert_eq!(lost_among(&[7, 8, 9]), 0);
    assert_eq!(lost_among(&[7, 9, 12]), 3);
    assert_eq!(lost_among(&[7, 9, 12, 8, 10]), 1);
    assert_eq!(
        lost_among(&[65_534, 1]),
        2,
        "the numbers go around past 65535"
    );
    assert_eq!(
        lost_among(&[7, 40_000, 40_001]),
        0,
        "a sender numbering afresh lost nothing"
    );
}

#[test]
fn a_player_shows_each_medium_once_its_track_arrives() {
    let showed = WhatANodeShowed::default();
    let received = Arc::new(ReceivedByAPlayer::default());
    let mut figures = FiguresOfAPlayer::of(Arc::clone(&received), showed.shows_a_value());
    let began = figures.shown_at;
    figures.show(began + Duration::from_secs(1));
    assert!(showed.0.lock().unwrap().is_empty());

    let video = received.track(TrackMedium::Video);
    video.a_track_arrived();
    figures.show(began + Duration::from_secs(2));
    let mut numbering = SequenceNumbersOfATrack::default();
    for sequence_number in [1, 2, 4] {
        video.a_packet_arrived(&mut numbering, sequence_number, 1_000);
    }
    figures.show(began + Duration::from_secs(4));
    figures.show(began + Duration::from_secs(5));
    video.a_packet_arrived(&mut numbering, 5, 1_000);
    figures.show_the_last();

    let bytes_a_second = showed.of("video bytes received a second");
    assert_eq!(bytes_a_second, [0.0, 1_500.0, 0.0]);
    assert_eq!(showed.of("video packets received"), [0.0, 3.0, 4.0]);
    assert_eq!(showed.of("video packets lost"), [0.0, 1.0]);
    assert_eq!(showed.of("pictures dropped, their queue full"), [0.0]);
    assert!(showed.of("audio packets received").is_empty());
}

#[test]
fn a_receiver_whose_queue_is_full_counts_what_it_drops() {
    let (sending, _never_read) = mpsc::channel(1);
    let received = ReceivedOnATrack::default();
    let mut assembler = OpusPacketAssembler::new(None);
    for _ in 0..3 {
        let packet = assembler
            .accept_rtp_packet(Bytes::from_static(&[0x08, 1, 2, 3]), 0)
            .unwrap();
        try_forward_to_the_reading_thread(&sending, ReceivedMedia::Audio(packet), &received)
            .unwrap();
    }
    assert_eq!(received.dropped.load(Ordering::Relaxed), 2);
}

#[test]
fn a_new_session_goes_on_from_what_the_one_before_it_sent() {
    let showed = WhatANodeShowed::default();
    let figures = FiguresOfAPublisher::shown_by(showed.shows_a_value());
    let sent = |packets, packets_lost| SentInASession {
        video: SentOnATrack {
            bytes: packets * 100,
            packets,
            packets_asked_for_again: packets / 5,
            packets_lost,
        },
        ..SentInASession::default()
    };
    let (nothing, second) = (SentInASession::default(), Duration::from_secs(1));
    figures.a_session_began(&[TrackMedium::Video]);
    figures.a_session_moved_on(&[TrackMedium::Video], &nothing, &sent(10, 2), second);
    figures.a_session_moved_on(&[TrackMedium::Video], &sent(10, 2), &sent(20, 1), second);
    figures.a_session_began(&[TrackMedium::Video]);
    figures.a_session_ended(&[TrackMedium::Video]);
    figures.a_session_moved_on(&[TrackMedium::Video], &nothing, &sent(5, 0), second);
    figures.a_session_ended(&[TrackMedium::Video]);

    assert_eq!(showed.of("video packets sent"), [0.0, 10.0, 20.0, 25.0]);
    assert_eq!(
        showed.of("video packets the receiver lost"),
        [0.0, 2.0, 1.0]
    );
    let bytes_a_second = showed.of("video bytes sent a second");
    assert_eq!(
        bytes_a_second,
        [0.0, 1_000.0, 500.0, 0.0],
        "nothing goes out only once both sessions ended"
    );
    assert!(showed.of("audio packets sent").is_empty());
    assert!(showed.of(ROUND_TRIP_TIME).is_empty(), "none was measured");
}

#[test]
fn a_stream_the_library_counts_afresh_goes_on_from_its_totals() {
    let showed = WhatANodeShowed::default();
    let figures = FiguresOfAPublisher::shown_by(showed.shows_a_value());
    let sent = |packets| SentInASession {
        video: SentOnATrack {
            bytes: packets * 100,
            packets,
            ..SentOnATrack::default()
        },
        ..SentInASession::default()
    };
    let second = Duration::from_secs(1);
    for (before, now) in [(0, 20), (20, 0), (0, 5)] {
        figures.a_session_moved_on(&[TrackMedium::Video], &sent(before), &sent(now), second);
    }
    assert_eq!(showed.of("video packets sent"), [20.0, 25.0]);
}

#[test]
fn a_report_of_fewer_than_none_lost_is_none() {
    assert_eq!(packets_lost_in_a_report(7), 7);
    assert_eq!(packets_lost_in_a_report(0xFF_FFFF), 0, "minus one");
}

/// How long the lossy path takes each way.
const ONE_WAY: Duration = Duration::from_millis(30);

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_connection_that_loses_packets_shows_it_at_both_ends() {
    crate::transport_stack::bring_up().unwrap();
    let path = Arc::new(LossyPath::losing(10, ONE_WAY).await);
    let received = Arc::new(ReceivedByAPlayer::default());
    let (relay, mut assembled) = a_relay_receiving_over(Some(path), Arc::clone(&received)).await;
    let (sender_showed, receiver_showed) = (WhatANodeShowed::default(), WhatANodeShowed::default());
    let mut figures_of_the_receiver =
        FiguresOfAPlayer::of(received, receiver_showed.shows_a_value());

    let session = WhipPublishingSession::connect(
        format!("{}/live", relay.origin),
        None,
        PublishedMediaSet {
            video: true,
            audio: false,
            audio_channels: None,
        },
        Some(Arc::new(FiguresOfAPublisher::shown_by(
            sender_showed.shows_a_value(),
        ))),
    )
    .await
    .expect("the WHIP connect failed");
    let access_unit = Bytes::from(annex_b(&[
        &constrained_baseline_320x180_sequence_parameter_set(),
        PICTURE_PARAMETER_SET,
        &an_idr_slice_larger_than_one_packet(),
    ]));

    let was_shown =
        |showed: &WhatANodeShowed, name| showed.of(name).iter().any(|&value| value > 0.0);
    tokio::time::timeout(Duration::from_secs(30), async {
        while !(was_shown(&sender_showed, "video packets the receiver asked for again")
            && was_shown(&sender_showed, "video packets the receiver lost")
            && was_shown(&sender_showed, "video bytes sent a second")
            && was_shown(&sender_showed, ROUND_TRIP_TIME)
            && was_shown(&receiver_showed, "video packets lost"))
        {
            let picture = Duration::from_millis(10);
            session
                .write_video_access_unit(access_unit.clone(), picture)
                .await
                .expect("writing the access unit failed");
            tokio::time::sleep(picture).await;
            while assembled.try_recv().is_ok() {}
            figures_of_the_receiver.show(Instant::now());
        }
    })
    .await
    .unwrap_or_else(|_| {
        panic!(
            "the loss was not shown: sender {:?}, receiver {:?}",
            sender_showed.0.lock().unwrap(),
            receiver_showed.of("video packets lost")
        )
    });

    let round_trip = sender_showed.of(ROUND_TRIP_TIME)[0];
    let least = 2.0 * ONE_WAY.as_secs_f64() * 1_000.0;
    assert!(
        (least * 0.9..least + 1_000.0).contains(&round_trip),
        "a round trip takes at least {least} ms, and {round_trip} was shown"
    );
    session.close().await;
    drop(session);
    assert_eq!(
        sender_showed.of("video bytes sent a second").last(),
        Some(&0.0),
        "a closed session sends nothing"
    );
}
