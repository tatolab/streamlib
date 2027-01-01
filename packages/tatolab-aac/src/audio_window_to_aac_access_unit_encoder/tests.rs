// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use rusty_aac::AacDecoder;

const FIRST_WINDOW_TIMESTAMP_NS: i64 = 5_000_000_000;

fn tone_sample(sample: usize, channel: usize) -> f32 {
    let cycles_per_second = 440.0 * (channel + 1) as f32;
    0.4 * (sample as f32 * cycles_per_second * std::f32::consts::TAU / AAC_SAMPLE_RATE_HZ as f32)
        .sin()
}

fn tone_window(window: usize, channels: usize) -> Vec<f32> {
    (0..SAMPLES_IN_ONE_ACCESS_UNIT)
        .flat_map(|sample| {
            (0..channels).map(move |channel| {
                tone_sample(window * SAMPLES_IN_ONE_ACCESS_UNIT + sample, channel)
            })
        })
        .collect()
}

fn window_timestamp_ns(window: usize) -> i64 {
    FIRST_WINDOW_TIMESTAMP_NS + window as i64 * NANOSECONDS_IN_ONE_ACCESS_UNIT
}

fn encode_tone(windows: usize, channels: usize) -> Vec<AacAccessUnit> {
    let mut encoder = AudioWindowToAacAccessUnitEncoder::new(192_000);
    (0..windows)
        .flat_map(|window| {
            encoder
                .encode_one_window(
                    &tone_window(window, channels),
                    channels as u32,
                    window_timestamp_ns(window),
                )
                .expect("encodes")
        })
        .collect()
}

#[test]
fn a_tone_decodes_to_itself_at_the_instants_the_access_units_are_stamped_with() {
    let access_units = encode_tone(40, 2);
    assert!(access_units.len() >= 36, "{} units", access_units.len());

    let mut decoder =
        AacDecoder::with_config_bytes(&audio_specific_config_bytes(AAC_SAMPLE_RATE_HZ, 2))
            .expect("the configuration reads back");
    let (mut signal, mut error) = (0.0f64, 0.0f64);
    for access_unit in &access_units {
        let decoded = decoder.decode(&access_unit.bytes, None).expect("decodes");
        let first_sample = ((access_unit.timestamp_ns - FIRST_WINDOW_TIMESTAMP_NS) as f64
            * f64::from(AAC_SAMPLE_RATE_HZ)
            / 1e9)
            .round() as i64;
        if first_sample < 4 * SAMPLES_IN_ONE_ACCESS_UNIT as i64 {
            continue;
        }
        for frame in 0..decoded.frames() {
            for channel in 0..2 {
                let sent = f64::from(tone_sample(first_sample as usize + frame, channel));
                let heard = f64::from(decoded.samples[frame * 2 + channel]);
                signal += sent * sent;
                error += (sent - heard) * (sent - heard);
            }
        }
    }
    let signal_to_noise_db = 10.0 * (signal / error).log10();
    assert!(signal_to_noise_db > 25.0, "{signal_to_noise_db:.1} dB");
}

#[test]
fn the_first_access_unit_is_stamped_one_unit_ahead_of_the_first_window() {
    let timestamps_ns: Vec<i64> = encode_tone(8, 1)
        .iter()
        .map(|access_unit| access_unit.timestamp_ns)
        .collect();
    assert_eq!(
        timestamps_ns[0],
        FIRST_WINDOW_TIMESTAMP_NS - NANOSECONDS_IN_ONE_ACCESS_UNIT
    );
    assert_eq!(
        timestamps_ns[1..4],
        [0, 1, 2].map(window_timestamp_ns),
        "each later unit carries its window's own stamp"
    );
}

#[test]
fn a_new_channel_count_starts_a_new_encoder_and_owes_the_port_its_configuration() {
    let mut encoder = AudioWindowToAacAccessUnitEncoder::new(128_000);
    let mut owed = Vec::new();
    for (window, channels) in [2, 2, 1, 1, 6].into_iter().enumerate() {
        encoder
            .encode_one_window(
                &tone_window(window, channels),
                channels as u32,
                window_timestamp_ns(window),
            )
            .expect("encodes");
        owed.push(
            encoder
                .take_stream_facts_owed_to_the_port()
                .map(|facts| (facts.channel_count, facts.codec_configuration_hex)),
        );
    }
    assert_eq!(
        owed,
        [
            Some((2, "1190".to_owned())),
            None,
            Some((1, "1188".to_owned())),
            None,
            Some((6, "11b0".to_owned())),
        ]
    );
}

#[test]
fn a_window_it_cannot_encode_is_refused_by_name() {
    let mut encoder = AudioWindowToAacAccessUnitEncoder::new(128_000);
    let too_many_channels = encoder
        .encode_one_window(&tone_window(0, 7), 7, 0)
        .expect_err("refused");
    assert!(
        too_many_channels.to_string().contains("7 channels"),
        "{too_many_channels}"
    );
    let short = encoder
        .encode_one_window(&[0.0; 10], 2, 0)
        .expect_err("refused");
    assert!(short.to_string().contains("10 samples"), "{short}");
}
