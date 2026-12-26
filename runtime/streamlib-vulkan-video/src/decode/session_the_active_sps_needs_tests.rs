// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The extent a video session is created for, from the configured one and the active SPS's.

use vulkanalia::vk;

use super::session_the_active_sps_needs::extent_a_session_is_created_for;
use super::types::DecodedPictureDelivery::{ReadBackRgba, ReadBackTwoPlane420};

fn extent(width: u32, height: u32) -> vk::Extent2D {
    vk::Extent2D { width, height }
}

#[test]
fn a_session_without_a_configured_extent_is_created_for_each_spss_own() {
    assert_eq!(
        extent_a_session_is_created_for(ReadBackTwoPlane420, (0, 0), (1280, 720)),
        extent(1280, 720)
    );
    assert_eq!(
        extent_a_session_is_created_for(ReadBackTwoPlane420, (0, 0), (640, 368)),
        extent(640, 368)
    );
}

#[test]
fn a_picture_inside_the_configured_extent_keeps_the_session_created_for_it() {
    assert_eq!(
        extent_a_session_is_created_for(ReadBackTwoPlane420, (1920, 1088), (640, 368)),
        extent(1920, 1088)
    );
}

#[test]
fn a_picture_past_the_configured_extent_gets_a_session_it_fits_in() {
    assert_eq!(
        extent_a_session_is_created_for(ReadBackTwoPlane420, (1920, 1080), (1920, 1088)),
        extent(1920, 1088)
    );
    assert_eq!(
        extent_a_session_is_created_for(ReadBackTwoPlane420, (1920, 1080), (1088, 1920)),
        extent(1920, 1920)
    );
}

#[test]
fn a_picture_converted_to_rgba_gets_a_session_of_its_own_extent() {
    assert_eq!(
        extent_a_session_is_created_for(ReadBackRgba, (1920, 1088), (640, 368)),
        extent(640, 368)
    );
    assert_eq!(
        extent_a_session_is_created_for(ReadBackRgba, (640, 368), (1920, 1088)),
        extent(1920, 1088)
    );
}
