// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use streamlib_video_bitstream::VideoCodecElementaryStream;
use streamlib_video_bitstream::annex_b_access_unit::length_prefix_annex_b_access_unit;

use super::*;
use crate::encoded_test_source::{PICTURE_LASTS_NS, PICTURES, encoded_test_source};
use crate::mp4_file_as_a_player_reads_it::{PlayedPicture, play};
use crate::mp4_take_writer::EncodedPicture;
use crate::take_storage_in_memory::TakeStorageInMemory;

const STARTED_AT_NS: i64 = 7_000_000_123;

fn take_file_of(
    storage: &TakeStorageInMemory,
    pictures: &[EncodedPicture],
) -> Mp4TakeFile<TakeStorageInMemory> {
    let first = &pictures[0];
    let video = VideoTrackDescription::of_a_keyframe(
        first.codec,
        length_prefix_annex_b_access_unit(&first.access_unit, first.codec).parameter_sets,
    )
    .unwrap();
    Mp4TakeFile::begin(storage.clone(), video, first.timestamp_ns)
}

fn add_each(
    file: &mut Mp4TakeFile<TakeStorageInMemory>,
    pictures: &[EncodedPicture],
) -> io::Result<()> {
    pictures.iter().try_for_each(|picture| {
        file.add_picture(sample_of(picture), picture.timestamp_ns, picture.keyframe)
    })
}

fn sample_of(picture: &EncodedPicture) -> Vec<u8> {
    length_prefix_annex_b_access_unit(&picture.access_unit, picture.codec)
        .length_prefixed_sample_bytes
}

fn assert_plays(played: &[PlayedPicture], pictures: &[EncodedPicture]) {
    for (played, picture) in played.iter().zip(pictures) {
        assert!(played.sample == sample_of(picture));
        assert_eq!(played.keyframe, picture.keyframe);
        let shown_at_ns = played.shown_at_ticks as i64 * 1_000_000_000 / 90_000;
        let stamped_at_ns = picture.timestamp_ns - pictures[0].timestamp_ns;
        assert!((shown_at_ns - stamped_at_ns).abs() < 20_000);
    }
}

#[test]
fn an_ended_take_is_an_ordinary_mp4_of_every_picture_at_its_stamp() {
    for codec in [
        VideoCodecElementaryStream::H264,
        VideoCodecElementaryStream::H265,
    ] {
        let pictures = encoded_test_source(codec, STARTED_AT_NS);
        let storage = TakeStorageInMemory::default();
        let mut file = take_file_of(&storage, &pictures);
        add_each(&mut file, &pictures).unwrap();
        let ended = file.end();

        assert!(ended.cut_short_by.is_none());
        assert_eq!(ended.pictures, PICTURES as u64);
        assert!((ended.seconds - 3.0).abs() < 0.001);
        assert_eq!(ended.bytes, storage.bytes().len() as u64);
        let played = play(&storage.bytes());
        assert!(played.is_an_ordinary_mp4);
        assert_eq!(played.pictures.len(), PICTURES);
        assert_plays(&played.pictures, &pictures);
    }
}

#[test]
fn a_take_cut_off_at_any_moment_plays_up_to_its_last_second() {
    let pictures = encoded_test_source(VideoCodecElementaryStream::H264, STARTED_AT_NS);
    let storage = TakeStorageInMemory::default();
    let mut file = take_file_of(&storage, &pictures);
    let mut handed_over = 0;
    for picture in &pictures {
        add_each(&mut file, std::slice::from_ref(picture)).unwrap();
        handed_over += 1;
        if let Some(on_the_disk) = storage.bytes_at_each_sync().last() {
            let played = play(on_the_disk).pictures;
            assert!(played.len() + 32 > handed_over);
            assert_plays(&played, &pictures);
        }
    }
    file.end();

    let whole_fragments = &storage.bytes_at_each_sync()[1];
    let pictures_of_whole_fragments = play(whole_fragments).pictures.len();
    for cut_at in (whole_fragments.len()..storage.bytes_at_each_sync()[2].len()).step_by(7) {
        let cut_mid_fragment = &storage.bytes_at_each_sync()[2][..cut_at];
        assert_eq!(
            play(cut_mid_fragment).pictures.len(),
            pictures_of_whole_fragments
        );
    }
}

#[test]
fn a_crash_while_the_index_is_written_leaves_every_picture_playable() {
    let pictures = encoded_test_source(VideoCodecElementaryStream::H264, STARTED_AT_NS);
    let storage = TakeStorageInMemory::default();
    let mut file = take_file_of(&storage, &pictures);
    add_each(&mut file, &pictures).unwrap();
    file.end();

    let at_each_sync = storage.bytes_at_each_sync();
    let [.., fragments, indexed, ended] = &at_each_sync[..] else {
        panic!("the last fragment, the index and the header are each synced");
    };
    for left in [
        fragments,
        &indexed[..fragments.len() + 100].to_vec(),
        indexed,
        ended,
    ] {
        assert_eq!(play(left).pictures.len(), PICTURES);
    }
    assert!(!play(indexed).is_an_ordinary_mp4);
    assert!(play(ended).is_an_ordinary_mp4);
}

#[test]
fn a_disk_that_fills_leaves_what_it_took_playable() {
    let pictures = encoded_test_source(VideoCodecElementaryStream::H264, STARTED_AT_NS);
    let whole = TakeStorageInMemory::default();
    let mut file = take_file_of(&whole, &pictures);
    add_each(&mut file, &pictures).unwrap();
    file.end();
    let second_fragment_ends_at = whole.bytes_at_each_sync()[1].len();

    for (room, is_an_ordinary_mp4) in [
        // No room for the index after the two fragments, then room for it and not for the third.
        (second_fragment_ends_at + 50, false),
        (whole.bytes_at_each_sync()[2].len() - 1, true),
    ] {
        let storage = TakeStorageInMemory::holding_at_most(room);
        let mut file = take_file_of(&storage, &pictures);
        let _ = add_each(&mut file, &pictures);
        let ended = file.end();

        assert_eq!(
            ended.cut_short_by.unwrap().kind(),
            io::ErrorKind::StorageFull
        );
        let played = play(&storage.bytes());
        assert_eq!(played.is_an_ordinary_mp4, is_an_ordinary_mp4);
        assert_eq!(played.pictures.len() as u64, ended.pictures);
        assert!(played.pictures.len() > 55);
        assert_plays(&played.pictures, &pictures);
    }
}

#[test]
fn a_picture_that_comes_late_holds_the_one_before_it() {
    let mut pictures = encoded_test_source(VideoCodecElementaryStream::H264, STARTED_AT_NS);
    for picture in &mut pictures[10..] {
        picture.timestamp_ns += 30 * PICTURE_LASTS_NS;
    }
    let storage = TakeStorageInMemory::default();
    let mut file = take_file_of(&storage, &pictures);
    add_each(&mut file, &pictures).unwrap();
    file.end();

    let played = play(&storage.bytes()).pictures;
    assert_plays(&played, &pictures);
    assert!(played[9].lasts_ticks.abs_diff(31 * 3_000) < 3);
}

#[test]
fn a_take_of_one_picture_plays() {
    let pictures = encoded_test_source(VideoCodecElementaryStream::H264, STARTED_AT_NS);
    let storage = TakeStorageInMemory::default();
    let mut file = take_file_of(&storage, &pictures);
    add_each(&mut file, &pictures[..1]).unwrap();

    assert_eq!(file.end().pictures, 1);
    assert_eq!(play(&storage.bytes()).pictures[0].lasts_ticks, 3_000);
}
