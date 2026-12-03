// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[test]
fn a_frame_at_the_negotiated_extent_is_unchanged() {
    let mut extent = CameraDeliveredExtent::negotiated(1920, 1080);
    assert_eq!(
        extent.follow(1920, 1080),
        Ok(CameraDeliveredExtentOfAFrame::Unchanged {
            width: 1920,
            height: 1080
        })
    );
}

#[test]
fn another_apps_extent_is_followed_and_reported_once() {
    let mut extent = CameraDeliveredExtent::negotiated(1920, 1080);
    assert_eq!(
        extent.follow(1280, 720),
        Ok(CameraDeliveredExtentOfAFrame::Changed {
            width: 1280,
            height: 720,
            previous_width: 1920,
            previous_height: 1080
        })
    );
    assert_eq!(
        extent.follow(1280, 720),
        Ok(CameraDeliveredExtentOfAFrame::Unchanged {
            width: 1280,
            height: 720
        })
    );
    assert_eq!(
        extent.follow(1920, 1080).map(|f| f.extent()),
        Ok((1920, 1080))
    );
}

#[test]
fn an_extent_with_no_pixels_is_refused_and_not_followed() {
    let mut extent = CameraDeliveredExtent::negotiated(1920, 1080);
    assert!(extent.follow(0, 720).is_err());
    assert!(extent.follow(usize::MAX, 720).is_err());
    assert_eq!(
        extent.follow(1920, 1080),
        Ok(CameraDeliveredExtentOfAFrame::Unchanged {
            width: 1920,
            height: 1080
        })
    );
}
