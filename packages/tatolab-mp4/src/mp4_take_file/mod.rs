// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! One MP4 file written while its show plays, readable at every moment of it.
//!
//! The file grows as a fragmented MP4: a header, then about a second of pictures and sound at a
//! time, each fragment whole on the disk before the next begins. Ending the take appends the one
//! index an ordinary MP4 has, then turns the 16 bytes ahead of the first fragment from a `free`
//! box into the header of an `mdat` that covers every fragment. Until those bytes change the file
//! reads as fragments, and from then on as an ordinary MP4.

use std::io;

use mp4_atom::{
    Audio, Codec, Dinf, Dref, DrefEntry, Edts, Elst, ElstEntry, Encode, Esds, FixedPoint, FourCC,
    Ftyp, Hdlr, Mdhd, Mdia, Mfhd, Minf, Moof, Moov, Mp4a, Mvex, Mvhd, Smhd, Stbl, Stsd, Tfdt, Tfhd,
    Tkhd, Traf, Trak, Trex, Trun, TrunEntry, TrunSamples, Url, Vmhd,
};

use mp4_atom::esds::{DecoderConfig, DecoderSpecific, EsDescriptor, SLConfig};

use crate::silent_aac_access_unit::silent_aac_access_unit;
use crate::take_storage::TakeStorage;
use crate::video_track_description::VideoTrackDescription;

mod samples_of_a_track;

use samples_of_a_track::{SampleAwaitingItsFragment, SamplesOfATrack};

/// The video track's ticks a second, and the movie's.
const TICKS_A_SECOND: u32 = 90_000;
/// How much of the show one fragment holds, and so the most a crash loses.
const TICKS_OF_A_FRAGMENT: u64 = TICKS_A_SECOND as u64;
/// How long the first fragment waits for the sound track's first access unit.
const TICKS_THE_HEADER_WAITS_FOR_SOUND: u64 = 3 * TICKS_A_SECOND as u64;
/// How long a picture is shown when no other says: one picture of a take of 30 a second.
const TICKS_OF_A_LONE_PICTURE: u32 = TICKS_A_SECOND / 30;

/// Samples a channel one AAC-LC access unit decodes to.
const SAMPLES_OF_AN_ACCESS_UNIT: i64 = 1024;
/// How far sound may stray from its stamps before a sample's duration takes it back.
const SOUND_MAY_STRAY_A_SECONDS_SHARE: i64 = 200;

const VIDEO_TRACK_ID: u32 = 1;
const SOUND_TRACK_ID: u32 = 2;

const SAMPLE_FLAGS_OF_A_KEYFRAME: u32 = 0x0200_0000;
const SAMPLE_FLAGS_OF_ANOTHER_PICTURE: u32 = 0x0101_0000;

const BOX_HEADER_BYTES: usize = 8;
/// An `mdat` box header whose size is its 64-bit form.
const LARGE_BOX_HEADER_BYTES: usize = 16;

/// How a track of AAC-LC is decoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AacConfiguration {
    pub audio_specific_config: Vec<u8>,
    pub sample_rate: u32,
    pub channel_count: u16,
}

/// What a file holds, once it is ended.
#[derive(Debug)]
pub struct EndedTakeFile {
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
    picture_awaiting_its_duration: Option<PictureAwaitingItsDuration>,
    duration_of_the_last_picture: u32,
    expects_sound: bool,
    sound: Option<SoundTrack>,
    /// Where the `free` box that becomes the `mdat` stands, once the header is written.
    fragments_start_at: Option<u64>,
    fragments_written: u32,
    stopped_by: Option<io::Error>,
}

struct PictureAwaitingItsDuration {
    sample: Vec<u8>,
    shown_at: u64,
    keyframe: bool,
}

struct SoundTrack {
    configuration: AacConfiguration,
    samples: SamplesOfATrack,
    /// Samples a channel from the take's start to the track's.
    starts_after: i64,
    /// Samples a channel from the take's start to the next access unit's.
    next_is_due_at: i64,
}

impl<S: TakeStorage> Mp4TakeFile<S> {
    /// A take whose first picture, a keyframe stamped `started_at_ns`, `video` describes. Nothing
    /// is written yet. With `expects_sound` the header waits a little for the sound to begin.
    pub fn begin(
        storage: S,
        video: VideoTrackDescription,
        started_at_ns: i64,
        expects_sound: bool,
    ) -> Self {
        Self {
            storage,
            length: 0,
            video,
            pictures: SamplesOfATrack::default(),
            started_at_ns,
            picture_awaiting_its_duration: None,
            duration_of_the_last_picture: TICKS_OF_A_LONE_PICTURE,
            expects_sound,
            sound: None,
            fragments_start_at: None,
            fragments_written: 0,
            stopped_by: None,
        }
    }

    /// Whether a keyframe of `video`, stamped `timestamp_ns`, goes on in this file.
    pub fn goes_on_with(&self, video: &VideoTrackDescription, timestamp_ns: i64) -> bool {
        self.video == *video && self.comes_after_the_last_picture(timestamp_ns)
    }

    /// Whether a picture stamped `timestamp_ns` is later than every one in the file.
    pub fn comes_after_the_last_picture(&self, timestamp_ns: i64) -> bool {
        self.picture_awaiting_its_duration
            .as_ref()
            .is_none_or(|last| self.ticks_into_the_take(timestamp_ns) > last.shown_at as i64)
    }

    /// Whether the file's header leaves room for sound of `configuration`.
    pub fn takes_sound_of(&self, configuration: &AacConfiguration) -> bool {
        match &self.sound {
            Some(sound) => sound.configuration == *configuration,
            None => self.fragments_start_at.is_none(),
        }
    }

    /// Add a picture later than the last, an MP4 sample.
    pub fn add_picture(
        &mut self,
        sample: Vec<u8>,
        timestamp_ns: i64,
        keyframe: bool,
    ) -> io::Result<()> {
        let shown_at = self.ticks_into_the_take(timestamp_ns).max(0) as u64;
        if let Some(last) = self.picture_awaiting_its_duration.take() {
            let duration =
                u32::try_from(shown_at.saturating_sub(last.shown_at).max(1)).unwrap_or(u32::MAX);
            self.add_picture_lasting(last, duration);
        }
        self.picture_awaiting_its_duration = Some(PictureAwaitingItsDuration {
            sample,
            shown_at,
            keyframe,
        });
        let waiting = self.pictures.duration_awaiting_a_fragment();
        let header_waits_for_sound = self.expects_sound
            && self.sound.is_none()
            && self.fragments_start_at.is_none()
            && waiting < TICKS_THE_HEADER_WAITS_FOR_SOUND;
        if waiting >= TICKS_OF_A_FRAGMENT && !header_waits_for_sound {
            self.write_what_waits()?;
        }
        Ok(())
    }

    /// Add one AAC access unit, its first sample heard at `timestamp_ns`. Sound from before the
    /// take is left out, and a gap in it is filled with silence, so it stays with the pictures.
    pub fn add_sound(
        &mut self,
        access_unit: Vec<u8>,
        timestamp_ns: i64,
        configuration: &AacConfiguration,
    ) {
        debug_assert!(self.takes_sound_of(configuration));
        let sample_rate = i64::from(configuration.sample_rate);
        let heard_at = ((i128::from(timestamp_ns) - i128::from(self.started_at_ns))
            * i128::from(sample_rate)
            / 1_000_000_000) as i64;
        if heard_at < 0 {
            return;
        }
        let sound = self.sound.get_or_insert_with(|| SoundTrack {
            configuration: configuration.clone(),
            samples: SamplesOfATrack::default(),
            starts_after: heard_at,
            next_is_due_at: heard_at,
        });
        let mut late_by = heard_at - sound.next_is_due_at;
        if late_by <= -SAMPLES_OF_AN_ACCESS_UNIT {
            return;
        }
        if let Some(silence) = silent_aac_access_unit(configuration.channel_count) {
            while late_by >= SAMPLES_OF_AN_ACCESS_UNIT {
                sound.add(silence.to_vec(), SAMPLES_OF_AN_ACCESS_UNIT);
                late_by -= SAMPLES_OF_AN_ACCESS_UNIT;
            }
        }
        let strays = late_by.abs() > sample_rate / SOUND_MAY_STRAY_A_SECONDS_SHARE;
        sound.add(
            access_unit,
            SAMPLES_OF_AN_ACCESS_UNIT + if strays { late_by } else { 0 },
        );
    }

    /// End the take: write what waits and the index, and make the file an ordinary MP4. A disk that
    /// refuses either leaves the file as it was, which opens up to its last whole fragment.
    pub fn end(mut self) -> EndedTakeFile {
        if let Some(last) = self.picture_awaiting_its_duration.take() {
            let duration = self.duration_of_the_last_picture;
            self.add_picture_lasting(last, duration);
        }
        let mut cut_short_by = self.stopped_by.take();
        if cut_short_by.is_none() {
            cut_short_by = self.write_what_waits().err();
        }
        if let Err(refusal) = self.write_the_index() {
            cut_short_by.get_or_insert(refusal);
        }
        EndedTakeFile {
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
            let _ = self.storage.cut_to(self.length);
        }
        written
    }

    fn try_to_write_what_waits(&mut self) -> io::Result<()> {
        if !self.pictures.any_awaits_a_fragment()
            && !self
                .sound
                .as_ref()
                .is_some_and(|sound| sound.samples.any_awaits_a_fragment())
        {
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
        let sound_at = samples_at + self.pictures.took_a_fragment_at(samples_at);
        if let Some(sound) = &mut self.sound {
            sound.samples.took_a_fragment_at(sound_at);
        }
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

    /// Encode a `moof` and the `mdat` of its samples, and return how far into them the samples
    /// begin: the pictures, then the sound.
    fn encode_a_fragment(&self, bytes: &mut Vec<u8>) -> io::Result<u64> {
        let fragment_of = |pictures_at: i32| {
            let mut tracks = Vec::new();
            if self.pictures.any_awaits_a_fragment() {
                tracks.push(track_fragment(VIDEO_TRACK_ID, &self.pictures, pictures_at));
            }
            if let Some(sound) = &self.sound
                && sound.samples.any_awaits_a_fragment()
            {
                tracks.push(track_fragment(
                    SOUND_TRACK_ID,
                    &sound.samples,
                    pictures_at + self.pictures.bytes_awaiting_a_fragment() as i32,
                ));
            }
            Moof {
                mfhd: Mfhd {
                    sequence_number: self.fragments_written + 1,
                },
                traf: tracks,
                ..Moof::default()
            }
        };
        let mut movie_fragment = Vec::new();
        encode(&fragment_of(0), &mut movie_fragment)?;
        let samples_after = movie_fragment.len() + BOX_HEADER_BYTES;
        encode(&fragment_of(samples_after as i32), bytes)?;

        let sample_bytes = self.pictures.bytes_awaiting_a_fragment()
            + self
                .sound
                .as_ref()
                .map_or(0, |sound| sound.samples.bytes_awaiting_a_fragment());
        let box_bytes = u32::try_from(sample_bytes + BOX_HEADER_BYTES as u64)
            .ok()
            .filter(|box_bytes| i32::try_from(*box_bytes).is_ok())
            .ok_or_else(|| io::Error::other("one second of the show is over 2 GB"))?;
        bytes.reserve(box_bytes as usize);
        bytes.extend_from_slice(&box_bytes.to_be_bytes());
        bytes.extend_from_slice(b"mdat");
        self.pictures.append_bytes_awaiting_a_fragment(bytes);
        if let Some(sound) = &self.sound {
            sound.samples.append_bytes_awaiting_a_fragment(bytes);
        }
        Ok(samples_after as u64)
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
        let video_lasts = match form {
            MovieForm::OpensFragments => 0,
            MovieForm::IndexesEverySample => self.pictures.duration_written(),
        };
        let mut tracks = vec![Trak {
            tkhd: Tkhd {
                track_id: VIDEO_TRACK_ID,
                duration: Some(video_lasts),
                enabled: true,
                in_movie: true,
                width: FixedPoint::from(self.video.width),
                height: FixedPoint::from(self.video.height),
                ..Tkhd::default()
            },
            mdia: Mdia {
                mdhd: media_header(TICKS_A_SECOND, video_lasts),
                hdlr: Hdlr {
                    handler: FourCC::new(b"vide"),
                    name: "VideoHandler".to_string(),
                },
                minf: Minf {
                    vmhd: Some(Vmhd::default()),
                    dinf: samples_are_in_this_file(),
                    stbl: sample_table(self.video.sample_entry(), &self.pictures, form),
                    ..Minf::default()
                },
                ..Mdia::default()
            },
            ..Trak::default()
        }];
        let mut movie_lasts = video_lasts;
        if let Some(sound) = &self.sound {
            let track = sound.track(form);
            movie_lasts = movie_lasts.max(track.tkhd.duration.unwrap_or(0));
            tracks.push(track);
        }
        let extends = match form {
            MovieForm::OpensFragments => Some(Mvex {
                mehd: None,
                trex: tracks
                    .iter()
                    .map(|track| Trex {
                        track_id: track.tkhd.track_id,
                        default_sample_description_index: 1,
                        ..Trex::default()
                    })
                    .collect(),
            }),
            MovieForm::IndexesEverySample => None,
        };
        Moov {
            mvhd: Mvhd {
                timescale: TICKS_A_SECOND,
                duration: Some(movie_lasts),
                rate: FixedPoint::from(1),
                volume: FixedPoint::from(1),
                next_track_id: SOUND_TRACK_ID + 1,
                ..Mvhd::default()
            },
            mvex: extends,
            trak: tracks,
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

impl SoundTrack {
    fn add(&mut self, access_unit: Vec<u8>, lasts: i64) {
        self.next_is_due_at += lasts;
        self.samples.add(SampleAwaitingItsFragment {
            bytes: access_unit,
            duration: u32::try_from(lasts).unwrap_or(u32::MAX),
            opens_a_group: true,
        });
    }

    fn track(&self, form: MovieForm) -> Trak {
        let sample_rate = self.configuration.sample_rate;
        let in_movie_ticks =
            |samples: u64| samples * u64::from(TICKS_A_SECOND) / u64::from(sample_rate);
        let lasts = match form {
            MovieForm::OpensFragments => 0,
            MovieForm::IndexesEverySample => self.samples.duration_written(),
        };
        let silent_for = in_movie_ticks(self.starts_after as u64);
        // An edit of no duration runs to the end of the fragments.
        let begins_after_the_pictures = (silent_for > 0).then(|| Edts {
            elst: Some(Elst {
                entries: vec![
                    ElstEntry {
                        segment_duration: silent_for,
                        media_time: None,
                        media_rate: FixedPoint::from(1),
                    },
                    ElstEntry {
                        segment_duration: in_movie_ticks(lasts),
                        media_time: Some(0),
                        media_rate: FixedPoint::from(1),
                    },
                ],
            }),
        });
        let track_lasts = match form {
            MovieForm::OpensFragments => 0,
            MovieForm::IndexesEverySample => silent_for + in_movie_ticks(lasts),
        };
        Trak {
            tkhd: Tkhd {
                track_id: SOUND_TRACK_ID,
                duration: Some(track_lasts),
                alternate_group: 1,
                enabled: true,
                in_movie: true,
                volume: FixedPoint::from(1),
                ..Tkhd::default()
            },
            edts: begins_after_the_pictures,
            mdia: Mdia {
                mdhd: media_header(sample_rate, lasts),
                hdlr: Hdlr {
                    handler: FourCC::new(b"soun"),
                    name: "SoundHandler".to_string(),
                },
                minf: Minf {
                    smhd: Some(Smhd::default()),
                    dinf: samples_are_in_this_file(),
                    stbl: sample_table(self.sample_entry(), &self.samples, form),
                    ..Minf::default()
                },
                ..Mdia::default()
            },
            ..Trak::default()
        }
    }

    fn sample_entry(&self) -> Codec {
        const MPEG4_AUDIO: u8 = 0x40;
        const AUDIO_STREAM: u8 = 5;
        Codec::Mp4a(Mp4a {
            audio: Audio {
                data_reference_index: 1,
                channel_count: self.configuration.channel_count,
                sample_size: 16,
                sample_rate: FixedPoint::from(
                    u16::try_from(self.configuration.sample_rate).unwrap_or(0),
                ),
            },
            esds: Esds {
                es_desc: EsDescriptor {
                    es_id: SOUND_TRACK_ID as u16,
                    dec_config: DecoderConfig {
                        object_type_indication: MPEG4_AUDIO,
                        stream_type: AUDIO_STREAM,
                        dec_specific: Some(DecoderSpecific {
                            raw: self.configuration.audio_specific_config.clone(),
                            ..DecoderSpecific::default()
                        }),
                        ..DecoderConfig::default()
                    },
                    sl_config: SLConfig::default(),
                    ..EsDescriptor::default()
                },
            },
            btrt: None,
            taic: None,
        })
    }
}

fn sample_table(sample_entry: Codec, samples: &SamplesOfATrack, form: MovieForm) -> Stbl {
    let description = Stsd {
        codecs: vec![sample_entry],
    };
    match form {
        MovieForm::OpensFragments => Stbl {
            stsd: description,
            stco: Some(Default::default()),
            ..Stbl::default()
        },
        MovieForm::IndexesEverySample => samples.index(description),
    }
}

fn track_fragment(track_id: u32, samples: &SamplesOfATrack, samples_at: i32) -> Traf {
    Traf {
        tfhd: Tfhd {
            track_id,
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

fn media_header(timescale: u32, duration: u64) -> Mdhd {
    Mdhd {
        timescale,
        duration: Some(duration),
        language: "und".to_string(),
        ..Mdhd::default()
    }
}

fn samples_are_in_this_file() -> Dinf {
    Dinf {
        dref: Dref {
            entries: vec![DrefEntry::Url(Url::default())],
        },
    }
}

fn encode(mp4_box: &impl Encode, bytes: &mut Vec<u8>) -> io::Result<()> {
    mp4_box
        .encode(bytes)
        .map_err(|refusal| io::Error::other(format!("an MP4 box does not encode: {refusal}")))
}
