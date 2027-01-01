// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use windows::Win32::Foundation::{E_ACCESSDENIED, E_FAIL, ERROR_DEVICE_NOT_CONNECTED};
use windows::Win32::Media::MediaFoundation::{
    MF_E_HW_MFT_FAILED_START_STREAMING, MF_E_VIDEO_RECORDING_DEVICE_INVALIDATED,
    MF_E_VIDEO_RECORDING_DEVICE_PREEMPTED, MFCreateMemoryBuffer, MFCreateSample,
};

use super::*;

/// A sample whose one flat buffer holds `bytes`.
fn sample_holding(bytes: &[u8]) -> windows::core::Result<IMFSample> {
    let length = bytes.len() as u32;
    let mut first_byte = std::ptr::null_mut();
    // SAFETY: the buffer is locked while `bytes`, which is as long, is copied in.
    unsafe {
        let buffer = MFCreateMemoryBuffer(length)?;
        buffer.Lock(&mut first_byte, None, None)?;
        first_byte.copy_from_nonoverlapping(bytes.as_ptr(), bytes.len());
        buffer.Unlock()?;
        buffer.SetCurrentLength(length)?;
        let sample = MFCreateSample()?;
        sample.AddBuffer(&buffer)?;
        Ok(sample)
    }
}

#[test]
fn a_camera_refused_by_windows_says_whether_it_is_missing_busy_or_not_permitted() {
    for (code, why) in [
        (
            E_ACCESSDENIED,
            Some(ModuleHostWhyTheDeviceRefused::NotPermitted),
        ),
        (
            MF_E_HW_MFT_FAILED_START_STREAMING,
            Some(ModuleHostWhyTheDeviceRefused::Busy),
        ),
        (
            MF_E_VIDEO_RECORDING_DEVICE_PREEMPTED,
            Some(ModuleHostWhyTheDeviceRefused::Busy),
        ),
        (
            MF_E_VIDEO_RECORDING_DEVICE_INVALIDATED,
            Some(ModuleHostWhyTheDeviceRefused::Missing),
        ),
        (
            ERROR_DEVICE_NOT_CONNECTED.to_hresult(),
            Some(ModuleHostWhyTheDeviceRefused::Missing),
        ),
        (E_FAIL, None),
    ] {
        let refusal = refused_by_windows("start the camera", "Desk cam", &code.into());
        assert_eq!(refusal.why_the_camera_refused, why, "{code:?}");
        assert!(refusal.words.contains("'Desk cam'"), "{}", refusal.words);
    }
}

#[test]
fn listing_cameras_succeeds_with_or_without_one_attached() {
    let cameras = list_attached_cameras().expect("Windows lists the cameras");
    let ids: std::collections::HashSet<&str> = cameras
        .iter()
        .map(|camera| camera.device_id.as_str())
        .collect();
    assert_eq!(ids.len(), cameras.len());
}

#[test]
fn a_camera_nothing_is_attached_as_is_refused_as_missing_by_its_id() {
    let refusal = the_attached_camera_named_or_the_first(Some(r"\\?\usb#nothing-is-here"))
        .expect_err("nothing is attached under that id");
    assert_eq!(
        refusal.why_the_camera_refused,
        Some(ModuleHostWhyTheDeviceRefused::Missing)
    );
    assert!(
        refusal.words.contains("nothing-is-here"),
        "{}",
        refusal.words
    );
}

/// A frame goes in as Media Foundation hands it over, the bottom row first, and comes out upright.
///
/// Mental revert: read a flat buffer from its start whatever its stride, and the picture of a
/// camera whose decoder gives no 2D buffer is upside down.
#[test]
fn a_flat_buffer_with_its_bottom_row_first_is_read_upright() {
    StartedMediaFoundation::reach().expect("Media Foundation starts");
    let sample = sample_holding(&[4, 5, 6, 0, 1, 2, 3, 0]).expect("a sample is made");
    let mut pixels = Vec::new();
    copy_as_opaque_rgba(
        &sample,
        DecodedFrameLayout {
            width: 1,
            height: 2,
            default_stride_bytes: -4,
        },
        &mut pixels,
    )
    .expect("the frame is read");
    assert_eq!(pixels, [3, 2, 1, 255, 6, 5, 4, 255]);

    let refusal = copy_as_opaque_rgba(
        &sample,
        DecodedFrameLayout {
            width: 1,
            height: 3,
            default_stride_bytes: 4,
        },
        &mut pixels,
    )
    .expect_err("three rows do not fit");
    assert!(refusal.contains("too short"), "{refusal}");
}
