// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::core::Error;

/// The camera absent, or added but not yet seen, is refused as missing and the camera fed
/// by another stream as busy, each in the camera's words, so the node builds again by itself;
/// a damaged install stays the camera's own refusal.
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
            CoreMediaIoCameraRefusal::CameraAddedButNotSeen {
                camera_name: "Desk".to_owned(),
            },
            WhyTheDeviceRefused::Missing,
        ),
        (
            CoreMediaIoCameraRefusal::CameraFedByAnotherStream {
                camera_name: "Desk".to_owned(),
            },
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
    for refusal in [
        CoreMediaIoCameraRefusal::CameraWithoutItsSinkStream,
        CoreMediaIoCameraRefusal::CameraNotAdded {
            camera_name: "Desk".to_owned(),
        },
    ] {
        assert!(matches!(Error::from(refusal), Error::Runtime(_)));
    }
}

/// Tato Studio Camera keeps its own device; every other name has a device of its own, the
/// same on every run, so applications find a stream's camera where they left it.
///
/// Mental revert: derive the UID from anything but the name, and a stream that plays again
/// presents a camera applications have never seen.
#[test]
fn each_camera_name_has_one_device_uid_of_its_own() {
    assert_eq!(
        device_uid_for_camera(TATO_STUDIO_CAMERA_NAME),
        TATO_STUDIO_CAMERA_DEVICE_UID
    );
    let desk = device_uid_for_camera("Desk");
    assert_eq!(desk, device_uid_for_camera("Desk"));
    assert_ne!(desk, device_uid_for_camera("Stage"));
    assert_ne!(desk, TATO_STUDIO_CAMERA_DEVICE_UID);
    assert_eq!(desk, desk.to_uppercase());
    assert!(Uuid::parse_str(&desk).is_ok());
}
