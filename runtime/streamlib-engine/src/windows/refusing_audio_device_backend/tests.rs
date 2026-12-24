// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::RefusingAudioDeviceBackend;
use crate::core::context::AudioDeviceBackend;

#[test]
fn listing_devices_is_refused_naming_windows_rather_than_answered_with_none() {
    let refusal = RefusingAudioDeviceBackend
        .list_capture_devices()
        .expect_err("no device can be listed")
        .to_string();
    assert!(refusal.contains("not supported on Windows"), "{refusal}");
}
