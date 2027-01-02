// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::config::EncodeConfig;
use super::session::h265_config_of;
use crate::encode::config::EncoderUse;
use crate::encode::rate_control::RateControlShape;

#[test]
fn an_h265_streams_level_covers_the_bitrate_it_is_encoded_at() {
    let level_at = |bitrate_bps| {
        h265_config_of(&EncodeConfig {
            width: 1920,
            height: 1080,
            framerate_numerator: 60,
            framerate_denominator: 1,
            rate_control: RateControlShape::aimed_at(bitrate_bps, EncoderUse::LiveStream, 60),
            ..Default::default()
        })
        .level_idc
    };
    assert!(level_at(12_000_000) < level_at(100_000_000));
}
