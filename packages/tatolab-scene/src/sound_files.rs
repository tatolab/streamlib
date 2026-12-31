// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The sound files a scene's `SpatialAudio` prims play, decoded to samples.

use std::fs::File;
use std::path::Path;

use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::errors::Error;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

use crate::scene_refusal::SceneRefusal;

/// A sound file's samples.
#[derive(Debug, Clone, PartialEq)]
pub struct DecodedSound {
    /// How many samples a second each channel holds.
    pub sample_rate: u32,
    /// How many channels it holds.
    pub channels: usize,
    /// The samples, one of each channel after another.
    pub samples: Vec<f32>,
}

/// The sound at `path`, an MP3 or a WAV file, without the silence an MP3 encoder pads it with,
/// so that one made to loop does.
pub fn decoded_sound(path: &Path) -> Result<DecodedSound, SceneRefusal> {
    let unreadable = |reason: String| SceneRefusal::SoundUnreadable {
        path: path.to_path_buf(),
        reason,
    };
    let failed = |failure: Error| unreadable(failure.to_string());
    let file = File::open(path).map_err(|failure| unreadable(failure.to_string()))?;
    let mut hint = Hint::new();
    if let Some(extension) = path.extension().and_then(|extension| extension.to_str()) {
        hint.with_extension(extension);
    }
    let mut format = symphonia::default::get_probe()
        .format(
            &hint,
            MediaSourceStream::new(Box::new(file), Default::default()),
            &FormatOptions {
                enable_gapless: true,
                ..Default::default()
            },
            &MetadataOptions::default(),
        )
        .map_err(failed)?
        .format;
    let track = format
        .default_track()
        .ok_or_else(|| unreadable("it holds no sound".to_owned()))?;
    let track_id = track.id;
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(failed)?;
    let mut decoded = DecodedSound {
        sample_rate: 0,
        channels: 0,
        samples: Vec::new(),
    };
    loop {
        let packet = match format.next_packet() {
            Ok(packet) => packet,
            // The reader says a file is at its end as a read past it.
            Err(Error::IoError(end)) if end.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(failure) => return Err(failed(failure)),
        };
        if packet.track_id() != track_id {
            continue;
        }
        let audio = match decoder.decode(&packet) {
            Ok(audio) => audio,
            // One damaged packet is left out of the sound.
            Err(Error::DecodeError(_)) => continue,
            Err(failure) => return Err(failed(failure)),
        };
        let (rate, channels) = (audio.spec().rate, audio.spec().channels.count());
        if decoded.channels == 0 {
            (decoded.sample_rate, decoded.channels) = (rate, channels);
        } else if (decoded.sample_rate, decoded.channels) != (rate, channels) {
            return Err(unreadable(
                "it changes its sample rate or its channels part way".to_owned(),
            ));
        }
        let mut interleaved = SampleBuffer::<f32>::new(audio.capacity() as u64, *audio.spec());
        interleaved.copy_interleaved_ref(audio);
        decoded.samples.extend_from_slice(interleaved.samples());
    }
    if decoded.samples.is_empty() {
        return Err(unreadable("it holds no samples".to_owned()));
    }
    Ok(decoded)
}
