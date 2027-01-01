// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A stage's `SpatialAudio` prims are read as they play, and their MP3 and WAV files decoded.

use std::path::Path;

use _native::scene_stage::{Playback, SceneStage};
use _native::sound_files::decoded_sound;

const A_STREET_USDA: &str = r#"#usda 1.0
(
    metersPerUnit = 0.5
    timeCodesPerSecond = 60
    startTimeCode = 30
)
def Xform "Street"
{
    def Camera "Hidden" { token visibility = "invisible" }
    def Camera "Shot" {}

    def SpatialAudio "Horn"
    {
        uniform asset filePath = @horn.wav@
        uniform timecode startTime = 120
        uniform timecode endTime = 180
        uniform double mediaOffset = 0.25
        double gain.timeSamples = { 0: 0, 60: 1 }
    }

    def SpatialAudio "Rain"
    {
        uniform asset filePath = @rain.mp3@
        uniform token auralMode = "nonSpatial"
        uniform token playbackMode = "loopFromStage"
        double tatolab:audio:fullVolumeWithin = 4
    }

    def SpatialAudio "Nameless" {}

    def Xform "Away"
    {
        token visibility = "invisible"
        def SpatialAudio "Unheard" { uniform asset filePath = @horn.wav@ }
    }

    def SpatialAudio "Off" ( active = false )
    {
        uniform asset filePath = @horn.wav@
    }
}
"#;

fn open(folder: &Path) -> SceneStage {
    let file = folder.join("street.usda");
    std::fs::write(&file, A_STREET_USDA).unwrap();
    for sound in ["horn.wav", "rain.mp3"] {
        std::fs::write(folder.join(sound), []).unwrap();
    }
    SceneStage::open(&file, "", &folder.join("added")).unwrap()
}

/// A WAV file of 16-bit `samples`, one of each of `channels` after another.
fn a_wav(channels: u16, samples: &[i16]) -> Vec<u8> {
    let long = u32::try_from(samples.len() * 2).unwrap();
    let mut file = Vec::new();
    file.extend_from_slice(b"RIFF");
    file.extend_from_slice(&(36 + long).to_le_bytes());
    file.extend_from_slice(b"WAVEfmt ");
    file.extend_from_slice(&16_u32.to_le_bytes());
    file.extend_from_slice(&1_u16.to_le_bytes());
    file.extend_from_slice(&channels.to_le_bytes());
    file.extend_from_slice(&48_000_u32.to_le_bytes());
    file.extend_from_slice(&(48_000 * 2 * u32::from(channels)).to_le_bytes());
    file.extend_from_slice(&(2 * channels).to_le_bytes());
    file.extend_from_slice(&16_u16.to_le_bytes());
    file.extend_from_slice(b"data");
    file.extend_from_slice(&long.to_le_bytes());
    for sample in samples {
        file.extend_from_slice(&sample.to_le_bytes());
    }
    file
}

#[test]
fn each_visible_sound_is_read_with_when_and_how_it_plays() {
    let folder = tempfile::tempdir().unwrap();
    let stage = open(folder.path());
    let sounds = stage.sounds().unwrap();
    let paths: Vec<_> = sounds.iter().map(|sound| sound.path.as_str()).collect();
    assert_eq!(paths, ["/Street/Horn", "/Street/Rain"]);

    let (horn, rain) = (&sounds[0], &sounds[1]);
    assert!(horn.file.ends_with("horn.wav") && Path::new(&horn.file).is_absolute());
    assert_eq!((horn.start, horn.end, horn.media_offset), (2.0, 3.0, 0.25));
    assert!(horn.spatial && horn.gain_changes && horn.full_volume_within.is_none());
    assert_eq!(
        stage.gain_of_the_sound_at("/Street/Horn", 30.0).unwrap(),
        0.5
    );
    assert_eq!(
        horn.playback,
        Playback {
            loops: false,
            from_the_stage_start: false,
            stops_at_the_end_time: false
        }
    );

    assert!(!rain.spatial && !rain.gain_changes);
    assert_eq!(
        (rain.gain, rain.start, rain.full_volume_within),
        (1.0, 0.5, Some(4.0))
    );
    assert_eq!(
        rain.playback,
        Playback {
            loops: true,
            from_the_stage_start: true,
            stops_at_the_end_time: false
        }
    );

    assert_eq!(
        stage.first_visible_camera().unwrap().as_deref(),
        Some("/Street/Shot")
    );
    assert_eq!(stage.time_and_length_units().unwrap(), (60.0, 0.5));
}

#[test]
fn a_wav_file_decodes_to_its_own_samples() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("two_channels.wav");
    std::fs::write(&file, a_wav(2, &[16_384, -16_384, 0, 8_192])).unwrap();
    let decoded = decoded_sound(&file).unwrap();
    assert_eq!((decoded.sample_rate, decoded.channels), (48_000, 2));
    assert_eq!(decoded.samples, [0.5, -0.5, 0.0, 0.25]);
}

#[test]
fn an_mp3_file_decodes_without_the_silence_its_encoder_added() {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/a_tone_of_440_hertz.mp3");
    let decoded = decoded_sound(&file).unwrap();
    assert_eq!((decoded.sample_rate, decoded.channels), (44_100, 1));
    // The tone was 0.3 seconds long.
    assert_eq!(decoded.samples.len(), 13_230);
    let rises = decoded
        .samples
        .windows(2)
        .filter(|pair| pair[0] < 0.0 && pair[1] >= 0.0)
        .count();
    assert!((130..=134).contains(&rises), "{rises} waves in 0.3 seconds");
}

#[test]
fn a_file_that_holds_no_sound_is_refused_by_name() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("words.wav");
    std::fs::write(&file, "these are words, not a sound").unwrap();
    let refusal = decoded_sound(&file).unwrap_err().to_string();
    assert!(refusal.contains("words.wav"), "{refusal}");
}
