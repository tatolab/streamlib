// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use tatolab_browser_tab_protocol::{
    PageInputTrack, TabProtocolMessageReader, a_pair_of_tab_connections,
};

fn tab_with_slots(slot_count: u32) -> (BrowserHostTab, TabProtocolMessageReader) {
    tab_of(slot_count, false, true)
}

fn tab_of(
    slot_count: u32,
    paint_into_shared_textures: bool,
    this_host_shares_painted_textures: bool,
) -> (BrowserHostTab, TabProtocolMessageReader) {
    let (host_end, node_end) = a_pair_of_tab_connections().unwrap();
    let tab = BrowserHostTab::new(
        1,
        BrowserHostTabRequest {
            tenant_project_id: "stream".to_string(),
            url: "about:blank".to_string(),
            width: 2,
            height: 1,
            frame_rate: 30,
            transparent_background: true,
            audio_sample_rate: 48_000,
            frame_slot_count: slot_count,
            paint_into_shared_textures,
            painted_iosurface_mach_service_name: None,
            page_input_tracks: vec![PageInputTrack {
                input_port_name: "video_in.0.video".to_string(),
                kind: PageInputTrackKind::Video,
            }],
            page_input_element_counts: [("video_in".to_string(), 1)].into(),
        },
        TabProtocolMessageWriter::over(host_end),
        BrowserHostTabFrameSlots::create(slot_count, 2, 1).unwrap(),
        this_host_shares_painted_textures,
    );
    (tab, TabProtocolMessageReader::over(node_end))
}

#[test]
fn a_video_input_queues_two_frames_and_an_input_the_tab_was_not_opened_with_none() {
    let (tab, _reader) = tab_with_slots(1);

    assert!(tab.page_input_chunk_queued("video_in.0.video"));
    assert!(tab.page_input_chunk_queued("video_in.0.video"));
    assert!(!tab.page_input_chunk_queued("video_in.0.video"));
    tab.page_input_chunk_dequeued("video_in.0.video");
    assert!(tab.page_input_chunk_queued("video_in.0.video"));
    assert!(!tab.page_input_chunk_queued("audio_in.0.audio"));
    assert_eq!(tab.page_input_chunks_dropped.load(Ordering::Relaxed), 2);
}

#[test]
fn a_frame_goes_to_a_free_slot_and_is_dropped_once_every_slot_is_held() {
    let (tab, mut node) = tab_with_slots(2);
    let painted = [1u8; 8];
    tab.hand_a_painted_frame_to_the_node(&painted, 2, 1);
    tab.hand_a_painted_frame_to_the_node(&painted, 2, 1);
    tab.hand_a_painted_frame_to_the_node(&painted, 2, 1);
    let slots: Vec<u32> = (0..2)
        .map(|_| match node.receive().unwrap() {
            TabProtocolMessageFromBrowserHost::FramePainted { slot, .. } => slot,
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(slots, [0, 1]);
    assert_eq!(
        tab.frames_dropped_with_every_slot_held
            .load(Ordering::Relaxed),
        1
    );
    tab.frame_slot_released_by_the_node(0);
    tab.hand_a_painted_frame_to_the_node(&painted, 2, 1);
    assert!(matches!(
        node.receive().unwrap(),
        TabProtocolMessageFromBrowserHost::FramePainted { slot: 0, .. }
    ));
}

#[cfg(target_os = "linux")]
fn a_painted_texture_of(tab: &BrowserHostTab, plane_descriptor: DescriptorLentToAMessage) {
    tab.hand_a_painted_texture_to_the_node(PaintedTextureOfThePage {
        width: 2,
        height: 1,
        pixel_format: "bgra32",
        plane_descriptors: vec![plane_descriptor],
        plane_offsets_bytes: vec![0],
        plane_strides_bytes: vec![8],
        allocation_byte_size: 8,
        drm_format_modifier: 0,
    });
}

#[cfg(target_os = "linux")]
#[test]
fn a_painted_texture_is_handed_over_with_its_plane() {
    use std::os::fd::AsRawFd;
    let (tab, mut node) = tab_with_slots(1);
    let plane = std::fs::File::open("/dev/null").unwrap();
    tab.painted_texture_copied_by_the_node(1);

    a_painted_texture_of(&tab, plane.as_raw_fd());

    let painted = node.receive::<TabProtocolMessageFromBrowserHost>().unwrap();
    assert!(
        matches!(
            painted,
            TabProtocolMessageFromBrowserHost::TexturePainted {
                painted_texture_number: 1,
                ..
            }
        ),
        "{painted:?}"
    );
    node.take_attached_descriptor().unwrap();
    assert_eq!(
        tab.painted_texture_copies_not_answered_in_time
            .load(Ordering::Relaxed),
        0
    );
}

#[test]
fn the_wait_for_a_copy_ends_once_the_node_copied_it() {
    let tab = std::sync::Arc::new(tab_with_slots(1).0);
    let copying_node = std::thread::spawn({
        let tab = std::sync::Arc::clone(&tab);
        move || {
            std::thread::sleep(Duration::from_millis(30));
            tab.painted_texture_copied_by_the_node(1);
        }
    });

    let started = Instant::now();
    assert!(tab.wait_for_the_node_to_copy(1, Duration::from_secs(30)));

    assert!(started.elapsed() >= Duration::from_millis(30));
    copying_node.join().unwrap();
}

#[cfg(target_os = "linux")]
#[test]
fn a_painted_texture_the_node_does_not_copy_in_time_is_counted() {
    use std::os::fd::AsRawFd;
    let (tab, mut node) = tab_with_slots(1);
    let plane = std::fs::File::open("/dev/null").unwrap();

    a_painted_texture_of(&tab, plane.as_raw_fd());

    assert!(matches!(
        node.receive().unwrap(),
        TabProtocolMessageFromBrowserHost::TexturePainted { .. }
    ));
    assert_eq!(
        tab.painted_texture_copies_not_answered_in_time
            .load(Ordering::Relaxed),
        1
    );
}

#[cfg(target_os = "macos")]
#[test]
fn a_tab_whose_mach_port_is_not_found_paints_into_frame_slots() {
    let (host_end, _node_end) = a_pair_of_tab_connections().unwrap();
    let tab = BrowserHostTab::new(
        1,
        BrowserHostTabRequest {
            tenant_project_id: "stream".to_string(),
            url: "about:blank".to_string(),
            width: 2,
            height: 1,
            frame_rate: 30,
            transparent_background: true,
            audio_sample_rate: 48_000,
            frame_slot_count: 1,
            page_input_element_counts: std::collections::BTreeMap::new(),
            page_input_tracks: Vec::new(),
            paint_into_shared_textures: true,
            painted_iosurface_mach_service_name: Some(format!(
                "com.tatolab.browser.paint.nobody.{}",
                std::process::id()
            )),
        },
        TabProtocolMessageWriter::over(host_end),
        BrowserHostTabFrameSlots::create(1, 2, 1).unwrap(),
        true,
    );
    assert!(!tab.paints_into_shared_textures());
}

#[cfg(not(target_os = "macos"))]
#[test]
fn a_tab_says_as_it_opens_whether_its_page_is_painted_into_textures() {
    for (the_node_asks, this_host_shares, painted_into_textures) in [
        (true, true, true),
        (true, false, false),
        (false, true, false),
    ] {
        let (tab, mut node) = tab_of(1, the_node_asks, this_host_shares);
        tab.answer_that_the_tab_opened();
        let TabProtocolMessageFromBrowserHost::TabOpened {
            paints_into_shared_textures,
            ..
        } = node.receive().unwrap()
        else {
            panic!("the first message is tab_opened");
        };
        assert_eq!(paints_into_shared_textures, painted_into_textures);
        assert_eq!(tab.paints_into_shared_textures(), painted_into_textures);
    }
}

#[test]
fn a_frame_of_another_extent_is_not_handed_over() {
    let (tab, _node) = tab_with_slots(2);
    tab.hand_a_painted_frame_to_the_node(&[0u8; 16], 4, 1);
    assert_eq!(tab.frames_painted.load(Ordering::Relaxed), 0);
}

#[test]
fn audio_is_handed_over_interleaved() {
    let (tab, mut node) = tab_with_slots(1);
    tab.hand_an_audio_packet_to_the_node(&[&[1.0, 2.0], &[-1.0, -2.0]], 2);
    match node.receive().unwrap() {
        TabProtocolMessageFromBrowserHost::AudioPacket {
            sample_count,
            interleaved_samples_le_f32,
        } => {
            assert_eq!(sample_count, 2);
            let samples: Vec<f32> = interleaved_samples_le_f32
                .as_chunks::<4>()
                .0
                .iter()
                .copied()
                .map(f32::from_le_bytes)
                .collect();
            assert_eq!(samples, [1.0, -1.0, 2.0, -2.0]);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn data_past_the_queue_bound_is_dropped_and_the_node_told_once() {
    let (tab, mut node) = tab_with_slots(1);
    for _ in 0..MOST_PAGE_DATA_REQUESTS_QUEUED {
        assert!(tab.page_data_request_queued(10));
    }
    assert!(!tab.page_data_request_queued(10));
    assert!(matches!(
        node.receive().unwrap(),
        TabProtocolMessageFromBrowserHost::TabLog {
            level: BrowserHostTabLogLevel::Warn,
            ..
        }
    ));
    tab.page_data_request_dequeued(10);
    assert!(tab.page_data_request_queued(10));
}

#[test]
fn data_past_the_byte_bound_is_dropped_but_one_large_message_alone_is_queued() {
    let (tab, _node) = tab_with_slots(1);
    let most_bytes = MOST_PAGE_DATA_BYTES_QUEUED as usize;
    assert!(tab.page_data_request_queued(most_bytes + 1));
    assert!(!tab.page_data_request_queued(1));
    tab.page_data_request_dequeued(most_bytes + 1);
    assert!(tab.page_data_request_queued(most_bytes / 2));
    assert!(tab.page_data_request_queued(most_bytes / 2));
    assert!(!tab.page_data_request_queued(1));
}

#[test]
fn a_node_that_went_away_ends_the_connection_and_is_sent_nothing_more() {
    let (tab, node) = tab_with_slots(1);
    drop(node);
    for _ in 0..4 {
        tab.log_to_the_node(BrowserHostTabLogLevel::Info, "x".repeat(64 * 1024));
    }
    assert!(tab.connection_ended());
}
