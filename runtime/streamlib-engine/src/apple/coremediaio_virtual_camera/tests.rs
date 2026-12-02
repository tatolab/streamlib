// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::core::Error;

/// The camera absent is refused as missing and the camera fed by another stream as busy,
/// each in the camera's words; a damaged install stays the camera's own refusal.
///
/// Mental revert: turn every refusal into a runtime error, and a camera another stream
/// feeds reads as a value of the sink the person must change.
#[test]
fn the_camera_absent_or_fed_elsewhere_is_the_devices_refusal() {
    for (refusal, why) in [
        (
            CoreMediaIoCameraRefusal::CameraNotRunning {
                what_to_do: "Open Tato Studio".to_owned(),
            },
            WhyTheDeviceRefused::Missing,
        ),
        (
            CoreMediaIoCameraRefusal::CameraFedByAnotherStream,
            WhyTheDeviceRefused::Busy,
        ),
    ] {
        let words = refusal.to_string();
        let Error::DeviceRefused(device_refusal) = Error::from(refusal) else {
            panic!("{words}: the device's refusal");
        };
        assert_eq!(device_refusal.why, why);
        assert_eq!(device_refusal.words, words);
    }
    assert!(matches!(
        Error::from(CoreMediaIoCameraRefusal::CameraWithoutItsSinkStream),
        Error::Runtime(_)
    ));
}
