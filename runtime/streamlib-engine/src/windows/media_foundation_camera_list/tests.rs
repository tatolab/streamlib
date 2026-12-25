// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[test]
fn listing_cameras_succeeds_with_or_without_one_attached() {
    let cameras = MediaFoundationCameraList
        .list_capture_devices()
        .expect("Windows lists the cameras");
    let ids: std::collections::HashSet<&str> =
        cameras.iter().map(|camera| camera.id.as_str()).collect();
    assert_eq!(ids.len(), cameras.len());
}
