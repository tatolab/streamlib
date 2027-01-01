// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::time::{Duration, Instant};

use super::*;
use crate::encoded_test_source::{PICTURES, encoded_test_source};
use crate::mp4_file_as_a_player_reads_it::play;
use crate::take_storage_in_memory::TakeStorageInMemory;

fn writer_into(
    mut storages: Vec<TakeStorageInMemory>,
    most_bytes_awaiting_the_disk: usize,
) -> Mp4TakeWriter {
    storages.reverse();
    let mut number = 0;
    Mp4TakeWriter::start_writing_to(
        Box::new(move || {
            number += 1;
            Ok((
                storages.pop().unwrap(),
                PathBuf::from(format!("{number}.mp4")),
            ))
        }),
        most_bytes_awaiting_the_disk,
    )
    .unwrap()
}

fn wait_until(what: &str, mut holds: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !holds() {
        assert!(Instant::now() < deadline, "never {what}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn pictures_in(storage: &TakeStorageInMemory) -> usize {
    play(&storage.bytes()).pictures.len()
}

#[test]
fn takes_of_one_name_each_get_a_file_of_their_own() {
    let folder = tempfile::tempdir().unwrap();
    let takes = folder.path().join("takes");
    for _ in 0..3 {
        let writer = Mp4TakeWriter::start(takes.clone(), "clip".to_string()).unwrap();
        for picture in encoded_test_source(VideoCodec::H264, 0) {
            writer.write(picture, false);
        }
        writer.close();
    }

    for name in ["clip.mp4", "clip 2.mp4", "clip 3.mp4"] {
        let file = std::fs::read(takes.join(name)).unwrap();
        assert_eq!(play(&file).pictures.len(), PICTURES);
    }
}

#[test]
fn a_take_begins_at_its_first_keyframe() {
    let storage = TakeStorageInMemory::default();
    let writer = writer_into(vec![storage.clone()], usize::MAX);
    for picture in encoded_test_source(VideoCodec::H264, 0).split_off(7) {
        writer.write(picture, false);
    }
    writer.close();

    let played = play(&storage.bytes()).pictures;
    assert_eq!(played.len(), PICTURES - 15);
    assert!(played[0].keyframe);
    assert_eq!(played[0].shown_at_ticks, 0);
}

#[test]
fn another_codec_or_a_clock_set_back_goes_on_in_a_new_file() {
    let storages = [(); 3].map(|()| TakeStorageInMemory::default());
    let writer = writer_into(storages.to_vec(), usize::MAX);
    for (codec, starts_at_ns) in [
        (VideoCodec::H264, 50_000_000_000),
        (VideoCodec::H265, 60_000_000_000),
        (VideoCodec::H265, 1_000_000_000),
    ] {
        for picture in encoded_test_source(codec, starts_at_ns) {
            writer.write(picture, false);
        }
    }
    writer.close();

    for storage in &storages {
        assert_eq!(pictures_in(storage), PICTURES);
    }
}

#[test]
fn a_slow_disk_never_holds_the_show_up_and_the_take_goes_on_at_a_keyframe() {
    let storage = TakeStorageInMemory::default();
    let pictures = encoded_test_source(VideoCodec::H264, 0);
    let bytes_of_a_second = pictures[..30]
        .iter()
        .map(|picture| picture.access_unit.len())
        .sum::<usize>();
    let writer = writer_into(vec![storage.clone()], bytes_of_a_second);
    storage.block(true);
    for number in 0..5 {
        for picture in encoded_test_source(VideoCodec::H264, number * 3_000_000_000) {
            writer.write(picture, false);
        }
    }
    assert!(writer.trouble().unwrap().contains("too slow"));

    storage.block(false);
    wait_until("caught up", || {
        writer.shared.lock().bytes_awaiting_the_disk == 0
    });
    let resumed_at_ns = 15_000_000_000;
    for picture in encoded_test_source(VideoCodec::H264, resumed_at_ns) {
        writer.write(picture, true);
    }
    assert_eq!(writer.trouble(), None);
    writer.close();

    let played = play(&storage.bytes()).pictures;
    let resumed = &played[played.len() - PICTURES];
    assert!(resumed.keyframe);
    assert_eq!(resumed.shown_at_ticks, 15 * 90_000);
    assert!(played.len() < 6 * PICTURES);
}

#[test]
fn waiting_for_room_leaves_no_picture_out() {
    let storage = TakeStorageInMemory::default();
    let writer = writer_into(vec![storage.clone()], 1);
    for picture in encoded_test_source(VideoCodec::H264, 0) {
        writer.write(picture, true);
    }
    writer.close();

    assert_eq!(pictures_in(&storage), PICTURES);
}

#[test]
fn a_full_disk_stops_the_take_and_says_where_it_is_kept() {
    let storage = TakeStorageInMemory::holding_at_most(2_000);
    let writer = writer_into(vec![storage], usize::MAX);
    for picture in encoded_test_source(VideoCodec::H264, 0) {
        writer.write(picture, false);
    }
    wait_until("stopped", || writer.trouble().is_some());

    assert_eq!(
        writer.trouble().unwrap(),
        "writing stopped: no space left on device. What was written is kept in 1.mp4"
    );
    writer.write(encoded_test_source(VideoCodec::H264, 0).remove(0), true);
}

#[test]
fn a_folder_that_cannot_be_made_is_named() {
    let folder = tempfile::tempdir().unwrap();
    let a_file = folder.path().join("a file");
    std::fs::write(&a_file, "").unwrap();
    let writer = Mp4TakeWriter::start(a_file.clone(), "clip".to_string()).unwrap();
    writer.write(encoded_test_source(VideoCodec::H264, 0).remove(0), false);
    wait_until("refused", || writer.trouble().is_some());

    let trouble = writer.trouble().unwrap();
    assert!(trouble.starts_with("no file could be made"));
    assert!(trouble.contains(a_file.to_str().unwrap()));
}
