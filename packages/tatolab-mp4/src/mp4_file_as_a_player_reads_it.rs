// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! An MP4 file read back the two ways a player reads one: by its index, or fragment by fragment.

use mp4_atom::{Any, DecodeMaybe, Moov, StszSamples, TrunSamples};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayedPicture {
    pub sample: Vec<u8>,
    pub shown_at_ticks: u64,
    pub lasts_ticks: u32,
    pub keyframe: bool,
}

pub struct PlayedFile {
    pub pictures: Vec<PlayedPicture>,
    pub is_an_ordinary_mp4: bool,
}

/// Reads whole boxes up to the first that is cut short, as a player does.
pub fn play(file: &[u8]) -> PlayedFile {
    let mut boxes = Vec::new();
    let mut rest = file;
    loop {
        let at = file.len() - rest.len();
        match Any::decode_maybe(&mut rest) {
            Ok(Some(read)) => boxes.push((at, read)),
            _ => break,
        }
    }
    let movie = boxes
        .iter()
        .find_map(|(_, read)| match read {
            Any::Moov(movie) => Some(movie.clone()),
            _ => None,
        })
        .expect("a file opens with its movie box whole");
    let is_an_ordinary_mp4 = movie.mvex.is_none();
    let pictures = if is_an_ordinary_mp4 {
        assert!(!boxes.iter().any(|(_, read)| matches!(read, Any::Moof(_))));
        pictures_by_the_index(file, &movie)
    } else {
        pictures_by_fragment(file, &boxes)
    };
    PlayedFile {
        pictures,
        is_an_ordinary_mp4,
    }
}

fn pictures_by_the_index(file: &[u8], movie: &Moov) -> Vec<PlayedPicture> {
    let table = &movie.trak[0].mdia.minf.stbl;
    let StszSamples::Different { sizes } = &table.stsz.samples else {
        panic!("sizes are listed one by one");
    };
    let mut durations = table
        .stts
        .entries
        .iter()
        .flat_map(|run| std::iter::repeat_n(run.sample_delta, run.sample_count as usize));
    let keyframes = &table.stss.as_ref().unwrap().entries;
    let chunks = &table.co64.as_ref().unwrap().entries;
    let mut pictures = Vec::new();
    let mut shown_at_ticks = 0;
    for (chunk, offset) in chunks.iter().enumerate() {
        let run = table
            .stsc
            .entries
            .iter()
            .rfind(|run| run.first_chunk as usize <= chunk + 1)
            .unwrap();
        let mut at = *offset as usize;
        for _ in 0..run.samples_per_chunk {
            let number = pictures.len();
            let size = sizes[number] as usize;
            let lasts_ticks = durations.next().unwrap();
            pictures.push(PlayedPicture {
                sample: file[at..at + size].to_vec(),
                shown_at_ticks,
                lasts_ticks,
                keyframe: keyframes.contains(&(number as u32 + 1)),
            });
            at += size;
            shown_at_ticks += u64::from(lasts_ticks);
        }
    }
    assert_eq!(pictures.len(), sizes.len());
    assert_eq!(movie.mvhd.duration, Some(shown_at_ticks));
    pictures
}

fn pictures_by_fragment(file: &[u8], boxes: &[(usize, Any)]) -> Vec<PlayedPicture> {
    const IS_NOT_A_KEYFRAME: u32 = 0x0001_0000;
    let mut pictures = Vec::new();
    for pair in boxes.windows(2) {
        let [(moof_at, Any::Moof(fragment)), (_, Any::Mdat(_))] = pair else {
            continue;
        };
        let track = &fragment.traf[0];
        let mut shown_at_ticks = track.tfdt.as_ref().unwrap().base_media_decode_time;
        let run = &track.trun[0];
        let mut at = moof_at + run.data_offset.unwrap() as usize;
        let TrunSamples::Explicit(samples) = &run.samples else {
            panic!("samples are listed one by one");
        };
        for sample in samples {
            let size = sample.size.unwrap() as usize;
            let lasts_ticks = sample.duration.unwrap();
            pictures.push(PlayedPicture {
                sample: file[at..at + size].to_vec(),
                shown_at_ticks,
                lasts_ticks,
                keyframe: sample.flags.unwrap() & IS_NOT_A_KEYFRAME == 0,
            });
            at += size;
            shown_at_ticks += u64::from(lasts_ticks);
        }
    }
    pictures
}
