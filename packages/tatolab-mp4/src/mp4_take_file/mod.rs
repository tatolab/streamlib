// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! One MP4 file written while its show plays, readable at every moment of it.
//!
//! The file grows as a fragmented MP4: a header, then about a second of pictures at a time, each
//! fragment whole on the disk before the next begins. Ending the take appends the one index an
//! ordinary MP4 has, then turns the 16 bytes ahead of the first fragment from a `free`
//! box into the header of an `mdat` that covers every fragment. Until those bytes change the file
//! reads as fragments, and from then on as an ordinary MP4.

use std::io;

use mp4_atom::{
    Dinf, Dref, DrefEntry, Encode, FixedPoint, FourCC, Ftyp, Hdlr, Mdhd, Mdia, Mfhd, Minf, Moof,
    Moov, Mvex, Mvhd, Stbl, Stsd, Tfdt, Tfhd, Tkhd, Traf, Trak, Trex, Trun, TrunEntry, TrunSamples,
    Url, Vmhd,
};

use crate::take_storage::TakeStorage;
use crate::video_track_description::VideoTrackDescription;

mod samples_of_a_track;
#[cfg(test)]
mod tests;

use samples_of_a_track::{SampleAwaitingItsFragment, SamplesOfATrack};

/// The ticks a second of the track and of the movie.
const TICKS_A_SECOND: u32 = 90_000;
/// How much of the show one fragment holds, and so the most a crash loses.
const TICKS_OF_A_FRAGMENT: u64 = TICKS_A_SECOND as u64;
/// The most pictures one fragment holds, which end it while the project's time is held.
const MOST_PICTURES_OF_A_FRAGMENT: usize = 120;
/// How long a picture is shown when no other says: one picture of a take of 30 a second.
const TICKS_OF_A_LONE_PICTURE: u32 = TICKS_A_SECOND / 30;

const VIDEO_TRACK_ID: u32 = 1;

const SAMPLE_FLAGS_OF_A_KEYFRAME: u32 = 0x0200_0000;
const SAMPLE_FLAGS_OF_ANOTHER_PICTURE: u32 = 0x0101_0000;

const BOX_HEADER_BYTES: usize = 8;
/// An `mdat` box header whose size is its 64-bit form.
const LARGE_BOX_HEADER_BYTES: usize = 16;

/// What a file holds, once it is ended.
pub struct EndedTakeFile<S> {
    pub storage: S,
    pub pictures: u64,
    pub seconds: f64,
    pub bytes: u64,
    /// Why the disk would not take the last of the file, which then ends where it stopped.
    pub cut_short_by: Option<io::Error>,
}

/// One MP4 file being written, from its first keyframe on.
pub struct Mp4TakeFile<S: TakeStorage> {
    storage: S,
    /// Where the next box goes: everything before it is whole.
    length: u64,
    video: VideoTrackDescription,
    pictures: SamplesOfATrack,
    started_at_ns: i64,
    last_timestamp_ns: i64,
    picture_awaiting_its_duration: Option<PictureAwaitingItsDuration>,
    duration_of_the_last_picture: u32,
    /// Where the `free` box that becomes the `mdat` stands, once the header is written.
    fragments_start_at: Option<u64>,
    fragments_written: u32,
    stopped_by: Option<io::Error>,
    /// Whether part of a refused write may still follow the last whole fragment, where an index
    /// would land on it.
    is_torn: bool,
}

struct PictureAwaitingItsDuration {
    sample: Vec<u8>,
    shown_at: u64,
    keyframe: bool,
}

impl<S: TakeStorage> Mp4TakeFile<S> {
    /// A take whose first picture, a keyframe stamped `started_at_ns`, `video` describes. Nothing
    /// is written yet.
    pub fn begin(storage: S, video: VideoTrackDescription, started_at_ns: i64) -> Self {
        Self {
            storage,
            length: 0,
            video,
            pictures: SamplesOfATrack::default(),
            started_at_ns,
            last_timestamp_ns: started_at_ns,
            picture_awaiting_its_duration: None,
            duration_of_the_last_picture: TICKS_OF_A_LONE_PICTURE,
            fragments_start_at: None,
            fragments_written: 0,
            stopped_by: None,
            is_torn: false,
        }
    }

    /// Whether a keyframe of `video`, stamped `timestamp_ns`, goes on in this file.
    pub fn goes_on_with(&self, video: &VideoTrackDescription, timestamp_ns: i64) -> bool {
        self.video == *video && !self.is_earlier_than_the_last_picture(timestamp_ns)
    }

    /// Whether a picture stamped `timestamp_ns` goes back behind the last one.
    pub fn is_earlier_than_the_last_picture(&self, timestamp_ns: i64) -> bool {
        timestamp_ns < self.last_timestamp_ns
    }

    /// Add a picture no earlier than the last, an MP4 sample. While the project's time is held
    /// every picture has one stamp, and each is shown for the least an MP4 states, so the take
    /// stands still with it.
    pub fn add_picture(
        &mut self,
        sample: Vec<u8>,
        timestamp_ns: i64,
        keyframe: bool,
    ) -> io::Result<()> {
        let mut shown_at = self.ticks_into_the_take(timestamp_ns).max(0) as u64;
        self.last_timestamp_ns = timestamp_ns;
        if let Some(last) = self.picture_awaiting_its_duration.take() {
            shown_at = shown_at.max(last.shown_at + 1);
            let duration = u32::try_from(shown_at - last.shown_at).unwrap_or(u32::MAX);
            self.add_picture_lasting(last, duration);
        }
        self.picture_awaiting_its_duration = Some(PictureAwaitingItsDuration {
            sample,
            shown_at,
            keyframe,
        });
        if self.pictures.duration_awaiting_a_fragment() >= TICKS_OF_A_FRAGMENT
            || self.pictures.awaiting_a_fragment().len() >= MOST_PICTURES_OF_A_FRAGMENT
        {
            self.write_what_waits()?;
        }
        Ok(())
    }

    /// End the take: write what waits and the index, and make the file an ordinary MP4. A disk that
    /// refuses either leaves the file as it was, which opens up to its last whole fragment.
    pub fn end(mut self) -> EndedTakeFile<S> {
        if let Some(last) = self.picture_awaiting_its_duration.take() {
            let duration = self.duration_of_the_last_picture;
            self.add_picture_lasting(last, duration);
        }
        let mut cut_short_by = self.stopped_by.take();
        if cut_short_by.is_none() {
            cut_short_by = self.write_what_waits().err();
        }
        if !self.is_torn
            && let Err(refusal) = self.write_the_index()
        {
            cut_short_by.get_or_insert(refusal);
        }
        EndedTakeFile {
            storage: self.storage,
            pictures: self.pictures.written(),
            seconds: self.pictures.duration_written() as f64 / f64::from(TICKS_A_SECOND),
            bytes: self.length,
            cut_short_by,
        }
    }

    fn ticks_into_the_take(&self, timestamp_ns: i64) -> i64 {
        let nanoseconds = i128::from(timestamp_ns) - i128::from(self.started_at_ns);
        (nanoseconds * i128::from(TICKS_A_SECOND)).div_euclid(1_000_000_000) as i64
    }

    fn add_picture_lasting(&mut self, picture: PictureAwaitingItsDuration, duration: u32) {
        self.duration_of_the_last_picture = duration;
        self.pictures.add(SampleAwaitingItsFragment {
            bytes: picture.sample,
            duration,
            opens_a_group: picture.keyframe,
        });
    }

    /// Write one fragment of every sample that waits, the header ahead of the first. When the
    /// storage refuses it, the file is cut back to its last whole fragment and takes no more.
    fn write_what_waits(&mut self) -> io::Result<()> {
        let written = self.try_to_write_what_waits();
        if let Err(refusal) = &written {
            self.stopped_by = Some(io::Error::new(refusal.kind(), refusal.to_string()));
            self.is_torn = self.storage.cut_to(self.length).is_err();
        }
        written
    }

    fn try_to_write_what_waits(&mut self) -> io::Result<()> {
        if self.pictures.awaiting_a_fragment().is_empty() {
            return Ok(());
        }
        let mut bytes = Vec::new();
        let mut fragments_start_at = self.fragments_start_at;
        if fragments_start_at.is_none() {
            fragments_start_at = Some(self.encode_the_header(&mut bytes)?);
        }
        let fragment_at = self.length + bytes.len() as u64;
        let samples_at = fragment_at + self.encode_a_fragment(&mut bytes)?;

        self.storage.write_at(self.length, &bytes)?;
        self.storage.sync()?;

        self.length += bytes.len() as u64;
        self.fragments_start_at = fragments_start_at;
        self.fragments_written += 1;
        self.pictures.took_a_fragment_at(samples_at);
        Ok(())
    }

    /// Encode what opens the file, and return where the `free` box stands.
    fn encode_the_header(&self, bytes: &mut Vec<u8>) -> io::Result<u64> {
        encode(
            &Ftyp {
                major_brand: FourCC::new(b"isom"),
                minor_version: 512,
                compatible_brands: [b"isom", b"iso6", b"mp41", b"mp42"]
                    .map(FourCC::new)
                    .to_vec(),
            },
            bytes,
        )?;
        let free_at = self.length + bytes.len() as u64;
        bytes.extend_from_slice(&(LARGE_BOX_HEADER_BYTES as u32).to_be_bytes());
        bytes.extend_from_slice(b"free");
        bytes.extend_from_slice(&[0; LARGE_BOX_HEADER_BYTES - BOX_HEADER_BYTES]);
        encode(&self.movie(MovieForm::OpensFragments), bytes)?;
        Ok(free_at)
    }

    /// Encode a `moof` and the `mdat` of its pictures, and return how far into them the pictures
    /// begin.
    fn encode_a_fragment(&self, bytes: &mut Vec<u8>) -> io::Result<u64> {
        let fragment_of = |pictures_at: i32| Moof {
            mfhd: Mfhd {
                sequence_number: self.fragments_written + 1,
            },
            traf: vec![track_fragment(&self.pictures, pictures_at)],
        };
        let mut movie_fragment = Vec::new();
        encode(&fragment_of(0), &mut movie_fragment)?;
        let pictures_after = movie_fragment.len() + BOX_HEADER_BYTES;
        encode(&fragment_of(pictures_after as i32), bytes)?;

        let box_bytes =
            u32::try_from(self.pictures.bytes_awaiting_a_fragment() + BOX_HEADER_BYTES as u64)
                .map_err(|_| io::Error::other("one second of the show is over 4 GB"))?;
        bytes.reserve(box_bytes as usize);
        bytes.extend_from_slice(&box_bytes.to_be_bytes());
        bytes.extend_from_slice(b"mdat");
        self.pictures.append_bytes_awaiting_a_fragment(bytes);
        Ok(pictures_after as u64)
    }

    fn write_the_index(&mut self) -> io::Result<()> {
        let Some(fragments_start_at) = self.fragments_start_at else {
            return Ok(());
        };
        let mut index = Vec::new();
        encode(&self.movie(MovieForm::IndexesEverySample), &mut index)?;
        let appended = self
            .storage
            .write_at(self.length, &index)
            .and_then(|()| self.storage.sync());
        if let Err(refusal) = appended {
            let _ = self.storage.cut_to(self.length);
            return Err(refusal);
        }

        let mut header = [0; LARGE_BOX_HEADER_BYTES];
        header[..4].copy_from_slice(&1u32.to_be_bytes());
        header[4..8].copy_from_slice(b"mdat");
        header[8..].copy_from_slice(&(self.length - fragments_start_at).to_be_bytes());
        self.length += index.len() as u64;
        self.storage.write_at(fragments_start_at, &header)?;
        self.storage.sync()
    }

    fn movie(&self, form: MovieForm) -> Moov {
        let lasts = match form {
            MovieForm::OpensFragments => 0,
            MovieForm::IndexesEverySample => self.pictures.duration_written(),
        };
        let description = Stsd {
            codecs: vec![self.video.sample_entry()],
        };
        let video_track = Trak {
            tkhd: Tkhd {
                track_id: VIDEO_TRACK_ID,
                duration: Some(lasts),
                enabled: true,
                in_movie: true,
                width: FixedPoint::from(self.video.width),
                height: FixedPoint::from(self.video.height),
                ..Tkhd::default()
            },
            mdia: Mdia {
                mdhd: Mdhd {
                    timescale: TICKS_A_SECOND,
                    duration: Some(lasts),
                    language: "und".to_string(),
                    ..Mdhd::default()
                },
                hdlr: Hdlr {
                    handler: FourCC::new(b"vide"),
                    name: "VideoHandler".to_string(),
                },
                minf: Minf {
                    vmhd: Some(Vmhd::default()),
                    dinf: Dinf {
                        dref: Dref {
                            entries: vec![DrefEntry::Url(Url::default())],
                        },
                    },
                    stbl: match form {
                        MovieForm::OpensFragments => Stbl {
                            stsd: description,
                            stco: Some(Default::default()),
                            ..Stbl::default()
                        },
                        MovieForm::IndexesEverySample => self.pictures.index(description),
                    },
                    ..Minf::default()
                },
                ..Mdia::default()
            },
            ..Trak::default()
        };
        Moov {
            mvhd: Mvhd {
                timescale: TICKS_A_SECOND,
                duration: Some(lasts),
                rate: FixedPoint::from(1),
                volume: FixedPoint::from(1),
                next_track_id: VIDEO_TRACK_ID + 1,
                ..Mvhd::default()
            },
            mvex: (form == MovieForm::OpensFragments).then(|| Mvex {
                mehd: None,
                trex: vec![Trex {
                    track_id: VIDEO_TRACK_ID,
                    default_sample_description_index: 1,
                    ..Trex::default()
                }],
            }),
            trak: vec![video_track],
            ..Moov::default()
        }
    }
}

/// The two forms a file's `moov` box takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MovieForm {
    OpensFragments,
    IndexesEverySample,
}

fn track_fragment(samples: &SamplesOfATrack, samples_at: i32) -> Traf {
    Traf {
        tfhd: Tfhd {
            track_id: VIDEO_TRACK_ID,
            default_base_is_moof: true,
            ..Tfhd::default()
        },
        tfdt: Some(Tfdt {
            base_media_decode_time: samples.duration_written(),
        }),
        trun: vec![Trun {
            data_offset: Some(samples_at),
            samples: TrunSamples::Explicit(
                samples
                    .awaiting_a_fragment()
                    .iter()
                    .map(|sample| TrunEntry {
                        duration: Some(sample.duration),
                        size: Some(sample.bytes.len() as u32),
                        flags: Some(if sample.opens_a_group {
                            SAMPLE_FLAGS_OF_A_KEYFRAME
                        } else {
                            SAMPLE_FLAGS_OF_ANOTHER_PICTURE
                        }),
                        cts: None,
                    })
                    .collect(),
            ),
        }],
        ..Traf::default()
    }
}

fn encode(mp4_box: &impl Encode, bytes: &mut Vec<u8>) -> io::Result<()> {
    mp4_box
        .encode(bytes)
        .map_err(|refusal| io::Error::other(format!("an MP4 box does not encode: {refusal}")))
}
