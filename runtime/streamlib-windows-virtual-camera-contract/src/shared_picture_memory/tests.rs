// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use std::sync::atomic::AtomicBool;

fn fresh_memory() -> Vec<AtomicU32> {
    (0..SHARED_PICTURE_MEMORY_WORDS)
        .map(|_| AtomicU32::new(0))
        .collect()
}

fn a_plain_picture(width: u32, height: u32, value: u8) -> Vec<u8> {
    vec![value; width as usize * 2 * height as usize]
}

/// The first slot's header words.
fn slot_word_of_the_first_slot(word: usize) -> usize {
    HEADER_WORDS + word
}

#[test]
fn the_layout_a_released_dll_reads_never_moves() {
    assert_eq!(
        (HEADER_WORDS, SLOT_HEADER_WORDS, PICTURE_SLOTS),
        (32, 16, 3)
    );
    assert_eq!(PICTURE_CAPACITY_WORDS, 4_718_592);
    assert_eq!(SHARED_PICTURE_MEMORY_BYTES, 56_623_424);
    assert_eq!(LAYOUT_MARK.to_le_bytes(), *b"TSCP");
    assert_eq!(
        [
            header_word::LAYOUT_MARK,
            header_word::LAYOUT_VERSION,
            header_word::A_PROJECT_SENDS,
            header_word::SENDER_ID_LOW,
            header_word::SENDER_ID_HIGH,
            header_word::NEWEST_SLOT,
        ],
        [0, 1, 2, 3, 4, 5]
    );
    assert_eq!(
        [slot_word::SEQUENCE, slot_word::WIDTH, slot_word::HEIGHT],
        [0, 1, 2]
    );
    assert!(SHARED_PICTURE_MEMORY_NAME.ends_with(&format!(".v{LAYOUT_VERSION}")));
    assert_eq!(
        sender_presence_name(0xab),
        r"Local\TatoStudioCamera.Sender.00000000000000ab"
    );
}

#[test]
fn a_picture_with_padded_rows_arrives_packed() {
    let memory = fresh_memory();
    let sender = SharedPictureSender::start(&memory[..], 7).unwrap();
    let rows = [1, 2, 3, 4, 99, 99, 5, 6, 7, 8];
    sender.send(2, 2, &rows, 6).unwrap();

    let mut reader = SharedPictureReader::default();
    assert_eq!(reader.read(&memory), SharedPictureFound::ANewOne);
    assert_eq!(
        reader.picture().unwrap(),
        &YuyvPicture {
            width: 2,
            height: 2,
            macropixels: vec![
                u32::from_le_bytes([1, 2, 3, 4]),
                u32::from_le_bytes([5, 6, 7, 8])
            ],
        }
    );
    assert_eq!(reader.read(&memory), SharedPictureFound::TheSameOne);
    assert_eq!(size_of_the_newest_picture_in(&memory), Some((2, 2)));
    sender.stop();
    assert_eq!(size_of_the_newest_picture_in(&memory), None);
}

#[test]
fn a_reader_holds_nothing_before_the_first_picture_and_once_the_sender_stops() {
    let memory = fresh_memory();
    let mut reader = SharedPictureReader::default();
    assert_eq!(reader.read(&memory), SharedPictureFound::Nothing);
    let sender = SharedPictureSender::start(&memory[..], 1).unwrap();
    assert_eq!(reader.read(&memory), SharedPictureFound::Nothing);
    sender.send(4, 2, &a_plain_picture(4, 2, 9), 8).unwrap();
    assert_eq!(reader.read(&memory), SharedPictureFound::ANewOne);
    sender.stop();
    assert_eq!(reader.read(&memory), SharedPictureFound::Nothing);
    assert!(reader.picture().is_none());
}

#[test]
fn a_new_sender_takes_over_what_one_killed_as_it_wrote_left() {
    let memory = fresh_memory();
    let killed = SharedPictureSender::start(&memory[..], 1).unwrap();
    killed.send(4, 2, &a_plain_picture(4, 2, 1), 8).unwrap();
    memory[slot_word_of_the_first_slot(slot_word::SEQUENCE)].store(5, Ordering::Relaxed);
    let mut reader = SharedPictureReader::default();
    assert_eq!(reader.read(&memory), SharedPictureFound::Nothing);

    let next = SharedPictureSender::start(&memory[..], 2).unwrap();
    next.send(2, 2, &a_plain_picture(2, 2, 3), 4).unwrap();
    assert_eq!(reader.read(&memory), SharedPictureFound::ANewOne);
    assert_eq!(reader.picture().unwrap().width, 2);
    assert!(
        memory[slot_word_of_the_first_slot(slot_word::SEQUENCE)]
            .load(Ordering::Relaxed)
            .is_multiple_of(2)
    );
}

#[test]
fn a_picture_the_memory_cannot_carry_is_refused() {
    let memory = fresh_memory();
    let sender = SharedPictureSender::start(&memory[..], 1).unwrap();
    for (width, height) in [(3, 2), (0, 2), (2, 0), (4098, 2), (4096, 2306)] {
        let refusal = sender.send(width, height, &[], 0).unwrap_err().to_string();
        assert!(refusal.contains(&format!("{width}x{height}")), "{refusal}");
    }
    assert!(picture_words(2160, 3840).is_some(), "a tall picture fits");
    assert!(
        sender.send(4, 2, &[0; 15], 8).is_err(),
        "too few bytes came"
    );
    assert!(sender.send(4, 2, &[0; 16], 6).is_err(), "rows overlap");
    assert!(sender.send(4, 2, &[0; 16], usize::MAX).is_err());
}

#[test]
fn memory_of_any_other_size_is_neither_written_nor_read() {
    let short = vec![AtomicU32::new(LAYOUT_MARK)];
    assert!(SharedPictureSender::start(&short[..], 1).is_none());
    assert_eq!(
        SharedPictureReader::default().read(&short),
        SharedPictureFound::Nothing
    );
    assert_eq!(
        SharedPictureReader::default().read(&[]),
        SharedPictureFound::Nothing
    );
}

#[test]
fn whatever_a_field_claims_the_reader_stays_inside_the_memory() {
    let memory = fresh_memory();
    let sender = SharedPictureSender::start(&memory[..], 1).unwrap();
    let hostile = [0, 1, 3, 4095, 4097, 0x7fff_ffff, 0x8000_0000, u32::MAX];
    for (word, holds_a_picture_after) in [
        (header_word::LAYOUT_MARK, false),
        (header_word::LAYOUT_VERSION, false),
        (header_word::A_PROJECT_SENDS, false),
        (header_word::NEWEST_SLOT, false),
        (slot_word_of_the_first_slot(slot_word::WIDTH), false),
        (slot_word_of_the_first_slot(slot_word::HEIGHT), true),
    ] {
        for value in hostile {
            sender.stop();
            let sender = SharedPictureSender::start(&memory[..], 1).unwrap();
            sender.send(4, 2, &a_plain_picture(4, 2, 9), 8).unwrap();
            memory[word].store(value, Ordering::Relaxed);
            let mut reader = SharedPictureReader::default();
            let found = reader.read(&memory);
            if let Some(picture) = reader.picture() {
                assert_eq!(found, SharedPictureFound::ANewOne);
                assert_eq!(
                    Some(picture.macropixels.len()),
                    picture_words(picture.width, picture.height)
                );
                assert!(
                    holds_a_picture_after || value <= 1,
                    "word {word} set to {value}"
                );
            }
        }
    }
}

#[test]
fn a_reader_racing_a_sender_never_sees_a_picture_of_two() {
    let memory = fresh_memory();
    let sending_is_over = AtomicBool::new(false);
    let (width, height) = (640, 360);
    std::thread::scope(|threads| {
        threads.spawn(|| {
            let sender = SharedPictureSender::start(&memory[..], 1).unwrap();
            for number in 0..2000_u32 {
                // The width follows the value, so a torn header shows too.
                let value = (number % 251) as u8;
                let width = width + u32::from(value % 2) * 2;
                sender
                    .send(
                        width,
                        height,
                        &a_plain_picture(width, height, value),
                        width as usize * 2,
                    )
                    .unwrap();
            }
            sending_is_over.store(true, Ordering::Release);
        });
        let mut reader = SharedPictureReader::default();
        let mut pictures_seen = 0;
        while !sending_is_over.load(Ordering::Acquire) {
            if reader.read(&memory) != SharedPictureFound::ANewOne {
                continue;
            }
            pictures_seen += 1;
            let picture = reader.picture().unwrap();
            let first = picture.macropixels[0];
            assert!(picture.macropixels.iter().all(|word| *word == first));
            assert_eq!(picture.width, width + first % 256 % 2 * 2);
        }
        assert!(pictures_seen > 0);
    });
}
