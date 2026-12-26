// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::time::Instant;

use windows::Win32::Foundation::{E_ACCESSDENIED, E_FAIL, ERROR_NOT_FOUND};
use windows::Win32::Media::Audio::{
    AUDCLNT_E_DEVICE_IN_USE, AUDCLNT_E_DEVICE_INVALIDATED, AUDCLNT_E_UNSUPPORTED_FORMAT,
};
use windows::Win32::Media::KernelStreaming::{SPEAKER_FRONT_LEFT, SPEAKER_FRONT_RIGHT};
use windows::core::HRESULT;

use crate::core::Error;
use crate::core::context::{AudioSampleFormat, AudioStreamFormat, WhyTheDeviceStreamEnded};
use crate::core::error::WhyTheDeviceRefused;

use super::WasapiRefusal;
use super::audio_endpoints::DeviceAStreamOpens;
use super::capture_stream::when_a_packet_began;
use super::opened_audio_client::{samples_in_a_period, wave_format_with_speakers};
use super::stream_thread_and_device_following::{
    HOW_LONG_A_LOST_DEVICE_IS_LOOKED_FOR, LookForALostDevice, a_longer_look_changes_nothing,
    the_reason_a_stream_ends_for,
};

fn what_windows_refused_with(code: HRESULT) -> WasapiRefusal {
    WasapiRefusal::of_a_call("opening", "Headset", &windows::core::Error::from(code))
}

#[test]
fn a_refusal_a_person_can_act_on_names_the_device_and_why() {
    for (code, why, words) in [
        (
            AUDCLNT_E_DEVICE_INVALIDATED,
            WhyTheDeviceRefused::Missing,
            "Headset",
        ),
        (
            ERROR_NOT_FOUND.to_hresult(),
            WhyTheDeviceRefused::Missing,
            "Headset",
        ),
        (
            AUDCLNT_E_DEVICE_IN_USE,
            WhyTheDeviceRefused::Busy,
            "Another program",
        ),
        (
            E_ACCESSDENIED,
            WhyTheDeviceRefused::NotPermitted,
            "Settings > Privacy > Microphone",
        ),
    ] {
        let error = Error::from(what_windows_refused_with(code));
        let Error::DeviceRefused(refusal) = &error else {
            panic!("{code:?} is a device's refusal: {error}");
        };
        assert_eq!(refusal.why, why, "{error}");
        assert!(error.to_string().contains(words), "{error}");
    }
}

#[test]
fn a_refusal_that_is_not_the_devices_is_not_called_one() {
    assert!(matches!(
        Error::from(what_windows_refused_with(E_FAIL)),
        Error::Runtime(_)
    ));
    assert!(matches!(
        Error::from(what_windows_refused_with(AUDCLNT_E_UNSUPPORTED_FORMAT)),
        Error::Configuration(_)
    ));
}

#[test]
fn access_taken_back_ends_a_stream_at_once_and_a_lost_device_is_looked_for() {
    let taken_back = what_windows_refused_with(E_ACCESSDENIED);
    assert!(a_longer_look_changes_nothing(&taken_back));
    assert_eq!(
        the_reason_a_stream_ends_for(taken_back).why(),
        WhyTheDeviceStreamEnded::ItsDeviceStoppedServing(WhyTheDeviceRefused::NotPermitted)
    );
    assert!(!a_longer_look_changes_nothing(&what_windows_refused_with(
        AUDCLNT_E_DEVICE_INVALIDATED
    )));
}

/// Mental revert: begin the look again each time a device opens, and one that opens and never
/// starts is opened forever.
#[test]
fn a_device_that_opens_and_moves_no_sample_is_looked_for_no_longer_than_one_that_is_gone() {
    let refusal = what_windows_refused_with(AUDCLNT_E_DEVICE_INVALIDATED);
    let lost_at = Instant::now();
    let past_the_limit = lost_at + HOW_LONG_A_LOST_DEVICE_IS_LOOKED_FOR;
    let mut look = LookForALostDevice::default();
    assert!(!look.ends_with(&refusal, lost_at));
    assert!(look.ends_with(&refusal, past_the_limit));

    look.a_device_was_found();
    assert!(!look.ends_with(&refusal, past_the_limit));
    assert!(look.ends_with(&what_windows_refused_with(E_ACCESSDENIED), past_the_limit));
}

#[test]
fn a_request_naming_a_device_keeps_to_it_and_one_naming_none_follows_the_default() {
    assert_eq!(
        DeviceAStreamOpens::of_the_request(Some("{0.0.1.00000000}.{a}")),
        DeviceAStreamOpens::Named("{0.0.1.00000000}.{a}".to_owned())
    );
    assert_eq!(
        DeviceAStreamOpens::of_the_request(None),
        DeviceAStreamOpens::TheSystemDefault
    );
}

#[test]
fn a_packet_is_stamped_with_the_devices_time_and_with_the_last_packets_end_without_one() {
    let no_other_answer = || -> i64 { unreachable!("an earlier answer was there") };
    assert_eq!(
        when_a_packet_began(Some(12_345), Some(7), no_other_answer),
        1_234_500
    );
    assert_eq!(when_a_packet_began(None, Some(7), no_other_answer), 7);
    assert_eq!(when_a_packet_began(None, None, || 42), 42);
}

#[test]
fn a_period_is_counted_in_the_streams_own_samples() {
    const TEN_MILLISECONDS: i64 = 100_000;
    assert_eq!(samples_in_a_period(TEN_MILLISECONDS, 48_000), 480);
    assert_eq!(samples_in_a_period(TEN_MILLISECONDS, 44_100), 441);
    assert_eq!(samples_in_a_period(0, 48_000), 1);
}

#[test]
fn a_stream_format_is_spelled_the_way_windows_reads_it() {
    let spelled = wave_format_with_speakers(
        AudioStreamFormat {
            sample_rate: 44_100,
            channels: 2,
            sample_format: AudioSampleFormat::I16,
        },
        SPEAKER_FRONT_LEFT | SPEAKER_FRONT_RIGHT,
    )
    .expect("Windows spells CD audio");
    let header = spelled.Format;
    assert_eq!({ header.nChannels }, 2);
    assert_eq!({ header.wBitsPerSample }, 16);
    assert_eq!({ header.nBlockAlign }, 4);
    assert_eq!({ header.nAvgBytesPerSec }, 176_400);
    assert_eq!({ header.cbSize }, 22);
    assert_eq!({ spelled.dwChannelMask }, 3);
}

/// Mental revert: cut the count down to the field, and Windows opens one channel while the stream
/// writes 65,537 into its buffer.
#[test]
fn a_format_too_wide_for_windows_to_spell_is_refused() {
    for (sample_rate, channels) in [(16_384, 65_537), (48_000, 20_000), (u32::MAX, 2)] {
        let spelled = wave_format_with_speakers(
            AudioStreamFormat {
                sample_rate,
                channels,
                sample_format: AudioSampleFormat::F32,
            },
            0,
        );
        assert!(spelled.is_none(), "{channels} channels at {sample_rate} Hz");
    }
}
